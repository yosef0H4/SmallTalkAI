package ai.smalltalk.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.inputmethodservice.InputMethodService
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
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import kotlin.math.abs

/** The longest stop delay that is only there to keep the last word, as on the desktop. */
private const val SYLLABLE_GRACE_MS = 500L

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
        strings = Strings(this)
        infer = InferClient.forKeyboard(this, this)
    }

    override fun onCreateInputView(): View {
        val keyboard = KeyboardUi(this, Palette.of(this, prefs), prefs, strings)
        ui = keyboard
        wire(keyboard)
        // The bar count depends on the measured width.
        keyboard.wave.addOnLayoutChangeListener { view, left, _, right, _, oldLeft, _, oldRight, _ ->
            if (right - left != oldRight - oldLeft) view.post { renderWave() }
        }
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
        for (key in listOf(k.talk, k.shift, k.language)) {
            key.isEnabled = !sensitiveField
            key.alpha = if (sensitiveField) 0.45f else 1f
        }
    }

    override fun onStartInputView(info: EditorInfo, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        // Rebuild when the theme may have changed.
        val palette = Palette.of(this, prefs)
        if (ui?.palette != palette) setInputView(onCreateInputView())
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
        k.returnAfter.setOnClickListener {
            if (prefs.haptics) it.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            returnAfter = !returnAfter
            k.setReturnAfter(returnAfter)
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
                cancelled -> cancelRecording()
                finishOnRelease || prefs.talkMode == "hold" || (held && prefs.talkMode == "both") -> finishRecording()
                else -> renderAll() // keep listening until the next tap
            }
            finishOnRelease = false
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

    /** Tap = space; drag = move the cursor; with Shift on, drag selects. */
    private inner class SpaceTouch : KeyTouch {
        private var startX = 0f
        private var moved = false
        private val step get() = 8f * resources.displayMetrics.density
        // The rest belongs to the editor thread.
        private var anchor = -1
        private var focus = -1
        private var length = 0
        private var offset = 0
        // The selection this key last made. Editors report it sorted, which loses the moving end.
        private var lastAnchor = -1
        private var lastFocus = -1

        override fun down(key: KeyView, event: MotionEvent) {
            startX = event.x
            moved = false
        }

        override fun move(key: KeyView, event: MotionEvent) {
            val steps = ((event.x - startX) / step).toInt()
            if (steps == 0) return
            val first = !moved
            moved = true
            startX += steps * step
            val held = shiftTouch?.down == true
            val selecting = held || shiftOn
            if (held) shiftTouch?.usedForSelection = true
            edit { drag(it, steps, selecting, first) }
        }

        private fun drag(ic: InputConnection, steps: Int, selecting: Boolean, first: Boolean) {
            if (first) locate(ic)
            // A quick swipe covers more text than a slow, exact drag.
            val distance = if (abs(steps) > 2) steps * 3 else steps
            if (anchor >= 0 && focus >= 0) {
                val next = (focus + distance).coerceIn(0, length)
                val nextAnchor = if (selecting) anchor else next
                if (ic.setSelection(nextAnchor + offset, next + offset)) {
                    anchor = nextAnchor
                    focus = next
                    lastAnchor = nextAnchor + offset
                    lastFocus = next + offset
                    return
                }
                anchor = -1
            }
            val code = if (steps > 0) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT
            repeat(abs(distance)) { chord(ic, code, if (selecting) KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON else 0) }
        }

        private fun locate(ic: InputConnection) {
            anchor = -1
            focus = -1
            val surrounding = if (android.os.Build.VERSION.SDK_INT >= 31) ic.getSurroundingText(8192, 8192, 0) else null
            if (android.os.Build.VERSION.SDK_INT >= 31 && surrounding != null && surrounding.offset >= 0) {
                length = surrounding.text.length
                offset = surrounding.offset
                anchor = surrounding.selectionStart
                focus = surrounding.selectionEnd
            } else {
                val text = ic.getExtractedText(ExtractedTextRequest(), 0)
                if (text?.text != null) {
                    length = text.text.length
                    offset = text.startOffset
                    anchor = text.selectionStart
                    focus = text.selectionEnd
                }
            }
            if (anchor != focus && anchor + offset == lastFocus && focus + offset == lastAnchor) {
                anchor = focus.also { focus = anchor }
            }
        }

        override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
            if (cancelled) return
            move(key, event)
            if (!moved) edit { if (!it.commitText(" ", 1)) chord(it, KeyEvent.KEYCODE_SPACE, 0) }
        }
    }

    private inner class DeleteTouch : KeyTouch {
        private var repeats = 0
        private val repeater = object : Runnable {
            override fun run() {
                deleteOnce(word = repeats > 12)
                repeats++
                main.postDelayed(this, if (repeats > 12) 120 else 55)
            }
        }

        override fun down(key: KeyView, event: MotionEvent) {
            repeats = 0
            deleteOnce(word = false)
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
        val trimmed = before.trimEnd()
        val cut = trimmed.lastIndexOfAny(charArrayOf(' ', '\n', '\t')) + 1
        val count = (before.length - cut).coerceAtLeast(1)
        ic.deleteSurroundingText(count, 0)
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
        }, strings.t(if (action == EditorInfo.IME_ACTION_SEND) "android.key.send" else "android.key.enter"))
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
        if (mode == Mode.RECORDING) cancelRecording()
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
        val remote = allowsRemote && prefs.remoteFor(prefs.language) != null
        main.removeCallbacks(slice)
        main.removeCallbacks(endRecording) // left over from a recording that was cancelled
        if (!prefs.oneShot && !remote) main.postDelayed(slice, 500)
    }

    private fun cancelRecording() {
        recorder.cancel()
        chunks.reset()
        session++
        setMode(Mode.IDLE)
        say(strings.t("notice.cancelled"))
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

    private fun setMode(next: Mode) {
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
        k.setReturnAfter(returnAfter)
        k.shift.showIcon(R.drawable.key_shift, strings.t("android.key.shift"), if (shiftOn) k.palette.accent else k.palette.ink)
        k.setTalking(
            mode == Mode.RECORDING,
            when (mode) {
                Mode.RECORDING -> strings.t("android.key.finish")
                else -> strings.t("android.key.talk")
            },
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
        k.status.text = (if (recording) "● " else "○ ") + text
        // Problems need the whole line.
        k.returnAfter.visibility = if (sensitiveField || (notice != null && noticeLevel != Level.INFO)) View.GONE else View.VISIBLE
        k.status.setTextColor(if (notice != null && noticeLevel != Level.INFO) k.palette.danger else k.palette.screenInk)
    }

    private fun pushLevel(level: Float) {
        if (mode != Mode.RECORDING) return
        audioLevel = level
        levelCount++
        if (levelCount % 2 == 0) renderWave()
    }

    private fun renderWave() {
        val keyboard = ui ?: return
        keyboard.wave.text = Native.waveform(if (mode == Mode.RECORDING) audioLevel else 0f, keyboard.waveBars)
        keyboard.wave.alpha = if (mode == Mode.RECORDING) 1f else 0.45f
    }
}
