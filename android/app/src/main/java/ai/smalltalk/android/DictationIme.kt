package ai.smalltalk.android

import android.view.inputmethod.InputConnection
import ai.smalltalk.android.Dictation.Mode

/**
 * The voice-only keyboard, for people who type with another one: the full keyboard with a big talk key in place of the
 * letters. Here is only what someone who comes for one dictation needs. Everything else belongs in [KeyboardIme].
 */
class DictationIme : KeyboardIme() {
    override val voiceOnly get() = true
    private var followedKeyboard = false

    // Voice input is useful with a hardware keyboard attached too, so always show.
    override fun onEvaluateInputViewShown(): Boolean {
        super.onEvaluateInputViewShown()
        return true
    }

    /** Who asks for the keys wants letters. */
    override fun answer() = if (KeyboardCall.enabled(this)) switchInputMethod(KeyboardCall.id(this)) else super.answer()

    override fun opened() {
        if (voice.prepare() && prefs.autoStart && voice.mode != Mode.RECORDING) voice.startRecording()
    }

    override fun menuRows() = listOf(
        KeysMenu.Row("win.auto_start", prefs.autoStart) { prefs.autoStart = it },
        KeysMenu.Row("win.auto_return", prefs.autoReturn) { prefs.autoReturn = it },
    )

    // ---- The language that is spoken, which need not be one that the keys can write ----

    override fun followLanguage() {
        if (followedKeyboard) return
        followedKeyboard = true
        prefs.followKeyboard()
    }

    private val nextSpoken get() = prefs.languages.let { it[(it.indexOf(prefs.language) + 1) % it.size] }
    override fun languageButton() = if (prefs.switchesLanguage) nextSpoken.uppercase() else null
    override fun changeLanguage() {
        voice.useLanguage(nextSpoken)
        applyBar()
        voice.say(strings.t("android.status.language", "language" to strings.languageName(prefs.language)))
    }

    // ---- Going back ----------------------------------------------------------

    override fun write(text: String, session: Int?) {
        super.write(text, session)
        val connection = currentInputConnection ?: return
        if (session != null && !searching) returnOnceWritten(connection, text, session)
    }

    /**
     * Apps receive text asynchronously, and switching keyboards too early can lose it.
     * Leave only after the field really ends with the dictation; otherwise stay.
     */
    private fun returnOnceWritten(ic: InputConnection, text: String, session: Int, attempt: Int = 0) {
        fun stale() = session != voice.session || voice.mode != Mode.IDLE || !prefs.autoReturn
        if (stale()) return
        fun plain(value: CharSequence) = value.filter { it.isLetterOrDigit() }.toString().lowercase()
        editor.post {
            // Asking waits until the app has handled the insertion.
            val field = ic.getTextBeforeCursor(text.length + 64, 0)
            val hidden = field != null && field.isEmpty() // terminals and games do not share their text
            val written = field != null && plain(field).endsWith(plain(text))
            mainExecutor.execute {
                when {
                    stale() -> Unit
                    written || (hidden && attempt >= 10) -> switchToPreviousInputMethod()
                    attempt < 10 -> editor.postDelayed({ mainExecutor.execute { returnOnceWritten(ic, text, session, attempt + 1) } }, 100)
                    else -> voice.say(strings.t("android.status.checkText"), error = true)
                }
            }
        }
    }
}
