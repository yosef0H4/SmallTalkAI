package ai.smalltalk.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.text.InputType
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import kotlin.math.abs
import kotlin.math.hypot

/** The longest stop delay that is only there to keep the last word, as on the desktop. */
private const val SYLLABLE_GRACE_MS = 500L

/** The rows of the grid that stands for a text an app does not share, in dp. */
private const val CELL_Y = 30f

/** How much text a slide on Space shows before and after the cursor. More would be slow, and the next slide goes on from there. */
private const val MOST_TEXT = 1500

/** After a dictation ends, a press meant for Cancel must not type the last text again. */
private const val REPEAT_AFTER_MS = 600L

/** The last text this keyboard typed, only in memory. It outlives the keyboard's own instances. */
private var lastTyped = ""

/**
 * The dictation keyboard. One talk key (tap to start and finish, hold to talk until
 * release, or only one of the two), and the few editing keys dictation needs.
 */
class DictationIme : InputMethodService(), InferClient.Listener {
    private var sensitiveField = false
    private var allowsRemote = false
    private var currentField: String? = null
    private enum class Mode { IDLE, RECORDING, TRANSCRIBING, CLEANING }

    private val main = Handler(Looper.getMainLooper())
    /**
     * Everything the text field does, in order. Reading from a field waits for its app, up to two
     * seconds a question. Our own Settings answers on the main thread, so asking there never works.
     */
    private val editorThread = HandlerThread("editor").apply { start() }
    private val editor = Handler(editorThread.looper)
    private fun edit(action: (InputConnection) -> Unit) {
        val connection = currentInputConnection ?: return
        editor.post { action(connection) }
    }
    private lateinit var prefs: Prefs
    private lateinit var strings: Strings
    private var spoken = ""
    private lateinit var infer: InferClient
    private var ui: KeyboardUi? = null
    private val recorder = Recorder { level -> main.post { pushLevel(level) } }

    private var mode = Mode.IDLE
    // Results can outlive a keyboard instance, so session numbers must not repeat.
    private var session = SystemClock.elapsedRealtime().toInt()
    private var transcribingSession = -1
    // Go back to the previous keyboard after the next dictation. Settings holds the
    // default; the key changes it until the keyboard is opened again.
    private var returnAfter = false
    private var followedKeyboard = false
    private var shiftOn = false
    private var talkDownAt = 0L
    private var finishOnRelease = false

    // One line: the current state, which a notice replaces while it lasts. Notices follow the
    // desktop overlay (OverlayContent in src/capture/overlay_model.rs): one at a time, and a
    // lower level never replaces a higher one.
    private enum class Level { INFO, WARNING, ERROR }
    private var notice: String? = null
    private var noticeLevel = Level.INFO

    private var audioLevel = 0f
    private var levelCount = 0
    private val expireNotice = Runnable { clearNotice() }

    private val chunks by lazy {
        LiveChunks(recorder, { id, pcm, start -> infer.transcribe(id, pcm, prefs.language, allowRemote = false, start = start) }) { number, text ->
            // Stays until the next slice, so it is clear how much is already safe.
            notify(Level.INFO, strings.t("notice.recordingChunk", "number" to number) + if (text.isEmpty()) "" else " · \u2068${newest(text)}\u2069", null)
        }
    }
    private val slice = object : Runnable {
        override fun run() {
            if (mode != Mode.RECORDING) return
            if (!infer.busy && !infer.loading) chunks.poll()
            main.postDelayed(this, 500)
        }
    }

    override fun onCreate() {
        super.onCreate()
        prefs = Prefs(this)
        spoken = prefs.uiLanguage
        strings = Strings(this)
        infer = InferClient.forKeyboard(this, this)
    }

    override fun onCreateInputView(): View {
        val keyboard = KeyboardUi(this, Palette.of(this, prefs), prefs, strings)
        ui = keyboard
        wire(keyboard)
        renderAll()
        return keyboard.root
    }

    override fun onStartInput(info: EditorInfo, restarting: Boolean) {
        super.onStartInput(info, restarting)
        // Browsers and chat apps restart input while the same field stays focused.
        // Only a different field may end the dictation.
        val field = "${info.packageName}|${info.fieldId}|${info.fieldName}|${info.inputType}"
        if (!restarting || field != currentField) endDictation()
        currentField = field
        val kind = info.inputType and InputType.TYPE_MASK_CLASS
        val variation = info.inputType and InputType.TYPE_MASK_VARIATION
        sensitiveField = (kind == InputType.TYPE_CLASS_NUMBER && variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD) ||
            (kind == InputType.TYPE_CLASS_TEXT && variation in listOf(InputType.TYPE_TEXT_VARIATION_PASSWORD,
                InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD, InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD))
        allowsRemote = !sensitiveField
        ui?.let(::updatePrivateKeys)
        renderAll()
    }

    override fun onFinishInput() {
        super.onFinishInput()
        endDictation()
        sensitiveField = true
        allowsRemote = false
        ui?.let(::updatePrivateKeys)
    }

    private fun updatePrivateKeys(k: KeyboardUi) {
        // Editing keys keep working in password fields; only dictation is off.
        for (key in listOf(k.talk, k.shift, k.language)) key.isEnabled = !sensitiveField
        k.language.setTextColor(if (sensitiveField) k.palette.off else k.palette.ink)
        k.again.isEnabled = !sensitiveField
    }

    override fun onStartInputView(info: EditorInfo, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        prefs.file.reload()
        // Rebuild when the theme or the language may have changed.
        val palette = Palette.of(this, prefs)
        val translate = spoken != prefs.uiLanguage
        if (translate) {
            spoken = prefs.uiLanguage
            strings = Strings(this)
        }
        if (translate || ui?.palette != palette) setInputView(onCreateInputView())
        // Android's own two buttons below the keys.
        if (Build.VERSION.SDK_INT >= 30) WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS.let {
            window?.window?.insetsController?.setSystemBarsAppearance(if (palette.dark) 0 else it, it)
        }
        if (!restarting && !followedKeyboard) {
            followedKeyboard = true
            prefs.followKeyboard()
        }
        ui?.language?.text = prefs.language.uppercase()
        ui?.language?.visibility = if (prefs.switchesLanguage) View.VISIBLE else View.GONE
        ui?.let { showEnter(it, info) }
        ui?.let(::updatePrivateKeys)
        if (sensitiveField) {
            renderAll()
            return
        }
        infer.invalidate()
        if (restarting) return
        if (!infer.canTranscribe(allowsRemote)) {
            say(strings.t("android.status.noModel"), error = true)
        } else if (!hasMic()) {
            say(strings.t("android.status.noPermission"), error = true)
        } else {
            infer.prepare(allowsRemote)
            // Hold to talk has to wait for the finger.
            if (prefs.autoStart && prefs.talkMode != "hold" && mode != Mode.RECORDING) startRecording()
        }
        renderAll()
    }

    override fun onWindowShown() {
        super.onWindowShown()
        returnAfter = prefs.autoReturn
        renderAll()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        super.onFinishInputView(finishingInput)
        endDictation()
    }

    private fun endDictation() {
        if (mode == Mode.RECORDING) {
            val power = getSystemService(POWER_SERVICE) as PowerManager
            if (!power.isInteractive) Log.add(this, "The screen turned off while recording, battery saver ${if (power.isPowerSaveMode) "on" else "off"}")
        }
        session++
        recorder.cancel()
        chunks.reset()
        infer.dropPending()
        // A model that is still loading stays announced.
        if (!infer.loading) clearNotice()
        setMode(Mode.IDLE)
    }

    override fun onDestroy() {
        recorder.cancel()
        main.removeCallbacksAndMessages(null)
        infer.detach(this)
        editorThread.quitSafely()
        super.onDestroy()
    }

    override fun onEvaluateFullscreenMode() = false

    // Voice input is useful with a hardware keyboard attached too, so always show.
    override fun onEvaluateInputViewShown(): Boolean {
        super.onEvaluateInputViewShown()
        return true
    }

    // ---- Keys -------------------------------------------------------------

    private fun tap(action: () -> Unit) = object : KeyTouch {
        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            if (!cancelled) action()
        }
    }

    private fun wire(k: KeyboardUi) {
        k.copy.touch = tap { contextAction(android.R.id.copy) }
        k.cut.touch = tap { contextAction(android.R.id.cut) }
        k.paste.touch = tap { contextAction(android.R.id.paste) }
        k.selectAll.touch = tap { contextAction(android.R.id.selectAll) }
        k.undo.touch = tap { chord(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON) }
        k.redo.touch = tap { chord(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON or KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON) }
        k.settings.touch = tap { openSetup() }
        k.back.touch = tap { returnToPreviousKeyboard() }
        k.language.touch = tap { nextLanguage() }
        k.enter.touch = tap { enter() }
        k.shift.touch = ShiftTouch()
        k.delete.touch = DeleteTouch()
        k.space.touch = SpaceTouch()
        k.talk.touch = TalkTouch()
        k.again.touch = AgainTouch()
        k.returnAfter.setOnClickListener {
            if (prefs.haptics) it.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            returnAfter = !returnAfter
            k.setReturnAfter(returnAfter, prefs.autoReturn)
        }
        // Holding it changes the default that Settings shows. A choice just made by tapping is kept.
        k.returnAfter.setOnLongClickListener {
            if (returnAfter == prefs.autoReturn) returnAfter = !returnAfter
            prefs.autoReturn = returnAfter
            k.returnAfter.isHapticFeedbackEnabled = prefs.haptics
            k.setReturnAfter(returnAfter, prefs.autoReturn)
            notify(Level.INFO, strings.t(if (returnAfter) "android.status.alwaysBack" else "android.status.alwaysStay"), 3500)
            true
        }
        k.status.setOnClickListener { if (!sensitiveField && (noticeLevel == Level.ERROR || !infer.canTranscribe(allowsRemote) || !hasMic())) openSetup() }
    }

    /** Tap toggles, and holding past 350 ms talks until release, unless Settings allows only one. */
    private inner class TalkTouch : KeyTouch {
        override fun down(key: KeyView, event: MotionEvent) {
            talkDownAt = SystemClock.uptimeMillis()
            finishOnRelease = mode == Mode.RECORDING
            // A new press always wins over a transcription that is still running.
            if (!finishOnRelease) startRecording()
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            val held = SystemClock.uptimeMillis() - talkDownAt > 350
            when {
                mode != Mode.RECORDING -> Unit
                cancelled -> cancelDictation()
                finishOnRelease || prefs.talkMode == "hold" || (held && prefs.talkMode == "both") -> finishRecording()
                else -> renderAll() // keep listening until the next tap
            }
            finishOnRelease = false
        }
    }

    private inner class AgainTouch : KeyTouch {
        private var cancels = false
        private var allowed = false
        override fun down(key: KeyView, event: MotionEvent) {
            cancels = mode != Mode.IDLE
            allowed = cancels || SystemClock.uptimeMillis() - idleSince > REPEAT_AFTER_MS
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            // The dictation may have ended while the finger was down.
            if (cancelled || !allowed || cancels != (mode != Mode.IDLE)) return
            if (cancels) cancelDictation() else typeAgain()
        }
    }

    /**
     * A toggle: while on, dictation is typed in capitals and dragging Space selects.
     * Holding it for one drag works too and leaves the toggle alone.
     */
    private inner class ShiftTouch : KeyTouch {
        var down = false
        var usedForSelection = false
        override fun down(key: KeyView, event: MotionEvent) {
            down = true
            usedForSelection = false
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            down = false
            if (!cancelled && !usedForSelection) {
                shiftOn = !shiftOn
            }
            renderAll()
        }
    }

    private val shiftTouch get() = ui?.shift?.touch as? ShiftTouch

    /**
     * Tap = space; hold or drag = the display grows and shows the text with a pointer in it that goes the
     * way of the finger, see [CursorSlide]. The app's own cursor follows, and with Shift on it selects. An
     * app that shares no text gets arrow keys. Holding on does nothing: only moving the finger moves the
     * cursor, a slow finger a little and a quick one far.
     */
    private inner class SpaceTouch : KeyTouch {
        private val density get() = resources.displayMetrics.density
        private val slide get() = ui?.slide
        private var downX = 0f
        private var downY = 0f
        private var lastX = 0f
        private var lastY = 0f
        private var lastAt = 0L
        private var speed = 0f
        private var tickedAt = 0L
        @Volatile private var pressed = false
        private var open = false
        private var selecting = false
        private var letters = false
        private var gesture = 0
        // Which point of the text, or of the grid, the finger has brought the cursor to.
        private var goX = 0f
        private var goY = 0f
        private var text: SlideText? = null
        private var cursor = 0
        private var anchor = 0
        // An app that shares no text, or did not do what it was told, gets arrow keys.
        private var arrows = false
        private var column = 0
        private var row = 0
        private var distrusted: String? = null
        private val opener = Runnable { open() }

        // The editor thread's: the last selection made here. Editors report it sorted, which loses the moving end.
        private var lastAnchor = -1
        private var lastFocus = -1
        /** Where the cursor should go next, for the editor thread. A slow app only gets the newest place. */
        private val target = java.util.concurrent.atomic.AtomicReference<IntArray?>()

        override fun down(key: KeyView, event: MotionEvent) {
            downX = event.x
            downY = event.y
            pressed = true
            open = false
            letters = !prefs.moveByWords
            text = null
            column = 0
            row = 0
            val current = ++gesture
            arrows = sensitiveField || currentInputEditorInfo?.inputType == InputType.TYPE_NULL ||
                currentField != null && currentField == distrusted
            ui?.placeSlide()
            main.postDelayed(opener, 250)
            // Read at once, so that the text is there when the finger starts to slide.
            val width = slide?.textWidth ?: return
            val room = slide?.textHeight ?: return
            if (!arrows) edit { ic ->
                val read = read(ic, width, room)
                main.post { if (pressed && gesture == current) ready(read) }
            }
        }

        private fun ready(read: Pair<SlideText, Int>?) {
            if (read == null) arrows = true
            else {
                val (it, fixed) = read
                text = it
                cursor = it.start
                anchor = fixed
                goX = it.x(cursor)
                goY = it.middle(it.line(cursor))
            }
            if (open) show()
        }

        private fun open() {
            if (open) return
            main.removeCallbacks(opener)
            open = true
            lastX = downX
            lastY = downY
            lastAt = SystemClock.uptimeMillis()
            speed = 0f
            val shift = shiftTouch?.down == true
            if (shift) shiftTouch?.usedForSelection = true
            selecting = shift || shiftOn
            if (arrows) {
                goX = 0f
                goY = 0f
            }
            if (prefs.haptics) ui?.space?.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            show()
        }

        private fun show() {
            val it = text
            if (it != null) slide?.show(it, goX, goY, cursor, if (selecting) anchor else cursor)
            else if (arrows) slide?.showGrid(goX, goY, cellX, CELL_Y * density)
        }

        private val cellX get() = (if (letters) 14f else 26f) * density

        override fun move(key: KeyView, event: MotionEvent) {
            if (!open) {
                if (maxOf(abs(event.x - downX), abs(event.y - downY)) < 8f * density) return
                open()
            }
            var dx = event.x - lastX
            var dy = event.y - lastY
            val now = SystemClock.uptimeMillis()
            lastX = event.x
            lastY = event.y
            // In dp for each millisecond, over the last few moves.
            speed += (hypot(dx, dy) / density / (now - lastAt).coerceAtLeast(4) - speed) * 0.4f
            lastAt = now
            // A thumb moves in a bow: what goes mostly one way should not drift the other way.
            if (abs(dx) < 0.5f * abs(dy)) dx *= 0.3f
            if (abs(dy) < 0.5f * abs(dx)) dy *= 0.3f
            val quick = ((speed - 0.12f) / 0.7f).coerceIn(0f, 1f)
            steer(dx, dy, quick, now)
            show()
        }

        /** In the text on the display, and the app's cursor follows. */
        private fun steer(dx: Float, dy: Float, quick: Float, now: Long) {
            val it = text
            if (it != null) {
                val slow = if (letters) 1.2f else 2f
                val gain = slow + (5f - slow) * quick
                goX += dx * gain
                goY = (goY + dy * gain).coerceIn(it.middle(0), it.middle(it.layout.lineCount - 1))
                goX = goX.coerceIn(0f, it.layout.width.toFloat())
                val next = it.nearest(goX, goY, cursor)
                if (next != cursor) {
                    cursor = next
                    ui?.space?.let { tick(it, now) }
                    aim(it)
                }
            } else if (arrows) {
                goX += dx * (1.5f + 1.5f * quick)
                goY += dy * (1.5f + 1.5f * quick)
                ui?.space?.let { step(it, now) }
            }
        }

        private fun tick(key: KeyView, now: Long) {
            if (!prefs.haptics || now - tickedAt < 40) return
            tickedAt = now
            key.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        }

        private fun aim(it: SlideText) {
            val to = cursor + it.base
            val waits = target.getAndSet(intArrayOf(if (selecting) anchor + it.base else to, to)) != null
            if (!waits) edit { ic ->
                val (fixed, moving) = target.getAndSet(null) ?: return@edit
                // Chrome drops the keyboard when a selection arrives with its moving end first.
                ic.setSelection(minOf(fixed, moving), maxOf(fixed, moving))
                lastAnchor = fixed
                lastFocus = moving
            }
        }

        /** One arrow key for each cell, and sliding back goes back. */
        private fun step(key: KeyView, now: Long) {
            val toColumn = Math.round(goX / cellX)
            val toRow = Math.round(goY / (CELL_Y * density))
            val across = toColumn - column
            val down = toRow - row
            if (across == 0 && down == 0) return
            column = toColumn
            row = toRow
            tick(key, now)
            val shift = if (selecting) KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON else 0
            val control = if (letters) 0 else KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON
            val terminal = currentInputEditorInfo?.inputType == InputType.TYPE_NULL
            edit { ic ->
                fun go(count: Int, code: Int, meta: Int, forward: Boolean) = repeat(count) {
                    // At the end of its text, an app would move on to its next field or button.
                    val left = if (forward) ic.getTextAfterCursor(1, 0) else ic.getTextBeforeCursor(1, 0)
                    if (!terminal && left?.isEmpty() == true) return@repeat
                    chord(ic, code, meta)
                }
                go(abs(down), if (down > 0) KeyEvent.KEYCODE_DPAD_DOWN else KeyEvent.KEYCODE_DPAD_UP, shift, down > 0)
                go(abs(across), if (across > 0) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT, shift or control, across > 0)
            }
        }

        /** The text around the cursor, and the end of a selection that stays. */
        private fun read(ic: InputConnection, width: Int, room: Float): Pair<SlideText, Int>? {
            var all: CharSequence? = null
            var offset = 0
            var fixed = -1
            var moving = -1
            val surrounding = if (android.os.Build.VERSION.SDK_INT >= 31) ic.getSurroundingText(MOST_TEXT, MOST_TEXT, 0) else null
            if (android.os.Build.VERSION.SDK_INT >= 31 && surrounding != null && surrounding.offset >= 0) {
                all = surrounding.text
                offset = surrounding.offset
                fixed = surrounding.selectionStart
                moving = surrounding.selectionEnd
            } else ic.getExtractedText(ExtractedTextRequest(), 0)?.let {
                all = it.text
                offset = it.startOffset
                fixed = it.selectionStart
                moving = it.selectionEnd
            }
            val text = all?.toString() ?: return null
            if (fixed !in 0..text.length || moving !in 0..text.length) return null
            if (fixed != moving && moving + offset == lastAnchor && fixed + offset == lastFocus) fixed = moving.also { moving = fixed }
            var from = (moving - MOST_TEXT).coerceAtLeast(0)
            // Not from the middle of a word.
            if (from > 0) while (from < moving && !text[from - 1].isWhitespace()) from++
            val part = text.substring(from, (moving + MOST_TEXT).coerceAtMost(text.length))
            return SlideText(part, offset + from, moving - from, letters, width, room, density) to (fixed - from).coerceIn(0, part.length)
        }

        /** Some apps take a new place for the cursor and then do nothing. Their field gets arrow keys from then on. */
        private fun check(it: SlideText) {
            val field = currentField ?: return
            val current = gesture
            val expected = it.text.substring((cursor - 20).coerceAtLeast(0), cursor)
            editor.postDelayed({
                val ic = currentInputConnection
                val found = ic?.getTextBeforeCursor(20, 0)?.toString()
                main.post {
                    if (found != null && gesture == current && mode == Mode.IDLE && currentField == field && !found.endsWith(expected.takeLast(found.length.coerceAtLeast(1)))) distrusted = field
                }
            }, 300)
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            main.removeCallbacks(opener)
            if (!cancelled && (open || abs(event.x - downX) > 8f * density)) move(key, event)
            pressed = false
            val was = open
            open = false
            slide?.hide()
            val it = text
            text = null
            if (was) {
                if (it != null && !selecting && cursor != it.start) check(it)
            } else if (!cancelled) edit { if (!it.commitText(" ", 1)) chord(it, KeyEvent.KEYCODE_SPACE, 0) }
        }
    }

    private inner class DeleteTouch : KeyTouch {
        private var repeats = 0
        private var words = true
        private val repeater = object : Runnable {
            override fun run() {
                val word = words || repeats > 12
                deleteOnce(word)
                repeats++
                main.postDelayed(this, if (word) 120 else 55)
            }
        }

        override fun down(key: KeyView, event: MotionEvent) {
            repeats = 0
            // Speech goes wrong by words. With Shift, one press takes the other unit.
            words = prefs.deleteWords != shiftOn
            deleteOnce(words)
            main.postDelayed(repeater, 420)
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            main.removeCallbacks(repeater)
        }
    }

    private val deleting = java.util.concurrent.atomic.AtomicInteger()

    private fun deleteOnce(word: Boolean) {
        // A slow app must not keep deleting after the key is released.
        if (deleting.get() > 1) return
        deleting.incrementAndGet()
        if (currentInputConnection == null) deleting.decrementAndGet()
        else edit {
            try { delete(it, word) } finally { deleting.decrementAndGet() }
        }
    }

    private fun delete(ic: InputConnection, word: Boolean) {
        if (!ic.getSelectedText(0).isNullOrEmpty()) {
            ic.commitText("", 1)
            return
        }
        if (!word) {
            if (ic.getTextBeforeCursor(1, 0).isNullOrEmpty()) chord(ic, KeyEvent.KEYCODE_DEL, 0)
            else ic.deleteSurroundingTextInCodePoints(1, 0)
            return
        }
        val before = ic.getTextBeforeCursor(64, 0)?.toString().orEmpty()
        // Apps that share no text still understand the key.
        if (before.isEmpty()) return chord(ic, KeyEvent.KEYCODE_DEL, 0)
        val trimmed = before.trimEnd()
        val lineBreak = before.lastIndexOf('\n')
        // At the start of a line only the line break goes, not the last word above it.
        val cut = if (lineBreak >= trimmed.length) lineBreak else trimmed.lastIndexOfAny(charArrayOf(' ', '\n', '\t')) + 1
        ic.deleteSurroundingText(before.length - cut, 0)
    }

    private fun contextAction(id: Int) {
        edit { it.performContextMenuAction(id) }
    }

    private fun chord(code: Int, meta: Int) = edit { chord(it, code, meta) }

    private fun chord(ic: InputConnection, code: Int, meta: Int) {
        val now = SystemClock.uptimeMillis()
        ic.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, code, 0, meta))
        ic.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, code, 0, meta))
    }

    private fun showEnter(k: KeyboardUi, info: EditorInfo) {
        val action = if (info.imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0) 0
            else info.imeOptions and EditorInfo.IME_MASK_ACTION
        k.enter.showIcon(when (action) {
            EditorInfo.IME_ACTION_SEND -> R.drawable.key_send
            EditorInfo.IME_ACTION_SEARCH -> R.drawable.key_search
            EditorInfo.IME_ACTION_GO -> R.drawable.key_go
            EditorInfo.IME_ACTION_DONE -> R.drawable.key_done
            EditorInfo.IME_ACTION_NEXT -> R.drawable.key_next
            else -> R.drawable.key_enter
        }, strings.t(if (action == EditorInfo.IME_ACTION_SEND) "android.key.send" else "android.key.enter"), k.palette.onThumb)
    }

    private fun enter() {
        val info = currentInputEditorInfo ?: return
        val action = info.imeOptions and EditorInfo.IME_MASK_ACTION
        val multiLine = info.inputType and EditorInfo.TYPE_TEXT_FLAG_MULTI_LINE != 0
        if (info.imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION == 0 && !multiLine &&
            action != EditorInfo.IME_ACTION_NONE && action != EditorInfo.IME_ACTION_UNSPECIFIED
        ) {
            edit { it.performEditorAction(action) }
        } else {
            chord(KeyEvent.KEYCODE_ENTER, 0)
        }
    }

    private fun nextLanguage() {
        val list = prefs.languages
        val next = list[(list.indexOf(prefs.language) + 1) % list.size]
        prefs.language = next
        ui?.language?.text = next.uppercase()
        infer.prepare(allowsRemote, language = next)
        say(strings.t("android.status.language", "language" to strings.languageName(next)))
    }

    private fun returnToPreviousKeyboard() {
        if (mode == Mode.RECORDING) cancelDictation()
        if (!switchToPreviousInputMethod()) {
            (getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager).showInputMethodPicker()
        }
    }

    private fun openSetup() {
        startActivity(Intent(this, SetupActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    // ---- Dictation --------------------------------------------------------

    private fun hasMic() = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    private fun startRecording() {
        if (sensitiveField) return say(strings.t("android.status.privateField"))
        if (!infer.canTranscribe(allowsRemote)) return say(strings.t("android.status.noModel"), error = true)
        if (!hasMic()) return say(strings.t("android.status.noPermission"), error = true)
        session++
        infer.dropPending()
        infer.prepare(allowsRemote)
        if (!recorder.start(this, prefs)) {
            setMode(Mode.IDLE)
            return say(strings.t("notice.noMicrophone"), error = true)
        }
        levelCount = 0
        audioLevel = 0f
        chunks.reset()
        if (!infer.loading) clearNotice()
        setMode(Mode.RECORDING)
        // A server gets the whole recording, and so does a model that is set to one shot.
        val remote = allowsRemote && prefs.route(prefs.language).online != null
        main.removeCallbacks(slice)
        main.removeCallbacks(endRecording) // left over from a recording that was cancelled
        if (!prefs.oneShot && !remote) main.postDelayed(slice, 500)
    }

    /** Nothing of this dictation is typed, whether it is still recorded, transcribed or cleaned up. */
    private fun cancelDictation() {
        endDictation()
        say(strings.t("notice.cancelled"))
    }

    /** Like Repeat on the desktop: the same text, without running the model again. */
    private fun typeAgain() {
        if (sensitiveField) return
        val text = lastTyped
        if (text.isEmpty()) return say(strings.t("android.status.nothingToRepeat"))
        val ic = currentInputConnection ?: return say(strings.t("android.status.insertFailed"), error = true)
        val trailingSpace = prefs.trailingSpace
        editor.post {
            if (!insert(ic, text, trailingSpace)) main.post { say(strings.t("android.status.insertFailed"), error = true) }
        }
    }

    /** The display has two short lines, and the last words say best where the dictation is. */
    private fun newest(text: String) = if (text.length <= 34) text else "…" + text.takeLast(34).substringAfter(' ')

    /**
     * Keeps listening for the shared stop delay, so the last word is not cut. Pressing again ends it now.
     * A short delay also ends once the speaker has clearly finished, as on the desktop. Someone who
     * chose a longer one wants the time.
     */
    private fun finishRecording() {
        val waiting = main.hasCallbacks(endRecording)
        main.removeCallbacks(endRecording)
        val grace = prefs.stopGraceMs
        stopAt = SystemClock.uptimeMillis() + if (waiting) 0 else grace
        stopWhenQuiet = grace <= SYLLABLE_GRACE_MS
        endRecording.run()
    }

    private var stopAt = 0L
    private var stopWhenQuiet = false
    private val endRecording = object : Runnable {
        override fun run() {
            if (mode != Mode.RECORDING) return
            val left = stopAt - SystemClock.uptimeMillis()
            if (left <= 0 || stopWhenQuiet && recorder.speechHasEnded()) endRecording()
            else main.postDelayed(this, if (stopWhenQuiet) minOf(left, 40L) else left)
        }
    }

    private fun endRecording() {
        val pcm = recorder.stop()
        if (!chunks.started && pcm.size < Recorder.RATE / 3) {
            setMode(Mode.IDLE)
            return say(strings.t("notice.recordingShort"))
        }
        transcribingSession = session
        // The last slice was news while talking; now the display says what is happening.
        if (chunks.started && noticeLevel == Level.INFO && !infer.loading) clearNotice()
        setMode(Mode.TRANSCRIBING)
        val current = session
        val language = prefs.language
        chunks.finish(pcm) { rest, start ->
            setMode(Mode.TRANSCRIBING)
            if (rest.isEmpty()) onTranscript(current, "")
            else infer.transcribe(current, rest, language, allowsRemote, start)
        }
    }

    override fun onTranscript(session: Int, text: String) {
        if (chunks.accept(session, text)) return
        if (session != this.session || sensitiveField || !isInputViewShown) return
        val heard = chunks.complete(text)
        if (prefs.cleanup.optBoolean("enabled") && heard.isNotBlank()) setMode(Mode.CLEANING)
        Cleanup.run(prefs, strings, heard) { cleaned, problem ->
            if (session != this.session || sensitiveField || !isInputViewShown) return@run
            type(cleaned, session)
            if (problem != null) say(problem, error = true)
        }
    }

    private fun type(text: String, session: Int) {
        setMode(Mode.IDLE)
        var out = Native.transform(text, prefs.removePunctuation, prefs.lowercase, prefs.capitalizeI)
        if (shiftOn) out = out.uppercase()
        if (out.isBlank()) return say(strings.t("notice.noSpeech"))
        // Before typing, so that a text the field refused can still be typed again.
        lastTyped = out
        renderAll()
        val ic = currentInputConnection ?: return say(strings.t("android.status.insertFailed"), error = true)
        val trailingSpace = prefs.trailingSpace
        editor.post {
            val inserted = insert(ic, out, trailingSpace)
            main.post {
                if (!inserted) say(strings.t("android.status.insertFailed"), error = true)
                else if (returnAfter) returnOnceWritten(ic, out, session)
            }
        }
    }

    /**
     * Apps receive text asynchronously, and switching keyboards too early can lose it.
     * Leave only after the field really ends with the dictation; otherwise stay.
     */
    private fun returnOnceWritten(ic: InputConnection, text: String, session: Int, attempt: Int = 0) {
        fun stale() = session != this.session || mode != Mode.IDLE || !returnAfter
        if (stale()) return
        fun plain(value: CharSequence) = value.filter { it.isLetterOrDigit() }.toString().lowercase()
        editor.post {
            // Asking waits until the app has handled the insertion.
            val field = ic.getTextBeforeCursor(text.length + 64, 0)
            val hidden = field != null && field.isEmpty() // terminals and games do not share their text
            val written = field != null && plain(field).endsWith(plain(text))
            main.post {
                when {
                    stale() -> Unit
                    written || (hidden && attempt >= 10) -> switchToPreviousInputMethod()
                    attempt < 10 -> main.postDelayed({ returnOnceWritten(ic, text, session, attempt + 1) }, 100)
                    else -> say(strings.t("android.status.checkText"), error = true)
                }
            }
        }
    }

    /** Commits dictated text with the spacing a typist would use. */
    private fun insert(ic: InputConnection, text: String, trailingSpace: Boolean): Boolean {
        val selected = !ic.getSelectedText(0).isNullOrEmpty()
        val before = if (selected) "" else ic.getTextBeforeCursor(1, 0)?.toString().orEmpty()
        val after = if (selected) "" else ic.getTextAfterCursor(1, 0)?.toString().orEmpty()
        var out = text.trim()
        val closing = ".,!?;:)]}…،؛؟'\"”’"
        if (before.isNotEmpty() && !before[0].isWhitespace() && before[0] !in "([{\"“‘" && out[0] !in closing) out = " $out"
        if (after.isNotEmpty() && !after[0].isWhitespace() && after[0] !in closing) out = "$out "
        if (trailingSpace && !out.last().isWhitespace()) out += " "
        ic.beginBatchEdit()
        return try {
            ic.commitText(out, 1)
        } finally {
            ic.endBatchEdit()
        }
    }

    override fun onTranscriptFailed(session: Int, error: String) {
        if (chunks.accept(session, null)) return
        if (session != this.session) return
        setMode(Mode.IDLE)
        if (error != "stuck") say(strings.dictationError(error), error = true) // onStuck already explained it
    }

    override fun onRemoteStatus(fallingBack: Boolean) {
        say(strings.t(if (fallingBack) "android.status.localFallback" else "android.status.remote"))
    }

    override fun onGpuFallback() = say(strings.t("android.status.gpuFallback"))

    private fun lifecycle(state: String) =
        strings.t("notice.speech.$state", "language" to strings.languageName(prefs.language))

    private val announceLoading = Runnable {
        if (infer.loading) notify(Level.INFO, lifecycle("loading"), null)
    }

    override fun onModelLoading() {
        // Show that recording started first; a quick load goes straight to "ready".
        main.removeCallbacks(announceLoading)
        main.postDelayed(announceLoading, 1000)
    }

    override fun onModelReady(loadMs: Long) = notify(Level.INFO, lifecycle("ready"), 2000)

    override fun onModelUnloaded() = notify(Level.INFO, lifecycle("unloaded"), 2000)

    override fun onModelFailed(error: String) {
        say(strings.t("android.status.failed", "error" to error.take(160)), error = true)
    }

    override fun onCountdown(phase: Int, secondsLeft: Int?) {
        if (noticeLevel == Level.WARNING) clearNotice()
        if (secondsLeft != null) notify(Level.WARNING, strings.t(
            if (phase == 0) "notice.modelStuckCountdown" else "notice.workerStuckCountdown", "seconds" to secondsLeft), null)
    }

    override fun onStuck(phase: Int, seconds: Int) {
        if (mode == Mode.TRANSCRIBING) setMode(Mode.IDLE)
        say(strings.t(if (phase == 0) "notice.modelStuckStopped" else "notice.workerStuckStopped", "seconds" to seconds), error = true, ms = 9000)
    }

    // ---- Rendering --------------------------------------------------------

    private var idleSince = 0L

    private fun setMode(next: Mode) {
        if (next == Mode.IDLE && mode != Mode.IDLE) idleSince = SystemClock.uptimeMillis()
        mode = next
        // Talking is not touching: without this the phone locks in the middle of a dictation.
        // While recording, Recorder also renews the screen timeout.
        window?.window?.run {
            if (next == Mode.IDLE) clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        renderAll()
    }

    private fun clearNotice() {
        main.removeCallbacks(expireNotice)
        notice = null
        noticeLevel = Level.INFO
        renderStatus()
    }

    private fun notify(level: Level, text: String, ms: Long?) {
        if (notice != null && noticeLevel > level) return
        main.removeCallbacks(expireNotice)
        notice = text
        noticeLevel = level
        if (ms != null) main.postDelayed(expireNotice, ms)
        renderStatus()
    }

    private fun say(text: String, error: Boolean = false, ms: Long = 7000) =
        notify(if (error) Level.ERROR else Level.INFO, text, if (error) ms else 2000)

    private fun renderAll() {
        val k = ui ?: return
        k.shift.setToggled(shiftOn)
        k.setReturnAfter(returnAfter, prefs.autoReturn)
        k.setAgain(cancels = mode != Mode.IDLE, available = lastTyped.isNotEmpty() && !sensitiveField)
        k.shift.showIcon(R.drawable.key_shift, strings.t("android.key.shift"), when {
            sensitiveField -> k.palette.off
            shiftOn -> k.palette.onBlue
            else -> k.palette.ink
        })
        k.setTalking(
            mode == Mode.RECORDING,
            when (mode) {
                Mode.RECORDING -> strings.t("android.key.finish")
                else -> strings.t("android.key.talk")
            },
            usable = !sensitiveField,
        )
        renderWave()
        renderStatus()
    }

    private fun renderStatus() {
        val k = ui ?: return
        val recording = mode == Mode.RECORDING
        val text = when {
            sensitiveField -> strings.t("android.status.privateField")
            notice != null -> notice.orEmpty()
            recording -> strings.t("android.status.recording")
            mode == Mode.TRANSCRIBING -> strings.t("overlay.transcribing").removePrefix("🎙").trim()
            mode == Mode.CLEANING -> strings.t("overlay.cleaning")
            else -> strings.t("android.status.idle")
        }
        val problem = notice != null && noticeLevel != Level.INFO
        k.showStatus(text, recording, problem)
        // Problems need the whole line.
        k.returnAfter.visibility = if (sensitiveField || problem) View.GONE else View.VISIBLE
    }

    private fun pushLevel(level: Float) {
        if (mode != Mode.RECORDING) return
        audioLevel = level
        levelCount++
        if (levelCount % 2 == 0) renderWave()
    }

    private fun renderWave() {
        ui?.wave?.show(if (mode == Mode.RECORDING) audioLevel else 0f, live = mode != Mode.IDLE)
    }
}
