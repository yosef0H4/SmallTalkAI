package ai.smalltalk.android

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.LayoutInflater
import android.view.View
import android.view.WindowInsetsController
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.widget.TextView
import ai.smalltalk.android.Dictation.Mode
import dev.shebang.devboard.ime.DevBoardService
import dev.shebang.devboard.ime.Lang
import dev.shebang.devboard.settings.Settings
import dev.shebang.devboard.settings.StripMode
import dev.shebang.devboard.view.KeyIcon
import dev.shebang.devboard.view.KeyIcons
import dev.shebang.devboard.view.KeyboardTheme
import dev.shebang.devboard.view.TopBarView
import dev.shebang.devboard.view.TopStripView
import java.util.Locale

/** The model stays ready this long for someone who talks. Those who only type never load it. */
private const val TALKED_LATELY_MS = 10 * 60_000L

/**
 * The full keyboard. Typing is Shebang DevBoard's (the :keyboard module); this adds the app's look and settings, and
 * a talk key that is always there. Everything else keeps working while someone talks: what was said goes where the
 * cursor is when they finish. The voice-only keyboard ([DictationIme]) is this one without the letters.
 */
open class KeyboardIme : DevBoardService(), Dictation.Host {
    protected lateinit var prefs: Prefs
    final override lateinit var strings: Strings
        private set
    protected lateinit var voice: Dictation
        private set
    private lateinit var palette: Palette
    private var spoken = ""
    private var currentField: String? = null
    private var talkedAt = 0L

    private var talk: TalkBar? = null
    /** Says beside the talk key what went wrong. */
    private var status: TextView? = null
    private var pressedAt = 0L

    /** Moving the cursor reads the field, which waits for its app, so it has its own thread. */
    private val editorThread = HandlerThread("editor").apply { start() }
    protected val editor = Handler(editorThread.looper)
    private var slide: CursorSlide? = null

    override val sensitive get() = field.isPassword
    override val capitals get() = shiftLocked

    /** The labels follow the app's language, which need not be the phone's. */
    override fun attachBaseContext(base: Context) {
        val language = Prefs(base).uiLanguage
        super.attachBaseContext(if (language == "auto") base
            else base.createConfigurationContext(Configuration().apply { setLocale(Locale.forLanguageTag(language)) }))
    }

    /**
     * Android builds its own buttons under the keys with this. They look for the keyboard in the context they are made
     * with, and "hide the keyboard" does nothing when they find only the one with the language above.
     */
    override fun getSystemService(name: String): Any? = super.getSystemService(name).let {
        if (it is LayoutInflater) it.cloneInContext(this) else it
    }

    override fun onCreate() {
        prefs = Prefs(this)
        spoken = prefs.uiLanguage
        strings = Strings(this)
        palette = Palette.of(this, prefs)
        voice = Dictation(this, prefs, this)
        // Not this keyboard: the icons outlive it.
        val app = applicationContext
        KeyIcons.source = { app.getDrawable(drawable(it)) }
        super.onCreate()
        KeyboardCall.started(this)
    }

    override fun onDestroy() {
        KeyboardCall.ended(this)
        voice.close()
        editorThread.quitSafely()
        super.onDestroy()
    }

    // ---- What the keyboard asks for ----------------------------------------

    override fun look(): KeyboardTheme {
        val p = Palette.of(this, prefs)
        return KeyboardTheme(
            isDark = p.dark, background = p.face, key = p.lt, keyFunctional = p.face, keyPressed = p.face,
            keyText = p.ink, keyTextSecondary = p.off, accent = p.thumb, onAccent = p.onThumb,
            popup = p.tip, popupText = p.ink, stripText = p.ink, trail = p.heading, fix = p.heading, danger = p.redInk,
            hi = p.hi, lt = p.lt, sh = p.sh, dk = p.dk, field = p.field,
            pressed = p.blue, onPressed = p.onBlue, cancel = p.red, hint = p.hint, line = line,
        )
    }

    private fun drawable(icon: KeyIcon) = when (icon) {
        KeyIcon.BACKSPACE -> R.drawable.key_delete
        KeyIcon.ENTER -> R.drawable.key_enter
        KeyIcon.SEARCH -> R.drawable.key_search
        KeyIcon.GO -> R.drawable.key_go
        KeyIcon.SEND -> R.drawable.key_send
        KeyIcon.DONE -> R.drawable.key_done
        KeyIcon.NEXT -> R.drawable.key_next
        KeyIcon.SHIFT -> R.drawable.key_shift
        KeyIcon.SHIFT_ON -> R.drawable.key_shift_on
        KeyIcon.SHIFT_LOCK -> R.drawable.key_shift_lock
        KeyIcon.SPACE -> R.drawable.key_space
        KeyIcon.EMOJI -> R.drawable.key_emoji
        KeyIcon.CLIPBOARD -> R.drawable.key_clipboard
        KeyIcon.SETTINGS -> R.drawable.key_settings
        KeyIcon.HAND_LEFT -> R.drawable.key_hand_left
        KeyIcon.HAND_RIGHT -> R.drawable.key_hand_right
        KeyIcon.FULL -> R.drawable.key_full
        KeyIcon.SELECT -> R.drawable.key_select
        KeyIcon.COPY -> R.drawable.key_copy
        KeyIcon.CUT -> R.drawable.key_cut
        KeyIcon.PASTE -> R.drawable.key_paste
        KeyIcon.UNDO -> R.drawable.key_undo
        KeyIcon.REDO -> R.drawable.key_redo
        KeyIcon.MENU -> R.drawable.key_menu
        KeyIcon.REPEAT -> R.drawable.key_repeat
        KeyIcon.SIZE -> R.drawable.key_size
        KeyIcon.BACK -> R.drawable.key_go_back
        KeyIcon.PIN -> R.drawable.key_pin
        KeyIcon.CLOSE -> R.drawable.key_close
        KeyIcon.RECENT -> R.drawable.key_recent
        KeyIcon.PEOPLE -> R.drawable.key_people
        KeyIcon.ANIMALS -> R.drawable.key_animals
        KeyIcon.FOOD -> R.drawable.key_food
        KeyIcon.TRAVEL -> R.drawable.key_travel
        KeyIcon.ACTIVITIES -> R.drawable.key_activities
        KeyIcon.OBJECTS -> R.drawable.key_objects
        KeyIcon.SYMBOLS -> R.drawable.key_symbols
        KeyIcon.FLAGS -> R.drawable.key_flags
        KeyIcon.KEYBOARD -> R.drawable.key_back
    }

    override fun openSettings() = open(SetupActivity.KEYBOARD)

    private fun open(page: String) =
        startActivity(Intent(this, SetupActivity::class.java).setAction(page).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))

    /** Where the thing is that is still missing to talk. */
    private fun openMissing() = open(if (voice.hasModel) SetupActivity.KEYBOARD else SetupActivity.MODELS)

    override fun saveOneHanded(on: Boolean, left: Boolean) {
        prefs.hand = if (!on) "full" else if (left) "left" else "right"
        applySettings()
    }

    override fun saveOneHandedWidth(share: Float) {
        prefs.handWidth = Math.round(share * 100)
        applySettings()
    }

    private val menu = KeysMenu(this)

    override fun openMenu(anchor: View) = menu.toggle(anchor, palette, strings, menuRows())

    /** What a held Settings button offers to tick. */
    protected open fun menuRows() = listOf(
        KeysMenu.Row("android.rows.words", prefs.suggestions) { prefs.suggestions = it; applySettings() },
        KeysMenu.Row("android.rows.tools", prefs.toolsRow) { prefs.toolsRow = it; applySettings() },
        KeysMenu.Row("android.rows.arabic", prefs.typing.size > 1) { prefs.typeBoth(it); applySettings() },
        KeysMenu.Row("android.rows.numbers", prefs.numberRow) { prefs.numberRow = it; applySettings() },
    )

    override fun saveLanguage(lang: Lang) {
        prefs.typingLanguage = lang.code
        followLanguage()
    }

    /** Makes the language that is spoken the one of the keys. */
    protected open fun followLanguage() = prefs.speak(lang.code)

    private fun applySettings() {
        val hand = prefs.hand
        useSettings(Settings(
            heightScale = prefs.keyScale,
            numberRow = prefs.numberRow,
            topBar = prefs.topBar,
            oneHanded = hand != "full",
            oneHandedLeft = hand == "left",
            oneHandedWidth = prefs.handWidth / 100f,
            keyPreview = prefs.keyPopups,
            haptics = prefs.haptics,
            keySounds = prefs.keySound,
            glide = prefs.glide,
            clipboardHistory = prefs.clipboardHistory,
            autocorrect = prefs.autocorrect,
            // A word that was accepted stays as it is.
            fixPreviousGlide = false,
            nextWord = prefs.suggestions && prefs.nextWords,
            spaceAfterPick = prefs.spaceAfterWord,
            // Without letters, Shift is only ever what the user pressed.
            autoCaps = prefs.autoCaps && !voiceOnly,
            doubleSpacePeriod = prefs.doubleSpace,
            learnWords = prefs.learnWords,
            adaptTaps = prefs.learnWords,
            adaptGlide = prefs.learnWords,
            rememberEmails = prefs.learnWords,
            keyHints = prefs.keySymbols,
            emojiKey = prefs.emojiKey,
            ctrlKey = prefs.ctrlKey,
            arrowKeys = prefs.arrowKeys,
            holdDelayMs = prefs.holdDelay,
            stripMode = if (voiceOnly) StripMode.BOTH else StripMode.entries.first { it.tools == prefs.toolsRow && it.words == prefs.suggestions },
            easternDigits = prefs.easternDigits,
        ), prefs.typing.map(Lang::of), Lang.of(prefs.typingLanguage))
    }

    // ---- Fields ------------------------------------------------------------

    override fun onStartInput(info: EditorInfo?, restarting: Boolean) {
        super.onStartInput(info, restarting)
        // Browsers and chat apps restart input while the same field stays focused.
        // Only a different field may end the dictation.
        val next = info?.run { "$packageName|$fieldId|$fieldName|$inputType" }
        if (!restarting || next != currentField) voice.end()
        currentField = next
        if (KeyboardCall.waiting) answer()
    }

    // ---- Opened by the floating button, also where there is nothing to type in ----

    /** Then a connected keyboard or gamepad does not keep this one away. */
    private var called = false

    /** Opens because the floating button was pressed. */
    open fun answer() {
        called = true
        requestShowSelf(0)
    }

    override fun onEvaluateInputViewShown() = super.onEvaluateInputViewShown() || called
    override fun onShowInputRequested(flags: Int, configChange: Boolean) = super.onShowInputRequested(flags, configChange) || called

    override fun onComputeInsets(outInsets: Insets) {
        super.onComputeInsets(outInsets)
        val at = IntArray(2).also { window?.window?.decorView?.getLocationOnScreen(it) }
        KeyboardCall.top = at[1] + outInsets.visibleTopInsets
    }

    override fun onWindowShown() {
        super.onWindowShown()
        KeyboardCall.answered()
        KeyboardCall.observer?.invoke()
    }

    override fun onWindowHidden() {
        super.onWindowHidden()
        called = false
        KeyboardCall.observer?.invoke()
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        prefs.file.reload()
        val translate = spoken != prefs.uiLanguage
        if (translate) {
            spoken = prefs.uiLanguage
            strings = Strings(this)
            translate()
        }
        applySettings()
        if (translate || palette != Palette.of(this, prefs)) setInputView(onCreateInputView())
        super.onStartInputView(info, restarting)
        // Android's own two buttons below the keys.
        if (Build.VERSION.SDK_INT >= 30) WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS.let {
            window?.window?.insetsController?.setSystemBarsAppearance(if (palette.dark) 0 else it, it)
        }
        if (!restarting) followLanguage()
        voice.refresh()
        if (!restarting && !sensitive) opened()
        render()
    }

    /** In a field that can be dictated into. */
    protected open fun opened() {
        if (voice.possible && SystemClock.elapsedRealtime() - talkedAt < TALKED_LATELY_MS && talkedAt > 0) voice.prepare()
    }

    @Suppress("DEPRECATION") // These are this keyboard's own resources (attachBaseContext), and it cannot be made again.
    private fun translate() {
        val locale = if (spoken == "auto") applicationContext.resources.configuration.locales[0] else Locale.forLanguageTag(spoken)
        resources.updateConfiguration(Configuration(resources.configuration).apply { setLocale(locale) }, resources.displayMetrics)
    }

    override fun onFinishInput() {
        super.onFinishInput()
        voice.end()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        menu.close()
        voice.end()
        super.onFinishInputView(finishingInput)
    }

    // ---- Talking -----------------------------------------------------------

    override fun onViewsMade(strip: TopStripView) {
        palette = Palette.of(this, prefs)
        KeyIcons.forget()
        menu.close()
        slide = null
        val key = TalkBar(this, palette) { prefs.haptics }
        key.onTap = {
            pressedAt = SystemClock.uptimeMillis()
            if (voice.mode != Mode.RECORDING) talkedAt = SystemClock.elapsedRealtime()
            // The second press on a key that said it cannot work goes to where that is set right.
            if (voice.mode == Mode.IDLE && !voice.possible && voice.noticeLevel == Dictation.Level.ERROR) openMissing()
            else voice.toggle()
        }
        talk = key
        val words = TextView(this).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.CENTER_VERTICAL
            textDirection = View.TEXT_DIRECTION_LOCALE
            setPadding(dp(8), 0, dp(8), 0)
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            setOnClickListener { if (!voice.possible) openMissing() else voice.dismiss() }
        }
        status = words
        strip.setVoiceViews(key, words, big = voiceOnly)
        render()
    }

    override fun onRepeat() {
        // Right after one ended, the press was meant to cancel it.
        if (voice.mode != Mode.IDLE) voice.cancel() else if (voice.rested) voice.typeAgain()
    }

    override fun write(text: String, session: Int?) {
        if (currentInputConnection == null) voice.say(strings.t("android.status.insertFailed"), error = true)
        else writeDictation(text, prefs.trailingSpace)
    }

    override val talking get() = voice.mode != Mode.IDLE

    override fun render() {
        renderStatus()
        voice.renderWave()
    }

    override fun renderStatus() {
        val key = talk ?: return
        val recording = voice.mode == Mode.RECORDING
        val busy = voice.mode != Mode.IDLE
        val problem = voice.notice != null && voice.noticeLevel != Dictation.Level.INFO
        // What failed once is not tried again just because a field opens.
        if (voice.noticeLevel == Dictation.Level.ERROR) talkedAt = 0
        // What the last press ended with stays a moment; otherwise the key says what it is for.
        val said = voice.notice != null && !problem && SystemClock.uptimeMillis() - maxOf(voice.idleSince, pressedAt) < 3000
        fun t(name: String) = strings.t(name)
        val ink = if (sensitive) palette.off else palette.ink
        val label = t(if (recording) "android.key.finish" else "android.key.talk")
        val text = when {
            recording -> null
            // The row above says the rest.
            voiceOnly -> label
            busy || said -> voice.status
            else -> label
        }
        key.show(TalkBar.Face(
            if (recording) R.drawable.key_stop else R.drawable.key_record, text,
            if (text == label) label else "$label. ${voice.status}",
            if (recording) (if (palette.dark) palette.redInk else palette.red) else ink, ink,
            if (busy) palette.field else palette.lt, sunken = busy, small = text != label,
        ))
        strip?.buttons?.setRepeat(if (busy) TopBarView.Repeat.CANCELS
            else if (Dictation.lastTyped.isNotEmpty() && !sensitive) TopBarView.Repeat.READY else TopBarView.Repeat.NOTHING)
        val words = status ?: return
        strip?.setVoice(!sensitive && (problem || (voiceOnly && (busy || voice.notice != null))))
        words.setTextColor(if (problem) palette.redInk else palette.ink)
        words.text = voice.status
    }

    override fun renderWave(level: Float, live: Boolean) {
        talk?.wave?.show(level, live)
    }

    // ---- Moving through the text with Space ----------------------------------

    private val slides = SpaceSlide(object : SpaceSlide.Host {
        override val display get() = slide
        override val density get() = resources.displayMetrics.density
        override val letters get() = !byWords && !prefs.slideWords
        override val field get() = currentField
        override val terminal get() = this@KeyboardIme.field.isTerminal
        // Our own app answers on the thread that asks.
        override val blind get() = sensitive || terminal || currentInputEditorInfo?.packageName == packageName
        override val busy get() = voice.mode != Mode.IDLE
        override fun place() {
            val area = area ?: return
            val (top, bottom) = spaceBar() ?: return
            val it = slide ?: CursorSlide(this@KeyboardIme, palette).also { slide = it; area.overlay.add(it) }
            it.setBounds(0, 0, area.width, area.height)
            it.stand(top, bottom)
        }
        override fun begin(): Boolean {
            if (prefs.haptics) area?.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            return selects
        }
        override fun tick() { if (prefs.haptics) area?.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK) }
        override fun edit(action: (InputConnection) -> Unit) {
            val connection = currentInputConnection ?: return
            editor.post { action(connection) }
        }
        override fun later(delay: Long, action: (InputConnection) -> Unit) {
            editor.postDelayed({ currentInputConnection?.let(action) }, delay)
        }
    })

    override fun startSlide(x: Float, y: Float): Boolean {
        slides.down(x, y)
        slides.open()
        return true
    }
    override fun moveSlide(x: Float, y: Float) = slides.move(x, y)
    override fun endSlide(x: Float, y: Float, cancelled: Boolean) { slides.up(x, y, cancelled) }

    companion object {
        fun forget(context: Context) = forgetLearned(context)
    }
}
