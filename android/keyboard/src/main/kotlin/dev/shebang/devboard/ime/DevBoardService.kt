package dev.shebang.devboard.ime

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.inputmethodservice.InputMethodService
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.Size
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InlineSuggestionsRequest
import android.view.inputmethod.InlineSuggestionsResponse
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.LinearLayout
import android.widget.inline.InlinePresentationSpec
import androidx.annotation.RequiresApi
import androidx.autofill.inline.UiVersions
import androidx.autofill.inline.common.ImageViewStyle
import androidx.autofill.inline.common.TextViewStyle
import androidx.autofill.inline.common.ViewStyle
import androidx.autofill.inline.v1.InlineSuggestionUi
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import dev.shebang.devboard.dict.Dictionary
import dev.shebang.devboard.dict.PersonalWords
import dev.shebang.devboard.dict.Suggester
import dev.shebang.devboard.glide.SpaceHabit
import dev.shebang.devboard.glide.GlideOutcomes
import dev.shebang.devboard.glide.GlideAdaptation
import dev.shebang.devboard.glide.TapModel
import dev.shebang.devboard.glide.PathMatch
import dev.shebang.devboard.glide.GlideLanguage
import dev.shebang.devboard.glide.GlideResult
import dev.shebang.devboard.glide.GlideSession
import dev.shebang.devboard.glide.KeyLayoutModel
import dev.shebang.devboard.input.CharDispatch
import dev.shebang.devboard.input.CtrlTool
import dev.shebang.devboard.input.KeyEventMapper
import dev.shebang.devboard.input.KeyEventPlan
import dev.shebang.devboard.input.KeySender
import dev.shebang.devboard.input.ModState
import dev.shebang.devboard.input.Modifier
import dev.shebang.devboard.input.ModifierState
import dev.shebang.devboard.layout.BarConfig
import dev.shebang.devboard.layout.BarItem
import dev.shebang.devboard.layout.FieldVariant
import dev.shebang.devboard.layout.Key
import dev.shebang.devboard.layout.KeyAction
import dev.shebang.devboard.layout.KeyCodeNames
import dev.shebang.devboard.layout.KeyboardGeometry
import dev.shebang.devboard.layout.LayoutDef
import dev.shebang.devboard.settings.AppProfiles
import dev.shebang.devboard.settings.Settings
import dev.shebang.devboard.view.EmojiPanelView
import dev.shebang.devboard.view.ImeRootView
import dev.shebang.devboard.view.KeyIcons
import dev.shebang.devboard.view.KeyPopup
import dev.shebang.devboard.view.KeyboardTheme
import dev.shebang.devboard.view.KeyboardView
import dev.shebang.devboard.view.ShiftState
import dev.shebang.devboard.view.TerminalBarView
import dev.shebang.devboard.view.TopStripView
import java.util.concurrent.Executors
import kotlin.math.roundToInt
import dev.shebang.devboard.R

/**
 * The keyboard, except for what is the app's own: it gives the settings ([useSettings]) and the look ([look]), opens
 * its settings, puts its talk key in the strip ([strip]) and writes what was said ([writeDictation]).
 */
abstract class DevBoardService : InputMethodService(), KeyboardView.Listener, TerminalBarView.Listener, TextInputController.Ui,
    GlideSession.Listener, TextInputController.Learner, dev.shebang.devboard.view.EmojiPanelView.Listener,
    dev.shebang.devboard.view.ClipboardPanelView.Listener, dev.shebang.devboard.view.OneHandedPanelView.Listener {

    private enum class Mode { TEXT, CODE }

    private lateinit var layouts: LayoutRepository
    private val loaders = HashMap<Lang, LanguageLoader>()
    private val bundles = HashMap<Lang, LanguageBundle>()
    private lateinit var glideSession: GlideSession
    private lateinit var feedback: Feedback
    /** Whether letters turning into spaces helps this user, and a space made so whose fate the next key tells. */
    private lateinit var spaceHabit: SpaceHabit
    /** How recent glides ended up, for the diagnostics. */
    private lateinit var glideOutcomes: GlideOutcomes
    private var spaceCheckPending = false
    private lateinit var text: TextInputController
    private val main = Handler(Looper.getMainLooper())
    /** Reads repeated within one event come from here (B29). */
    private val reads = ReadCache { main.postAtFrontOfQueue(it) }
    private val background = Executors.newSingleThreadExecutor { r -> Thread(r, "devboard-bg").apply { isDaemon = true } }

    protected var settings = Settings()
        private set
    /** The alphabets, and the one that shows. */
    private var langs = listOf(Lang.ENGLISH)
    protected var lang = Lang.ENGLISH
        private set
    private var theme: KeyboardTheme? = null
    /** Counts autofill responses, so chips still inflating for an older one are dropped. */
    private var autofillGeneration = 0
    private lateinit var appProfiles: AppProfiles
    /** The app the current field belongs to (its package name), for its own mode and bar. */
    private var currentApp = ""
    private val modifiers = ModifierState()

    private var root: ImeRootView? = null
    protected var strip: TopStripView? = null
        private set
    private var keyboard: KeyboardView? = null
    /** The keys and, in one-handed mode, the side panel beside them; hidden while a panel replaces the keys. */
    private var keysRow: LinearLayout? = null
    private var oneHandPanel: dev.shebang.devboard.view.OneHandedPanelView? = null
    private var popup: KeyPopup? = null
    /** The emoji panel, shown in place of the keys while open. */
    private var emojiPanel: dev.shebang.devboard.view.EmojiPanelView? = null
    private var emojiGroups: List<Pair<String, List<String>>>? = null
    /** The clipboard history panel, likewise. */
    private var clipPanel: dev.shebang.devboard.view.ClipboardPanelView? = null
    private lateinit var clipHistory: ClipboardHistory

    private var mode = Mode.TEXT
    /** Which of the pages of symbols shows. */
    private var page = LayoutRepository.Page.SYMBOLS
    protected var field: FieldInfo = FieldInfo.from(null)
        private set
    private var ownField = false
    private var geometry: KeyboardGeometry? = null
    private var geometryVersion = 0
    private var glideModel: KeyLayoutModel? = null
    private var glideLanguage: GlideLanguage? = null
    /** The words the keyboard knows right now; replaced when the learned vocabulary is rebuilt. */
    private var bundle: LanguageBundle? = null
    /** A rebuilt bundle waiting for a moment when no glide is in flight and nothing is staged. */
    private var pendingBundle: LanguageBundle? = null
    private lateinit var personal: PersonalWords
    private lateinit var adaptation: GlideAdaptation
    /** Where this user's taps land on each key, for weighing typing slips. */
    private lateinit var tapAdaptation: GlideAdaptation
    /** The glide in progress (its session id), or -1. */
    private var glideId = -1
    private var glideCapitalize = false
    private var glideTrailingSpace = false
    /** When the glide being decoded came down and lifted, for its duration in the diagnostics. */
    private var glideDownAt = 0L
    private var glideUpAt = 0L
    private var autoShifted = false
    /** Something was typed since the symbols came up. */
    private var typedSymbol = false

    // ---- The app's part ------------------------------------------------------------------------------

    /** The colours, for the light or dark of now. */
    protected abstract fun look(): KeyboardTheme
    protected abstract fun openSettings()
    /** Settings was held: what is shown above the letters is chosen below [anchor]. */
    protected abstract fun openMenu(anchor: View)
    /** The user chose a side, or the whole width, on the keyboard itself. */
    protected abstract fun saveOneHanded(on: Boolean, left: Boolean)
    /** The user chose how much of the width the keys have in one-handed mode. */
    protected abstract fun saveOneHandedWidth(share: Float)
    /** The user changed the alphabet. */
    protected abstract fun saveLanguage(lang: Lang)
    /** The views were made: the app puts its talk key in the strip. */
    protected abstract fun onViewsMade(strip: TopStripView)
    /** No letters, but a big talk key. The letters only come to look for an emoji or something copied. */
    protected open val voiceOnly get() = false
    /** What the language button says, or null when there is nothing to change to. */
    protected open fun languageButton(): String? = if (langs.size > 1) lang.other.short else null
    protected open fun changeLanguage() = nextLanguage()
    /** The keys write what is looked for, not into the field. */
    protected val searching get() = query != null
    private val withoutLetters get() = voiceOnly && !searching

    /** The button that repeats the last dictation, or cancels the one that is going on. */
    protected abstract fun onRepeat()
    /** For one key: neither caps lock nor a capital the keyboard proposes. */
    private val shiftedByUser get() = keyboard?.shiftState == ShiftState.ON && !autoShifted

    private fun toggleEmoji() = if (emojiPanel?.visibility == View.VISIBLE) closePanels() else { closePanels(); openEmoji() }
    private fun toggleClipboard() = if (clipPanel?.visibility == View.VISIBLE) closePanels() else { closePanels(); openClipboard() }
    /** To that side, or over the whole width when they are there. */
    private fun moveKeys(left: Boolean) = saveOneHanded(!settings.oneHanded || settings.oneHandedLeft != left, left)

    /** The finger on the space bar moves the cursor from here on. Returns false when the app has nothing for that. */
    protected open fun startSlide(x: Float, y: Float): Boolean = false
    protected open val talking get() = false
    protected open fun moveSlide(x: Float, y: Float) = Unit
    protected open fun endSlide(x: Float, y: Float, cancelled: Boolean) = Unit
    /** Shift that the user pressed, not a capital the keyboard proposes: with it the cursor selects. */
    protected val selects get() = (keyboard?.shiftState != ShiftState.OFF && !autoShifted) || modifiers.isActive(Modifier.SHIFT)
    protected val byWords get() = modifiers.isActive(Modifier.CTRL)
    protected val area: View? get() = root?.column
    /** Where the space bar is in [area], from top to bottom. */
    protected fun spaceBar(): Pair<Float, Float>? {
        val k = keyboard ?: return null
        val space = geometry?.keys?.firstOrNull { it.action == KeyAction.SPACE } ?: return null
        val at = IntArray(2).also(k::getLocationInWindow)
        val from = IntArray(2).also { area?.getLocationInWindow(it) }
        val top = (at[1] - from[1]).toFloat()
        return top + space.top to top + space.bottom
    }

    /** Writes something that was said at the cursor, with a space before it where one is needed. */
    protected fun writeDictation(words: String, spaceAfter: Boolean) {
        query?.let { typed ->
            val asked = words.lowercase().replace(NOT_IN_A_NAME, " ").trim()
            return search(if (typed.isEmpty() || typed.endsWith(' ')) typed + asked else "$typed $asked")
        }
        text.insertDictation(words, spaceAfter)
        afterEdit()
    }

    protected val shiftLocked get() = keyboard?.shiftState == ShiftState.LOCKED

    /** What the clipboard chip offers, if anything. */
    private lateinit var clipChip: ClipboardChip
    private var clipOffer: ClipboardChip.Offer? = null

    override fun onCreate() {
        super.onCreate()
        running = this
        clipChip = ClipboardChip(this)
        clipHistory = ClipboardHistory(java.io.File(filesDir, ClipboardHistory.FILE))
        clipChip.listen {
            // Every copy the keyboard sees goes in the history (never a sensitive one), unless the history is off
            // or the copy is likely from a private field.
            if (keepsClips()) {
                clipChip.textToKeep()?.let { t -> background.execute { clipHistory.add(t) } }
                clipChip.imageToKeep()?.let { (uri, mime) -> background.execute { keepImage(uri, mime) } }
            }
            if (isInputViewShown) updateClipChip()
            if (clipPanel?.visibility == View.VISIBLE || inClips) refreshClipPanel()
        }
        layouts = LayoutRepository(this)
        glideSession = GlideSession(this)
        personal = PersonalWords.get(filesDir)
        appProfiles = AppProfiles(this)
        adaptation = GlideAdaptation.get(filesDir)
        tapAdaptation = GlideAdaptation.getTaps(filesDir)
        background.execute { adaptation.load() }
        // Where this user's taps land, learned in earlier sessions: the tap model picks it up once read.
        background.execute {
            tapAdaptation.load()
            main.post { refreshTapModel() }
        }
        feedback = Feedback(this)
        spaceHabit = SpaceHabit.get(filesDir)
        glideOutcomes = GlideOutcomes.get(filesDir)
        text = TextInputController({ ic }, this, background, main, this)
        // Identifiers from the text are scored against a glide on the current key layout.
        text.identifierScorer = { stroke, letters -> geometry?.let { PathMatch.cost(glideModelFor(it), stroke, letters) } }
        // Names the user kept joined at a full stop ("n.m") stay joined.
        text.knowsPersonalWord = { personal.knows(it) }
    }

    override fun onDestroy() {
        if (running === this) running = null
        // A copy after this would still reach this service and hand the stopped thread its history (B22).
        clipChip.stop()
        // The system's own teardown finishes the input view, which saves what was learned on the background
        // thread: it goes first, and the thread is then let finish that save rather than stopped mid-way (the
        // other order threw RejectedExecutionException and lost the field's learning).
        super.onDestroy()
        glideSession.release()
        background.shutdown()
        letGo()
    }

    private var stopped = false

    /** The system can hold on to a stopped keyboard for minutes: its words and views must not wait for that. */
    private fun letGo() {
        stopped = true
        for ((of, loader) in loaders) loader.remove(words(of))
        loaders.clear()
        wordListeners.clear()
        bundles.clear()
        bundle = null
        pendingBundle = null
        glideLanguage = null
        text.suggester = null
        text.predictionModel = null
        text.nextWordModel = null
        root?.removeAllViews()
        root = null
        strip = null
        keyboard = null
        keysRow = null
        oneHandPanel = null
        popup = null
        emojiPanel = null
        emojiGroups = null
        clipPanel = null
    }

    // ---- Settings ------------------------------------------------------------------------------------

    /** The buttons beside the talk key, and a terminal's keys. */
    protected fun applyBar() {
        keyboard?.ctrlTools = settings.ctrlKey && !field.isTerminal
        val s = strip ?: return
        // While something is looked for, only talking and the language are of use.
        val names = if (searching) settings.topBar.filter { it == "talk" || it == "language" } else settings.topBar
        s.setButtons(layouts.buttons(if (voiceOnly) names - "talk" else names, lang, field.isTerminal, if (withoutLetters) languageButton() else if (langs.size > 1) lang.other.short else null))
        // What the top row has is not needed twice.
        val tools = BarConfig(layouts.tools.items.filter { tool -> names.none { BarItem.BUTTONS[it]?.let { b -> b.type == tool.type && b.action == tool.action } == true } })
        if (tools != s.tools.config) s.tools.setConfig(tools)
        if (layouts.terminal != s.terminal.config) s.terminal.setConfig(layouts.terminal)
        showBars()
        s.setTerminal(field.isTerminal)
    }

    /** Takes the settings, and [languages] with the one to show. Called before the keyboard opens and after a change. */
    protected fun useSettings(s: Settings, languages: List<Lang>, now: Lang) {
        val old = settings
        val first = theme == null
        settings = s
        if (!s.clipboardHistory) background.execute { clipHistory.forget() }
        feedback.settings = s
        text.settings = s
        text.emails = if (s.rememberEmails) EmailMemory.get(filesDir) else null
        layouts.switches = languages.size > 1
        layouts.switchAbove = "language" in s.topBar
        layouts.easternDigits = s.easternDigits
        layouts.emojiKey = s.emojiKey
        layouts.ctrlKey = s.ctrlKey
        layouts.arrowKeys = s.arrowKeys
        if (!s.ctrlKey && old.ctrlKey) modifiers.clearAll()
        val otherKeys = languages != langs || now != lang || s.heightScale != old.heightScale || s.numberRow != old.numberRow || s.stripMode != old.stripMode ||
            s.easternDigits != old.easternDigits || s.emojiKey != old.emojiKey ||
            s.ctrlKey != old.ctrlKey || s.arrowKeys != old.arrowKeys || s.topBar != old.topBar
        langs = languages
        refreshTheme()
        applyBar()
        strip?.setMode(s.stripMode)
        keyboard?.keyPreviewEnabled = s.keyPreview
        keyboard?.hintsEnabled = s.keyHints
        keyboard?.holdDelayMs = s.holdDelayMs
        keyboard?.glideTrailEnabled = s.glideTrail
        keyboard?.phraseGlideEnabled = s.phraseGlide
        if (s.oneHanded != old.oneHanded || s.oneHandedLeft != old.oneHandedLeft) applyOneHanded()
        else if (s.oneHandedWidth != old.oneHandedWidth) shareWidth(s.oneHandedWidth)
        if (now != lang) useLanguage(now) else if (otherKeys || first) rebuildGeometry()
        for (loader in loaders.values) if (loader.learnWords != s.learnWords) {
            loader.learnWords = s.learnWords
            loader.rebuild()
        }
    }

    /** The app's colours may have changed. */
    protected fun refreshTheme() {
        val next = look()
        if (theme?.let { it.isDark == next.isDark && it.background == next.background && it.key == next.key } == true) return
        applyTheme(next)
    }

    /** Shows the letters of [next]; its words arrive when they are read. */
    private fun useLanguage(next: Lang) {
        text.finishComposing()
        lang = next
        modifiers.set(Modifier.SHIFT, ModState.OFF)
        bundle = null
        pendingBundle = null
        glideSession.language = null
        glideLanguage = null
        text.suggester = null
        text.predictionModel = null
        text.nextWordModel = null
        text.onLanguageChanged()
        bundles[next]?.let { applyBundle(it) }
        readWords()
        rebuildGeometry()
        updateAutoCaps()
    }

    private fun nextLanguage() {
        val next = langs[(langs.indexOf(lang) + 1) % langs.size]
        if (next == lang) return
        useLanguage(next)
        saveLanguage(next)
    }

    private fun readWords() {
        if (field.allowsComposing && !voiceOnly) loader().ensureLoading()
    }

    /** The words of the alphabet that shows. */
    private fun loader(): LanguageLoader {
        val of = lang
        return loaders.getOrPut(of) {
            LanguageLoader.shared(this, of).also {
                it.learnWords = settings.learnWords
                it.add(words(of))
            }
        }
    }

    private val wordListeners = HashMap<Lang, LanguageLoader.Listener>()
    private fun words(of: Lang) = wordListeners.getOrPut(of) {
        object : LanguageLoader.Listener {
            override fun onDictionary(suggester: Suggester) {
                main.post { if (!stopped && lang == of && bundle == null) text.suggester = suggester }
            }
            override fun onLanguage(bundle: LanguageBundle) {
                main.post {
                    if (stopped) return@post
                    bundles[of] = bundle
                    if (lang == of) offerBundle(bundle)
                }
            }
        }
    }

    // ---- Language and learning -----------------------------------------------------------------------

    /** A new bundle is ready: use it now if that is safe, otherwise as soon as it is. */
    private fun offerBundle(b: LanguageBundle) {
        if (glideId >= 0) pendingBundle = b else applyBundle(b)
    }

    private fun applyBundle(b: LanguageBundle) {
        val first = bundle == null
        pendingBundle = null
        bundle = b
        glideSession.language = b.glide
        glideLanguage = b.glide
        text.suggester = b.suggester
        text.predictionModel = b.dictionary to b.lm
        text.nextWordModel = b.glide.nextWord?.let { dev.shebang.devboard.dict.NextWordModel.copyOf(it) }
        // Dictionary positions changed: remembered glides and the targeted word go.
        if (!first) text.onLanguageChanged()
    }

    private fun applyPendingBundle() {
        val b = pendingBundle ?: return
        if (glideId < 0) applyBundle(b)
    }

    /** Saves what was learned and rebuilds the vocabulary if it changed. Runs when the keyboard hides. */
    private fun persistLearning() {
        background.execute {
            personal.save()
            adaptation.save()
            tapAdaptation.save()
            spaceHabit.save()
            glideOutcomes.save()
        }
        val b = bundle ?: return
        if (personal.vocabularyVersion != b.vocabularyVersion || personal.countsVersion - b.countsVersion >= REBUILD_AFTER_WORDS) {
            loader().rebuild()
        }
    }

    override fun learnWord(word: String, previous: String?, sentenceStart: Boolean) {
        if (!settings.learnWords) return
        val dictionary = bundle?.dictionary ?: return
        // Two words run together and split by autocorrect or a strip pick ("a taco"): learned as the two words.
        val parts = word.split(' ').filter { it.isNotEmpty() }
        background.execute {
            var prev = previous
            var start = sentenceStart
            for (part in parts) {
                personal.learn(part, prev, start) { dictionary.indexOfLower(it) >= 0 }
                prev = part
                start = false
            }
        }
    }

    override fun keepJoined(word: String) {
        if (!settings.learnWords) return
        background.execute { personal.add(word) }
    }

    override fun learnTaps(observations: FloatArray) {
        if (!settings.adaptTaps) return
        background.execute { tapAdaptation.learn(observations) }
    }

    override fun glideOutcome(outcome: Int, letters: Int, reach: Float, durationMs: Long) {
        if (settings.learnWords) glideOutcomes.add(outcome, letters, reach, durationMs)
    }

    override fun glideReplaced(how: Int, letters: Int, rank: Int) {
        if (settings.learnWords) glideOutcomes.addReplacement(how, letters, rank)
    }

    override fun learnGlide(observations: FloatArray) {
        if (!settings.adaptGlide) return
        background.execute { adaptation.learn(observations) }
    }

    override fun correction(stroke: FloatArray?, word: Int, dictionary: Dictionary) {
        // Nothing from a field that asks for no personalised learning; the stroke is learned only where a kept
        // glide's would be (GlideLearning.retire), not in email or address fields either (B63).
        if (field.noPersonalizedLearning) return
        if (settings.learnWords) background.execute { adaptation.recordCorrection() }
        // A retyped word the dictionary lacks has no letters path to re-align the stroke to.
        if (!settings.adaptGlide || !field.allowsLearning || stroke == null || word < 0) return
        val lang = glideLanguage ?: return
        if (lang.dictionary !== dictionary) return
        val g = geometry ?: return
        // The original stroke, re-aligned to the word the user meant, teaches twice as much as a kept glide
        // (when it plausibly was that word).
        glideSession.observeCorrection(lang, glideModelFor(g), adaptation.offsets(), stroke, word) { obs ->
            if (obs != null) background.execute { adaptation.learnCorrection(obs) }
        }
    }

    private fun applyTheme(t: KeyboardTheme) {
        theme = t
        KeyboardTheme.current = t
        KeyIcons.forget()
        keyboard?.theme = t
        emojiPanel?.setTheme(t)
        clipPanel?.setTheme(t)
        oneHandPanel?.setTheme(t)
        popup?.setTheme(t)
        strip?.setTheme(t)
        root?.setBackgroundColor(t.background)
    }

    // ---- Views ---------------------------------------------------------------------------------------

    override fun onCreateInputView(): View {
        val colours = theme ?: look()
        KeyboardTheme.current = colours
        // Keys keep their places in every language.
        val column = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; layoutDirection = View.LAYOUT_DIRECTION_LTR }
        val s = TopStripView(this)
        val k = KeyboardView(this)
        val p = KeyPopup(this)
        k.popup = p
        k.listener = this
        s.tools.listener = this
        s.buttons.listener = this
        s.terminal.listener = this
        s.finds.onSuggestion = { word ->
            feedback.keyPress()
            search("$word ")
        }
        s.suggestions.onSuggestion = { word ->
            // Picking from the strip feels like a key press.
            feedback.keyPress()
            text.pickCandidate(word)
            afterEdit()
        }
        column.addView(s, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        val side = dev.shebang.devboard.view.OneHandedPanelView(this)
        side.listener = this
        row.addView(k)
        row.addView(side)
        column.addView(row, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        keysRow = row
        oneHandPanel = side
        val e = dev.shebang.devboard.view.EmojiPanelView(this)
        e.listener = this
        e.visibility = View.GONE
        column.addView(e, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0))
        emojiPanel = e
        // Read ahead, so the panel is full the first time it opens (B24).
        loadEmoji(e)
        val cp = dev.shebang.devboard.view.ClipboardPanelView(this)
        cp.listener = this
        cp.cards.imageFile = { clipHistory.imageFile(it) }
        cp.visibility = View.GONE
        column.addView(cp, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0))
        clipPanel = cp
        // The history read ahead too, so the panel opens on the copies rather than on its empty message (B25).
        refreshClipPanel()
        // The popup overlay covers strip and keys so a top-row preview can draw above its key.
        val container = ImeRootView(this, column, p)
        // The IME window hosts the system's navigation bar (back and IME-switcher buttons) at its bottom on
        // recent Android; systemBars() reports that height, so pad the keys above it.
        ViewCompat.setOnApplyWindowInsetsListener(container) { v, insets ->
            val bottom = insets.getInsets(WindowInsetsCompat.Type.systemBars()).bottom
            if (v.paddingBottom != bottom) v.setPadding(0, 0, 0, bottom)
            insets
        }
        // Made anew while the keyboard is open (new colours), it is not told of them by itself.
        container.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = ViewCompat.requestApplyInsets(v)
            override fun onViewDetachedFromWindow(v: View) = Unit
        })
        root = container
        strip = s
        keyboard = k
        k.enterKind = field.enterKind
        k.enterSpoken = field.enterSpoken
        popup = p
        applyTheme(colours)
        applyBar()
        s.onChipsDismissed = { clipOffer?.let { clipChip.markHandled(it.stamp) }; clipOffer = null }
        s.onEmailsDismissed = { text.dismissEmails() }
        s.search.onClose = { feedback.keyPress(); endSearch() }
        s.search.onPick = { pickFound(it) }
        s.search.onBack = {
            val clips = inClips
            feedback.keyPress()
            endSearch()
            if (clips) openClipboard() else openEmoji()
        }
        s.search.clips = this
        s.search.cards.imageFile = { clipHistory.imageFile(it) }
        query = null
        onViewsMade(s)
        s.setMode(settings.stripMode)
        k.keyPreviewEnabled = settings.keyPreview
        k.hintsEnabled = settings.keyHints
        k.holdDelayMs = settings.holdDelayMs
        k.glideTrailEnabled = settings.glideTrail
        k.phraseGlideEnabled = settings.phraseGlide
        k.ctrlTools = settings.ctrlKey && !field.isTerminal
        applyOneHanded()
        rebuildGeometry()
        return container
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applyTheme(look())
        applyOneHanded()
        rebuildGeometry()
    }

    override fun onComputeInsets(outInsets: Insets) {
        super.onComputeInsets(outInsets)
        // Only the keyboard area takes touches; the rest of the screen stays with the app.
        root?.let {
            outInsets.contentTopInsets = it.top
            outInsets.visibleTopInsets = it.top
            outInsets.touchableInsets = Insets.TOUCHABLE_INSETS_CONTENT
        }
    }

    private fun currentLayout(): LayoutDef = when {
        withoutLetters -> layouts.voice
        mode == Mode.CODE -> layouts.symbols(lang, page)
        field.isNumeric -> layouts.numeric
        else -> layouts.text(lang)
    }

    private fun rebuildGeometry() {
        text.codeMode = mode == Mode.CODE
        val k = keyboard ?: return
        val layout = currentLayout()
        val dm = resources.displayMetrics
        val landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        val baseRow = KeyboardSizing.rowHeightPx(resources, settings.heightScale)
        val numberRow = settings.numberRow && layout.mode == "text"
        // Every mode is as tall as text mode (with its number row when that is on): switching to code mode or
        // a number pad never moves the strip or the app above. Code mode's five rows share that height.
        val textLayout = if (withoutLetters) layouts.voice else layouts.text(lang)
        val rows = textLayout.rows.sumOf { it.height.toDouble() }.toFloat() + (if (settings.numberRow && textLayout.numberRow != null) 1 else 0)
        val maxHeight = dm.heightPixels * (if (landscape) 0.6f else 0.5f)
        val height = (rows * baseRow).coerceAtMost(maxHeight).toInt()
        // The IME window can be narrower than the display (landscape cutout insets), so follow the view.
        val width = if (k.width > 0) k.width else if (settings.oneHanded) (dm.widthPixels * settings.oneHandedWidth).toInt() else dm.widthPixels
        val g = KeyboardGeometry(
            layout = layout,
            variant = field.variant,
            widthPx = width,
            heightPx = height,
            numberRow = numberRow,
            horizontalGapPx = KeyboardSizing.horizontalGapPx(resources),
            verticalGapPx = KeyboardSizing.verticalGapPx(resources),
            version = ++geometryVersion,
        )
        geometry = g
        glideModel = null
        k.lettersLabel = lang.letters
        k.languageLabel = langs.getOrNull((langs.indexOf(lang) + 1) % langs.size)?.short.orEmpty()
        k.spaceLabel = if (langs.size > 1 && mode == Mode.TEXT && !field.isNumeric && !withoutLetters) lang.title else ""
        k.setGeometry(g)
        k.requestLayout()
        refreshTapModel()
        applyBar()
    }

    /** The tap model for the current keys and this user's learned tap offsets (read once per field). */
    private fun refreshTapModel() {
        val g = geometry ?: return
        val model = TapModel(glideModelFor(g), resources.displayMetrics.density, if (settings.adaptTaps) tapAdaptation.offsets() else null)
        text.tapModel = model
        keyboard?.tapModel = model
    }

    private fun glideModelFor(g: KeyboardGeometry): KeyLayoutModel {
        glideModel?.let { if (it.version == g.version) return it }
        val model = KeyLayoutModel.build(g.version, g.letterKeyWidth, g.rowHeightPx) { c -> g.letterKey(c)?.let { it.centerX to it.centerY } }
        glideModel = model
        return model
    }

    // ---- Input lifecycle -----------------------------------------------------------------------------

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        reads.forget()
        // Copies past their day go even when nothing is copied or the panel is not opened (B62).
        if (::clipHistory.isInitialized) background.execute { clipHistory.expire() }
        if (!restarting) closePanels()
        val wasTerminal = field.isTerminal
        // The app's own windows answer on the thread that asks, so asking them never works: type there without reading.
        ownField = info?.packageName == packageName
        field = FieldInfo.from(info).let { if (ownField) it.copy(noSuggestions = true) else it }
        text.startInput(field)
        keyboard?.enterKind = field.enterKind
        keyboard?.enterSpoken = field.enterSpoken
        val app = info?.packageName.orEmpty()
        currentApp = app
        applyBar()
        // Opening, the keyboard starts on letters (code mode left on after a sentence's last "?" is not wanted
        // next time); a terminal reopens in the mode last used in its app, where symbols are most of the typing.
        // A field restarted in place keeps its mode, unless it became another kind: a browser's page offers no
        // text field (TYPE_NULL, taken for a terminal) until it restarts as the form field tapped.
        if (!restarting || field.isTerminal != wasTerminal) {
            page = LayoutRepository.Page.SYMBOLS
            mode = if (!voiceOnly && field.isTerminal && appProfiles.modeFor(app) == AppProfiles.CODE) Mode.CODE else Mode.TEXT
        }
        // Learned or forgotten words take effect the next time the keyboard opens.
        bundle?.let {
            if (it.vocabularyVersion != personal.vocabularyVersion || it.removedVersion != loader().removedWords.version) loader().rebuild()
        }
        // A field restarted in place with the same keys (an app re-describing its box as the user types) keeps
        // caps lock, the sticky modifiers and a key or glide under way: resetting them turned caps-locked "NASA"
        // into "Nasa" and dropped a fast typist's next key, already down (B51). A new field, or one that now
        // needs other keys, starts afresh.
        val sameKeys = restarting && geometry?.let { it.layout === currentLayout() && it.variant == field.variant } == true
        if (!sameKeys) {
            modifiers.clearAll()
            showModifiers()
            keyboard?.setShift(ShiftState.OFF, notify = false)
            autoShifted = false
            rebuildGeometry()
        }
        readWords()
        applyPendingBundle()
        updateAutoCaps()
        text.refreshLetterPrior()
        text.refreshEmails(edited = false)
        updateClipChip()
    }

    /**
     * Offers a chip for pasting text copied in the last few minutes (not in terminals); [inPair] when a bracket
     * or quote pair was just put down, which offers a clip that typing set aside again.
     */
    private fun updateClipChip(inPair: Boolean = false) {
        val s = strip ?: return
        val offer = if (field.isTerminal) null else clipChip.offer(masked = field.isPassword, inPair = inPair)
        clipOffer = offer
        if (offer == null) {
            s.setClip(null)
            return
        }
        val t = theme ?: return
        val height = s.rowHeight - (8 * resources.displayMetrics.density).toInt()
        s.setClip(clipChip.chipView(offer, t, height) {
            feedback.keyPress()
            text.finishComposing()
            text.insert(offer.text)
            clipChip.markHandled(offer.stamp)
            clipOffer = null
            s.setClip(null)
            afterEdit()
        })
    }

    override fun onFinishInput() {
        // Leaving a field: an email field's addresses are remembered.
        text.rememberEmails()
        super.onFinishInput()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        closePanels()
        // The chips were for that field; the next one gets its own response.
        autofillGeneration++
        strip?.resetAutofill()
        strip?.setClip(null)
        clipOffer = null
        text.finishComposing()
        persistLearning()
        keyboard?.cancelAllTouches()
        modifiers.clearAll()
        showModifiers()
        super.onFinishInputView(finishingInput)
    }

    override fun onUpdateSelection(oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int, candidatesStart: Int, candidatesEnd: Int) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        // The field moved the cursor or changed its text: nothing read before holds.
        reads.forget()
        // Hidden (a hardware keyboard, or the app moved the cursor with the keyboard down): only where the cursor
        // is matters, for when the keyboard comes back. Reading the field and asking for caps mode is not (R45).
        if (!isInputViewShown) {
            text.selectionMovedWhileHidden(newSelStart, newSelEnd)
            return
        }
        text.onSelectionChanged(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        // The keyboard's own edits refreshed the letter odds already (afterEdit); their reports need not again.
        if (!text.lastReportWasOwn) text.refreshLetterPrior()
        // Mid-word the caps mode cannot change; asking the editor (an IPC) is only worth it at a boundary.
        if (!text.isComposing) updateAutoCaps()
    }

    override fun onEvaluateFullscreenMode(): Boolean = false

    // ---- Autofill (Android 11+) ----------------------------------------------------------------------

    /**
     * Asks the autofill service (the user's password manager) for suggestions to show in the strip, drawn in
     * the keyboard's colours at the strip's height. The system decides when there are any.
     */
    // Lint reads the style builders' public setters as their restricted generic base class's.
    @SuppressLint("RestrictedApi")
    @RequiresApi(Build.VERSION_CODES.R)
    override fun onCreateInlineSuggestionsRequest(uiExtras: Bundle): InlineSuggestionsRequest? {
        val t = theme ?: look()
        val d = resources.displayMetrics.density
        val pad = (10 * d).toInt()
        val chip = ViewStyle.Builder()
            .setBackground(Icon.createWithResource(this, dev.shebang.devboard.R.drawable.autofill_chip).setTint(t.keyFunctional))
            .setPadding(pad, 0, pad, 0)
            .build()
        val style = InlineSuggestionUi.newStyleBuilder()
            .setSingleIconChipStyle(chip)
            .setChipStyle(chip)
            .setTitleStyle(TextViewStyle.Builder().setTextColor(t.stripText).setTextSize(15f).build())
            .setSubtitleStyle(TextViewStyle.Builder().setTextColor(t.keyTextSecondary).setTextSize(13f).build())
            .setStartIconStyle(ImageViewStyle.Builder().setPadding(0, 0, (6 * d).toInt(), 0).build())
            .build()
        val styles = UiVersions.newStylesBuilder().addStyle(style).build()
        val h = strip?.rowHeight ?: (44 * d).toInt()
        val chipHeight = h - (8 * d).toInt()
        val spec = InlinePresentationSpec.Builder(Size((48 * d).toInt(), chipHeight), Size(resources.displayMetrics.widthPixels, chipHeight))
            .setStyle(styles)
            .build()
        return InlineSuggestionsRequest.Builder(listOf(spec)).setMaxSuggestionCount(MAX_AUTOFILL).build()
    }

    /** Puts the service's chips in the strip; an empty response clears them. */
    @RequiresApi(Build.VERSION_CODES.R)
    override fun onInlineSuggestionsResponse(response: InlineSuggestionsResponse): Boolean {
        val suggestions = response.inlineSuggestions
        val s = strip ?: return false
        val generation = ++autofillGeneration
        if (suggestions.isEmpty()) {
            s.setAutofill(emptyList())
            return true
        }
        val chipHeight = s.rowHeight - (8 * resources.displayMetrics.density).toInt()
        // Pinned chips (the service's own entry points) go last, as the service expects them to stay put.
        val ordered = suggestions.sortedBy { it.info.isPinned }
        val views = arrayOfNulls<View>(ordered.size)
        var remaining = ordered.size
        ordered.forEachIndexed { i, suggestion ->
            suggestion.inflate(this, Size(LinearLayout.LayoutParams.WRAP_CONTENT, chipHeight), mainExecutor) { v ->
                // The chip is the service's surface; above the keyboard's window, or the strip's background hides it.
                v?.setZOrderedOnTop(true)
                views[i] = v
                if (--remaining == 0 && generation == autofillGeneration) s.setAutofill(views.filterNotNull())
            }
        }
        return true
    }

    private val ic: InputConnection? get() = if (ownField) currentInputConnection?.let(::Unread) else reads.wrap(currentInputConnection)

    private fun updateAutoCaps() {
        val k = keyboard ?: return
        if (!settings.autoCaps || !field.allowsAutoCaps || mode == Mode.CODE) {
            if (autoShifted) {
                autoShifted = false
                k.setShift(ShiftState.OFF, notify = false)
            }
            return
        }
        if (k.shiftState == ShiftState.LOCKED || k.shiftHeld) return
        // Inside a word the user pointed at, the field would answer that no capital is due (unless it wants
        // every letter in capitals); asking would wait on the word's underline, with the strip not yet drawn.
        val allCaps = field.inputType and android.text.InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS != 0
        val caps = if (text.cursorInTarget && !allCaps) 0 else ic?.getCursorCapsMode(field.inputType) ?: 0
        // "Hello." with its space still owed is a sentence's end too, though the field sees no space yet.
        val capsField = field.inputType and (android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or android.text.InputType.TYPE_TEXT_FLAG_CAP_WORDS) != 0
        if (caps != 0 || (capsField && text.sentenceStartOwed)) {
            if (k.shiftState == ShiftState.OFF) {
                autoShifted = true
                k.setShift(ShiftState.ON, notify = false)
            }
        } else if (autoShifted) {
            autoShifted = false
            k.setShift(ShiftState.OFF, notify = false)
        }
    }

    /**
     * Housekeeping after an edit. The caps-mode query is an IPC to the editor, so it runs only at word
     * boundaries: never after a letter that is still being composed.
     */
    private fun afterEdit(wordBoundary: Boolean = true) {
        if (wordBoundary || !text.isComposing) updateAutoCaps()
        text.refreshLetterPrior()
        text.refreshEmails()
    }

    // ---- KeyboardView.Listener -----------------------------------------------------------------------

    override fun onKeyDown(key: Key) {
        feedback.keyPress(key.action)
    }

    override fun onKeyTap(key: Key, shift: ShiftState) {
        // With Ctrl, the keys still act on the text.
        if (query != null && (key.action == KeyAction.BACKSPACE || !modifiers.isActive(Modifier.CTRL))) return searchKey(key, shift)
        // A space made from a letter tap is taken back if this key is backspace, else kept.
        settleSpaceCheck(undone = key.action == KeyAction.BACKSPACE)
        if (key.action == KeyAction.SPACE && keyboard?.lastSpaceFromLetter == true) spaceCheckPending = true
        when (key.action) {
            KeyAction.SHIFT, KeyAction.CTRL -> return
            KeyAction.BACKSPACE -> {
                if (deleteWithCtrl()) return
                if (sendWithStickyModifiers(KeyEvent.KEYCODE_DEL)) return
                text.backspace()
            }
            KeyAction.ENTER -> {
                if (sendWithStickyModifiers(KeyEvent.KEYCODE_ENTER, withShift = true)) return
                text.enter()
            }
            KeyAction.SPACE -> {
                if (sendWithStickyModifiers(KeyEvent.KEYCODE_SPACE)) return
                if (mode == Mode.CODE || !field.allowsComposing) {
                    text.finishComposing()
                    text.insert(" ")
                    // A symbol and a space, and back to the letters.
                    if (typedSymbol && !field.isTerminal && page != LayoutRepository.Page.PAD) switchMode(Mode.TEXT)
                } else text.space()
            }
            KeyAction.MODE_CODE -> switchMode(Mode.CODE)
            KeyAction.MODE_MORE -> switchMode(Mode.CODE, LayoutRepository.Page.MORE)
            KeyAction.MODE_PAD -> switchMode(Mode.CODE, LayoutRepository.Page.PAD)
            KeyAction.MODE_TEXT -> switchMode(Mode.TEXT)
            KeyAction.LANGUAGE -> nextLanguage()
            KeyAction.EMOJI -> openEmoji()
            KeyAction.PREVIOUS -> return previousKeyboard()
            KeyAction.NONE -> {
                if (key.keyCode != 0) {
                    moveCursor(key.keyCode)
                    modifiers.consume()
                    showModifiers()
                } else {
                    val t = (if (shift != ShiftState.OFF && mode == Mode.TEXT) key.shiftedText else key.def.text) ?: return
                    // A letter keeps where its tap came down, for weighing slips.
                    val kb = keyboard
                    if (key.def.isLetter && t.length == 1 && kb != null) typeFromKeyboard(t, kb.lastTapX, kb.lastTapY) else typeFromKeyboard(t)
                    typedSymbol = mode == Mode.CODE
                    if (shift == ShiftState.ON && !autoShifted) keyboard?.releaseOneShotShift()
                    if (autoShifted) {
                        autoShifted = false
                        keyboard?.setShift(ShiftState.OFF, notify = false)
                    }
                    afterEdit(wordBoundary = !key.def.isLetter)
                    return
                }
            }
        }
        afterEdit()
    }

    private fun showBars() {
        strip?.buttons?.updateModifiers(modifiers)
        strip?.terminal?.updateModifiers(modifiers)
    }

    /** The one-shot modifiers may be used up: the keys and the bar show what is left. */
    private fun showModifiers() {
        showBars()
        keyboard?.let { k ->
            if (!k.ctrlHeld) k.showCtrl(when (modifiers.state(Modifier.CTRL)) {
                ModState.OFF -> ShiftState.OFF
                ModState.ONESHOT -> ShiftState.ON
                ModState.LOCKED -> ShiftState.LOCKED
            })
        }
    }

    override fun onCtrlChanged(state: ShiftState) {
        modifiers.set(Modifier.CTRL, when {
            state == ShiftState.OFF -> ModState.OFF
            // Held, it is good for as many keys as follow.
            state == ShiftState.LOCKED || keyboard?.ctrlHeld == true -> ModState.LOCKED
            else -> ModState.ONESHOT
        })
        showBars()
    }

    /** Ctrl and Delete: a whole word. Done here, as not every app knows the key. */
    private fun deleteWithCtrl(): Boolean {
        if (field.isTerminal || !modifiers.isActive(Modifier.CTRL)) return false
        modifiers.consume()
        showModifiers()
        text.backspaceWord()
        afterEdit()
        return true
    }

    /** Ctrl with a letter whose meaning everyone knows does it the way the tools do; apps differ in the keys they take. */
    private fun shortcut(t: String): Boolean {
        if (field.isTerminal || !modifiers.isActive(Modifier.CTRL) || modifiers.isActive(Modifier.ALT) || modifiers.isActive(Modifier.META)) return false
        val tool = CtrlTool.of(t) ?: return false
        val action = if (tool == CtrlTool.UNDO && selects) BarItem.ACTION_REDO else tool.action
        modifiers.consume()
        showModifiers()
        editAction(action)
        return true
    }

    /** An arrow, Home or End: with Shift it selects, with Ctrl it goes by words. */
    private fun moveCursor(code: Int, times: Int = 1, meta: Int = modifiers.metaState() or if (selects) Modifier.SHIFT.metaMask else 0): Boolean {
        text.finishComposing()
        val c = ic ?: return false
        // At the end of its text, an app would move on to its next field or button.
        if (!field.isTerminal && c.getSelectedText(0).isNullOrEmpty()) {
            val before = c.getTextBeforeCursor(1, 0)
            val after = c.getTextAfterCursor(1, 0)
            // In Arabic, right is back.
            val leftwards = "${before ?: ""}${after ?: ""}".any(dev.shebang.devboard.text.Letters::isArabic)
            val ahead = when (code) {
                KeyEvent.KEYCODE_DPAD_RIGHT -> if (leftwards) before else after
                KeyEvent.KEYCODE_DPAD_LEFT -> if (leftwards) after else before
                KeyEvent.KEYCODE_DPAD_DOWN -> after
                KeyEvent.KEYCODE_DPAD_UP -> before
                else -> null
            }
            if (ahead?.isEmpty() == true) return false
        }
        repeat(times) { KeySender.send(ic, KeyEventPlan(code, meta)) }
        return true
    }

    override fun onSlideStart(x: Float, y: Float): Boolean {
        if (query != null) return false
        text.finishComposing()
        return startSlide(x, y)
    }

    override fun onSlideMove(x: Float, y: Float) = moveSlide(x, y)

    override fun onSlideEnd(x: Float, y: Float, cancelled: Boolean) {
        endSlide(x, y, cancelled)
        modifiers.consume()
        showModifiers()
        if (selects) keyboard?.releaseOneShotShift()
    }

    /** The modifiers for a real key, used up by it. */
    private fun consumeModifiers(): Int {
        val meta = modifiers.consume() or if (shiftedByUser) Modifier.SHIFT.metaMask else 0
        keyboard?.useHeld()
        keyboard?.releaseOneShotShift()
        return meta
    }

    /** Ctrl, Alt or Meta turn a key into a real one, and so does Shift where [withShift] is a key of its own. Returns true when handled. */
    private fun sendWithStickyModifiers(keyCode: Int, withShift: Boolean = false): Boolean {
        val shiftOnly = withShift && (shiftedByUser || modifiers.isActive(Modifier.SHIFT))
        if (!shiftOnly && (!modifiers.anyActive || modifiers.isShiftOnly)) return false
        text.finishComposing()
        KeySender.send(ic, KeyEventPlan(keyCode, consumeModifiers()))
        showModifiers()
        return true
    }

    private fun typeFromKeyboard(t: String, tapX: Float = Float.NaN, tapY: Float = Float.NaN) {
        if (shortcut(t)) return
        if (modifiers.anyActive) {
            when (val d = KeyEventMapper.dispatchChar(t, modifiers.consume())) {
                is CharDispatch.Text -> text.typeText(d.text)
                is CharDispatch.Event -> {
                    text.finishComposing()
                    KeySender.send(ic, d.plan)
                }
            }
            showModifiers()
        } else {
            text.typeText(t, tapX, tapY)
        }
    }

    override fun onKeyRepeat(key: Key) {
        if (query != null) return searchKey(key, ShiftState.OFF)
        settleSpaceCheck(undone = key.action == KeyAction.BACKSPACE)
        when (key.action) {
            KeyAction.BACKSPACE -> if (!field.isTerminal && modifiers.isActive(Modifier.CTRL)) text.backspaceWord() else text.backspace()
            else -> if (key.keyCode != 0) moveCursor(key.keyCode)
        }
        feedback.keyRepeat(key.action)
        afterEdit()
    }

    /** Ctrl that was tapped was for this one key, however long it was held. */
    override fun onKeyRepeated() {
        modifiers.consume()
        showModifiers()
    }

    override fun onAlternate(key: Key, text: String) {
        query?.let { return search(it + text) }
        typeFromKeyboard(text)
        keyboard?.releaseOneShotShift()
        afterEdit()
    }

    private fun settleSpaceCheck(undone: Boolean) {
        if (!spaceCheckPending) return
        spaceCheckPending = false
        if (!settings.learnWords) return
        if (!spaceHabit.record(undone)) keyboard?.spaceFromLetters = false
    }

    override fun onGlideStart(points: FloatArray, times: LongArray, count: Int) {
        settleSpaceCheck(undone = false)
        val g = geometry ?: return
        val lang = glideLanguage ?: return
        if (!isGlideAllowed() || count == 0) return
        val context = text.glideContext(lang.dictionary, lang.lm)
        glideCapitalize = keyboard?.shiftState != ShiftState.OFF
        glideTrailingSpace = false
        val offsets = if (settings.adaptGlide) adaptation.offsets() else null
        glideId = glideSession.start(glideModelFor(g), context, times[0], settings.phraseGlide, offsets)
        glideDownAt = times[0]
        for (i in 0 until count) glideSession.point(points[2 * i], points[2 * i + 1], times[i])
        if (settings.adaptGlide) background.execute { adaptation.recordGlide() }
        retireClipOffer()
        strip?.setComposing(true)
        strip?.suggestions?.showPreview("")
    }

    override fun onGlidePoint(x: Float, y: Float, t: Long) {
        if (glideId >= 0) glideSession.point(x, y, t)
    }

    override fun onGlideBoundary() {
        if (glideId >= 0) glideSession.boundary()
    }

    override fun onGlideEnd(x: Float, y: Float, t: Long, trailingSpace: Boolean) {
        if (glideId < 0) return
        glideTrailingSpace = trailingSpace
        glideUpAt = t
        // Lifting inside the space bar after a dip: that point belongs to no word.
        if (trailingSpace) glideSession.end(Float.NaN, Float.NaN, t) else glideSession.end(x, y, t)
    }

    override fun onGlideCancel() {
        if (glideId < 0) return
        glideSession.cancel()
        glideId = -1
        showCandidates(emptyList())
        setComposing(text.isComposing)
        applyPendingBundle()
    }

    override fun onGlidePreview(id: Int, result: GlideResult) {
        if (id != glideId || keyboard?.isGliding != true) return
        val lang = glideLanguage ?: return
        strip?.suggestions?.showPreview(text.previewText(result, lang.dictionary, glideCapitalize))
    }

    override fun onGlideResult(id: Int, result: GlideResult?, decodeMs: Float, language: GlideLanguage) {
        if (id != glideId) return
        glideId = -1
        Log.d(TAG, "glide decoded in %.1f ms after lift".format(decodeMs))
        if (result == null) {
            showCandidates(emptyList())
            setComposing(text.isComposing)
            applyPendingBundle()
            return
        }
        // The words index the dictionary they were decoded with.
        val duration = if (glideDownAt > 0L && glideUpAt >= glideDownAt) glideUpAt - glideDownAt else -1L
        text.commitGlide(result, language.dictionary, glideCapitalize, glideTrailingSpace, duration)
        if (language !== glideLanguage) text.onLanguageChanged()
        keyboard?.releaseOneShotShift()
        if (autoShifted) autoShifted = false
        afterEdit()
        applyPendingBundle()
    }

    override fun onSpaceLongPress() {
        query?.let { return search("$it ") }
        // With the cursor in a word, holding space moves past it; elsewhere a hold is just a space.
        if (!text.spaceHeld()) text.space()
        afterEdit()
    }

    /** Back to the one that the user came from. */
    private fun previousKeyboard() {
        if (!switchToPreviousInputMethod()) onModeLongPress()
    }

    override fun onModeLongPress() {
        (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showInputMethodPicker()
    }

    override fun onModeHold() = switchMode(Mode.CODE)

    override fun onModeRelease() = switchMode(Mode.TEXT)

    override fun onCursorMove(steps: Int, select: Boolean) {
        if (query != null) return
        // With shift on, shift+arrow grows the selection, as on a hardware keyboard: only shift the user turned on,
        // not the automatic capital at a sentence start (B16).
        val meta = modifiers.metaState() or if (select && !autoShifted) Modifier.SHIFT.metaMask else 0
        if (moveCursor(if (steps > 0) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT, kotlin.math.abs(steps), meta)) feedback.tick()
    }

    override fun onDeleteWordsPreview(words: Int) {
        if (query != null) return
        feedback.keyPress()
        text.previewDeleteWords(words)
    }

    override fun onDeleteWords(words: Int) {
        if (query != null) return
        text.deleteWords(words)
        afterEdit()
    }

    override fun onShiftChanged(state: ShiftState) {
        autoShifted = false
    }

    override fun isGlideAllowed(): Boolean = query == null && !modifiers.isActive(Modifier.CTRL) && settings.glide && mode == Mode.TEXT && field.allowsGlide && glideLanguage != null

    override fun onKeyboardWidthChanged(widthPx: Int) {
        rebuildGeometry()
    }

    private fun switchMode(m: Mode, p: LayoutRepository.Page = LayoutRepository.Page.SYMBOLS) {
        if (mode == m && (m == Mode.TEXT || page == p)) return
        text.finishComposing()
        // What is held or on for one key is on for a key of the other page too: Ctrl and Esc, or Shift and Tab.
        val ctrl = keyboard?.ctrlHeld == true
        modifiers.set(Modifier.SHIFT, if (m == Mode.CODE && (shiftedByUser || modifiers.isActive(Modifier.SHIFT))) ModState.ONESHOT else ModState.OFF)
        mode = m
        page = p
        typedSymbol = false
        if (field.isTerminal) appProfiles.setMode(currentApp, if (m == Mode.CODE) AppProfiles.CODE else AppProfiles.TEXT)
        keyboard?.setShift(ShiftState.OFF, notify = false)
        autoShifted = false
        rebuildGeometry()
        if (ctrl) modifiers.set(Modifier.CTRL, ModState.ONESHOT)
        showModifiers()
        updateAutoCaps()
    }

    // ---- TerminalBarView.Listener --------------------------------------------------------------------

    override fun onBarPress() {
        feedback.keyPress()
    }

    override fun onBarKey(item: BarItem) {
        val code = KeyCodeNames.lookup(item.code ?: return) ?: return
        text.finishComposing()
        KeySender.send(ic, KeyEventMapper.planForKey(code, KeyEventMapper.metaFor(item.mods), selecting(code) or consumeModifiers()))
        showModifiers()
        afterEdit()
    }

    override fun onBarKeyRepeat(item: BarItem) {
        val code = KeyCodeNames.lookup(item.code ?: return) ?: return
        text.finishComposing()
        KeySender.send(ic, KeyEventMapper.planForKey(code, KeyEventMapper.metaFor(item.mods), selecting(code) or modifiers.metaState()))
    }

    /** Shift that is locked is caps lock for a letter, but an arrow selects with it. */
    private fun selecting(code: Int) =
        if (selects && code in CURSOR_KEYS) Modifier.SHIFT.metaMask else 0

    override fun onBarModifier(item: BarItem, modifier: Modifier) {
        modifiers.tap(modifier, SystemClock.uptimeMillis())
        showModifiers()
    }

    override fun onBarSnippet(item: BarItem) {
        text.finishComposing()
        text.insert(item.text ?: return)
        afterEdit()
    }

    override fun onBarPanel(item: BarItem) {
        when (item.type) {
            BarItem.TYPE_EMOJI -> toggleEmoji()
            BarItem.TYPE_CLIPBOARD -> toggleClipboard()
        }
    }

    override fun onBarAction(item: BarItem) {
        when (item.action) {
            BarItem.ACTION_SETTINGS -> openSettings()
            BarItem.ACTION_HAND_LEFT -> moveKeys(left = true)
            BarItem.ACTION_HAND_RIGHT -> moveKeys(left = false)
            BarItem.ACTION_REPEAT -> onRepeat()
            BarItem.ACTION_LANGUAGE -> if (searching) nextLanguage() else changeLanguage()
            else -> editAction(item.action ?: return)
        }
    }

    override fun onBarHold(item: BarItem, view: View) = openMenu(view)

    /**
     * Select all, cut, copy and paste are done by the app through its own menu's actions, and where paste is not
     * taken, the clipboard's text is typed. Undo and redo are the keys for them, which apps know better than the
     * actions; a terminal would take them for something else, so it gets nothing.
     */
    private fun editAction(action: String) {
        val c = ic ?: return
        text.finishComposing()
        when (action) {
            BarItem.ACTION_UNDO, BarItem.ACTION_REDO -> if (!field.isTerminal) {
                val shift = if (action == BarItem.ACTION_REDO) KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON else 0
                KeySender.send(c, KeyEventPlan(KeyEvent.KEYCODE_Z, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON or shift))
            }
            BarItem.ACTION_SELECT_ALL -> c.performContextMenuAction(android.R.id.selectAll)
            BarItem.ACTION_CUT -> c.performContextMenuAction(android.R.id.cut)
            BarItem.ACTION_COPY -> c.performContextMenuAction(android.R.id.copy)
            BarItem.ACTION_PASTE -> if (!c.performContextMenuAction(android.R.id.paste)) {
                val clip = (getSystemService(CLIPBOARD_SERVICE) as? android.content.ClipboardManager)?.primaryClip
                val pasted = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)
                if (!pasted.isNullOrEmpty()) text.insert(pasted)
            }
        }
        afterEdit()
    }

    // ---- One-handed mode -----------------------------------------------------------------------------

    /**
     * Lays the keys out for [Settings.oneHanded]: [Settings.oneHandedWidth] of the width, docked on the chosen side,
     * the side panel in the rest; or the full width. The keys' new width comes back through
     * [onKeyboardWidthChanged], which rebuilds the geometry for it.
     */
    private fun applyOneHanded() {
        val row = keysRow ?: return
        val k = keyboard ?: return
        val side = oneHandPanel ?: return
        val on = settings.oneHanded
        val left = settings.oneHandedLeft
        strip?.buttons?.setHand(if (on) left else null)
        row.removeAllViews()
        if (!on) {
            row.addView(k, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
            shareWidth(1f)
            return
        }
        side.setKeysOnLeft(left)
        // Beside a single row its buttons would be too small, and the top row has the same.
        side.visibility = if (voiceOnly) View.INVISIBLE else View.VISIBLE
        val keysParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        val sideParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
        if (left) {
            row.addView(k, keysParams)
            row.addView(side, sideParams)
        } else {
            row.addView(side, sideParams)
            row.addView(k, keysParams)
        }
        shareWidth(settings.oneHandedWidth)
    }

    /** How much of the width the keys have now, also while they are dragged. */
    private var keysShare = 1f

    /** Gives the keys [share] of the width, and what is above them and the panels the same. */
    private fun shareWidth(share: Float) {
        val on = settings.oneHanded
        val left = settings.oneHandedLeft
        keysShare = if (on) share else 1f
        val dm = resources.displayMetrics
        val free = (dm.widthPixels * (1f - keysShare)).toInt()
        for (v in listOfNotNull(strip, emojiPanel, clipPanel)) v.setPadding(if (left) 0 else free, 0, if (left) free else 0, 0)
        val columns = (dm.widthPixels * keysShare / dm.density / EMOJI_DP).roundToInt().coerceAtLeast(5)
        emojiPanel?.columns = columns
        strip?.search?.columns = columns
        if (!on) return
        fun give(v: View?, weight: Float) {
            val lp = v?.layoutParams as? LinearLayout.LayoutParams ?: return
            lp.weight = weight
            v.layoutParams = lp
        }
        give(keyboard, keysShare)
        give(oneHandPanel, 1f - keysShare)
    }

    override fun onResize(dx: Float) =
        shareWidth((settings.oneHandedWidth + dx / resources.displayMetrics.widthPixels).coerceIn(NARROWEST, WIDEST))

    override fun onResized() = saveOneHandedWidth(keysShare)

    override fun onNextSize() {
        feedback.keyPress()
        saveOneHandedWidth(SIZES.firstOrNull { it > keysShare + 0.005f } ?: SIZES.first())
    }

    override fun onSwitchSide() {
        feedback.keyPress()
        saveOneHanded(true, !settings.oneHandedLeft)
    }

    override fun onFullWidth() {
        feedback.keyPress()
        saveOneHanded(false, settings.oneHandedLeft)
    }

    /** The emoji in place of the whole keyboard; the list is read once, off the main thread. */
    private fun openEmoji() {
        val e = emojiPanel ?: return
        text.finishComposing()
        loadEmoji(e)
        e.open(lang.letters)
        openPage(e)
    }

    /** [page] in place of the keys and of what is above them. */
    private fun openPage(page: View) {
        val dm = resources.displayMetrics
        val landscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        var height = minOf(EmojiPanelView.HEIGHT_DP * dm.density, dm.heightPixels * (if (landscape) 0.6f else 0.5f)).toInt()
        // Whoever is talking needs the key to finish.
        strip?.setPaged(true)
        if (talking) height -= strip?.talkHeight ?: 0 else strip?.visibility = View.GONE
        page.layoutParams = page.layoutParams.apply { this.height = height }
        keysRow?.visibility = View.GONE
        page.visibility = View.VISIBLE
    }

    /** The emoji list into [e]: read once, off the main thread. */
    private fun loadEmoji(e: dev.shebang.devboard.view.EmojiPanelView) {
        emojiGroups?.let {
            e.setEmoji(it)
            return
        }
        if (emojiLoading) return
        emojiLoading = true
        background.execute {
            val loaded = e.loadEmoji()
            main.post {
                emojiGroups = loaded
                emojiLoading = false
                emojiPanel?.setEmoji(loaded)
            }
        }
    }

    private var emojiLoading = false

    /** The clipboard history in place of the keys; what is on the clipboard now is recorded first. */
    private fun openClipboard() {
        val cp = clipPanel ?: return
        text.finishComposing()
        val keeps = keepsClips()
        val image = if (keeps) clipChip.imageToKeep() else null
        if (image != null) background.execute { keepImage(image.first, image.second) }
        refreshClipPanel(if (keeps) clipChip.textToKeep() else null)
        cp.cards.scrollTo(0, 0)
        openPage(cp)
    }

    /**
     * Whether a copy made now goes in the clipboard history: not when the history is off, nor when the field the
     * keyboard last served asked for no personalised learning (a private browser tab, B62) or is a password's,
     * where the copy most likely came from. The app that copied is not known to the keyboard.
     */
    private fun keepsClips(): Boolean = settings.clipboardHistory && !field.noPersonalizedLearning && !field.isPassword

    /** Copies a picture from the clipboard into the history (bigger than the cap: not kept). */
    private fun keepImage(uri: android.net.Uri, mime: String) {
        runCatching {
            contentResolver.openInputStream(uri)?.use { input ->
                val buf = java.io.ByteArrayOutputStream()
                val chunk = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(chunk)
                    if (n < 0) break
                    buf.write(chunk, 0, n)
                    if (buf.size() > ClipboardHistory.MAX_IMAGE_BYTES) return
                }
                clipHistory.addImage(buf.toByteArray(), mime)
            }
        }.onFailure { Log.w(TAG, "could not keep a copied picture", it) }
    }

    /** Re-reads the history (recording [current], the clip now, first) and shows it. */
    private fun refreshClipPanel(current: String? = null) {
        val cp = clipPanel ?: return
        background.execute {
            current?.let { clipHistory.add(it) }
            val items = clipHistory.list()
            main.post {
                clips = items
                cp.cards.show(items)
                if (inClips) query?.let(::search)
            }
        }
    }

    private var clips: List<ClipboardHistory.Item> = emptyList()

    // ---- Finding an emoji or something copied: the keys type into the strip ----

    /** What is looked for, or null when nothing is. */
    private var query: String? = null
    /** It is looked for in what was copied, not in the emoji. */
    private var inClips = false
    private var emojiSearch: dev.shebang.devboard.dict.EmojiSearch? = null

    private fun startSearch(among: Boolean) {
        feedback.keyPress()
        closePanels()
        inClips = among
        if (mode == Mode.CODE) switchMode(Mode.TEXT)
        keyboard?.setShift(ShiftState.OFF, notify = false)
        autoShifted = false
        strip?.setSearching(true, among)
        search("")
        if (voiceOnly) rebuildGeometry() else applyBar()
    }

    override fun onClipSearch() = startSearch(among = true)

    override fun onEmojiSearch() {
        startSearch(among = false)
        if (emojiSearch != null) return
        val drawn = emojiGroups.orEmpty().flatMapTo(HashSet()) { it.second }
        background.execute {
            val read = assets.open(dev.shebang.devboard.dict.EmojiSearch.ASSET).bufferedReader()
                .useLines { dev.shebang.devboard.dict.EmojiSearch.parse(it, drawn::contains) }
            main.post {
                emojiSearch = read
                query?.let(::search)
            }
        }
    }

    private fun search(words: String) {
        query = words
        if (inClips) {
            strip?.search?.show(words, clips.filter { it.fits(words) })
            return
        }
        val found = emojiSearch
        val shown = if (words.isBlank()) (emojiPanel?.mostUsed().orEmpty() + found?.find("", 60).orEmpty()).distinct() else found?.find(words, 60).orEmpty()
        strip?.search?.show(words, shown, found != null)
        strip?.finds?.show(found?.suggest(words, lang == Lang.ARABIC, 3).orEmpty())
    }

    private fun endSearch() {
        if (query == null) return
        query = null
        inClips = false
        strip?.setSearching(false)
        if (voiceOnly) {
            mode = Mode.TEXT
            keyboard?.setShift(ShiftState.OFF, notify = false)
            rebuildGeometry()
        } else applyBar()
        text.refreshLetterPrior()
        updateAutoCaps()
    }

    private fun searchKey(key: Key, shift: ShiftState) {
        val now = query ?: return
        when (key.action) {
            KeyAction.BACKSPACE -> when {
                now.isEmpty() -> endSearch()
                modifiers.isActive(Modifier.CTRL) -> {
                    modifiers.consume()
                    showModifiers()
                    search(now.trimEnd().substringBeforeLast(' ', "").let { if (it.isEmpty()) it else "$it " })
                }
                else -> search(now.dropLast(1))
            }
            KeyAction.ENTER -> if (now.isBlank()) endSearch() else if (inClips) clips.firstOrNull { it.fits(now) }?.let(::onClipPaste) else emojiSearch?.find(now, 1)?.firstOrNull()?.let { pickFound(it) }
            KeyAction.SPACE -> search("$now ")
            KeyAction.MODE_CODE -> switchMode(Mode.CODE)
            KeyAction.MODE_MORE -> switchMode(Mode.CODE, LayoutRepository.Page.MORE)
            KeyAction.MODE_PAD -> switchMode(Mode.CODE, LayoutRepository.Page.PAD)
            KeyAction.MODE_TEXT -> switchMode(Mode.TEXT)
            KeyAction.LANGUAGE -> nextLanguage()
            KeyAction.EMOJI -> { endSearch(); openEmoji() }
            KeyAction.SHIFT, KeyAction.CTRL, KeyAction.PREVIOUS -> Unit
            KeyAction.NONE -> key.def.text?.let { search(now + it) }
        }
        if (shift == ShiftState.ON) keyboard?.releaseOneShotShift()
    }

    /** The search stays open, as a second one is often wanted; the close key and Enter without words end it. */
    private fun pickFound(emoji: String) {
        emojiPanel?.pick(emoji)
    }

    /** Back to the keys. */
    private fun closePanels() {
        endSearch()
        emojiPanel?.visibility = View.GONE
        clipPanel?.visibility = View.GONE
        strip?.setPaged(false)
        strip?.visibility = View.VISIBLE
        keysRow?.visibility = View.VISIBLE
    }

    override fun onClipPaste(item: ClipboardHistory.Item) {
        feedback.keyPress()
        // One is nearly always enough, and what comes next is typed or sent.
        closePanels()
        text.finishComposing()
        if (!item.isImage) {
            text.insert(item.text)
            afterEdit()
            return
        }
        // A picture goes in through the editor's content insertion, where the field takes that kind of image.
        val file = clipHistory.imageFile(item) ?: return
        val mime = item.mime ?: "image/png"
        val info = currentInputEditorInfo
        val accepted = info != null && androidx.core.view.inputmethod.EditorInfoCompat.getContentMimeTypes(info)
            .any { android.content.ClipDescription.compareMimeTypes(mime, it) }
        val conn = ic
        if (!accepted || conn == null) {
            android.widget.Toast.makeText(this, R.string.no_pictures_here, android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        val uri = androidx.core.content.FileProvider.getUriForFile(this, CLIP_AUTHORITY, file)
        val content = androidx.core.view.inputmethod.InputContentInfoCompat(uri, android.content.ClipDescription("Picture", arrayOf(mime)), null)
        androidx.core.view.inputmethod.InputConnectionCompat.commitContent(
            conn, info, content, androidx.core.view.inputmethod.InputConnectionCompat.INPUT_CONTENT_GRANT_READ_URI_PERMISSION, null,
        )
        afterEdit()
    }

    override fun onClipPinned(key: String, pinned: Boolean) {
        feedback.keyPress()
        background.execute { clipHistory.setPinned(key, pinned) }
        refreshClipPanel()
    }

    override fun onClipRemove(key: String) {
        feedback.keyPress()
        background.execute { clipHistory.remove(key) }
        refreshClipPanel()
    }

    override fun onClipClear() {
        feedback.keyPress()
        background.execute { clipHistory.clear() }
        refreshClipPanel()
    }

    override fun onEmoji(emoji: String) {
        feedback.keyPress()
        text.typeText(emoji)
        afterEdit()
    }

    override fun onPanelBackspace(first: Boolean) {
        // One buzz per hold, as on the keyboard: the repeats only click.
        if (first) feedback.keyPress(KeyAction.BACKSPACE) else feedback.keyRepeat(KeyAction.BACKSPACE)
        text.backspace()
        afterEdit()
    }

    override fun onPanelClose() {
        feedback.keyPress()
        closePanels()
    }

    // ---- TextInputController.Ui ----------------------------------------------------------------------

    override fun showCandidates(words: List<String>) {
        // They are words to look for while an emoji is looked for.
        if (query == null) strip?.suggestions?.show(words)
    }

    override fun setLetterPrior(prior: FloatArray?) {
        keyboard?.letterPrior = prior
    }

    override fun setSpaceFromLetters(on: Boolean) {
        keyboard?.spaceFromLetters = on && spaceHabit.enabled()
    }

    override fun showCorrection(typed: String, fix: String, other: String?) {
        if (query == null) strip?.suggestions?.showCorrection(typed, fix, other)
    }

    override fun setComposing(composing: Boolean) {
        strip?.setComposing(composing)
    }

    override fun setPredicting() {
        strip?.setComposing(true, predicting = true)
    }

    override fun wordStarted() = retireClipOffer()

    // A pair's insides are where a paste goes: the chip comes back for a clip typing put away.
    override fun pairOpened() {
        if (clipOffer == null) updateClipChip(inPair = true)
    }

    override fun showEmails(addresses: List<String>) {
        val s = strip ?: return
        val t = theme
        if (addresses.isEmpty() || t == null) {
            s.setEmails(emptyList())
            return
        }
        val height = s.rowHeight - (8 * resources.displayMetrics.density).toInt()
        s.setEmails(addresses.map { emailCard(it, t, height) })
    }

    /**
     * A card for a remembered address, styled like the paste chip: the whole address at the strip's text size
     * (the row scrolls rather than shrinking it); tapping it puts it in place of what was typed of it.
     */
    private fun emailCard(address: String, t: KeyboardTheme, height: Int): android.widget.TextView {
        val density = resources.displayMetrics.density
        return android.widget.TextView(this).apply {
            text = address
            setTextColor(t.stripText)
            setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 15f)
            gravity = android.view.Gravity.CENTER
            maxLines = 1
            val pad = (12 * density).toInt()
            setPadding(pad, 0, pad, 0)
            minHeight = height
            layoutParams = android.view.ViewGroup.LayoutParams(android.view.ViewGroup.LayoutParams.WRAP_CONTENT, height)
            background = t.button()
            contentDescription = getString(R.string.email_fill, address)
            setOnClickListener {
                feedback.keyPress()
                this@DevBoardService.text.pickEmail(address)
                afterEdit()
            }
        }
    }

    /**
     * Typing or gliding a word: the paste chip has had its chance and goes, coming back for this clip only
     * inside a bracket or quote pair put down ([pairOpened]).
     */
    private fun retireClipOffer() {
        val offer = clipOffer ?: return
        clipChip.setAside(offer.stamp)
        clipOffer = null
        strip?.setClip(null)
    }

    // ---- For device tests (app/src/androidTest): read-only views and the key-tap entry the keyboard view uses ----

    internal val fieldForTest: FieldInfo get() = this.field
    internal val inputShownForTest: Boolean get() = isInputViewShown
    /** The dictionary and word model are loaded, so suggestions and autocorrect can run. */
    internal val languageReadyForTest: Boolean get() = bundle != null
    internal val keysForTest: List<Key> get() = geometry?.keys.orEmpty()
    /** The word a glide would replace now, if any. */
    internal val targetForTest: String? get() = text.targetText
    internal val enterKindForTest: EnterKind? get() = keyboard?.enterKind
    internal val keyboardForTest: KeyboardView? get() = keyboard

    /** Taps [key] as the keyboard view reports a tap: key down, then the tap with the shift state shown. */
    internal fun tapForTest(key: Key) {
        onKeyDown(key)
        onKeyTap(key, keyboard?.shiftState ?: ShiftState.OFF)
    }

    companion object {
        private val CURSOR_KEYS = (KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT) + listOf(
            KeyEvent.KEYCODE_MOVE_HOME, KeyEvent.KEYCODE_MOVE_END, KeyEvent.KEYCODE_PAGE_UP, KeyEvent.KEYCODE_PAGE_DOWN,
        )

        /** The keyboard while it runs, for device tests in the same process; null otherwise. */
        @Volatile
        internal var running: DevBoardService? = null

        /** Deletes everything learned from the user's typing. A keyboard that is open knows it the next time it opens. */
        fun forgetLearned(context: Context) {
            val dir = context.filesDir
            PersonalWords.get(dir).run { clear(); save() }
            for (it in listOf(GlideAdaptation.get(dir), GlideAdaptation.getTaps(dir))) it.run { reset(); save() }
            SpaceHabit.get(dir).run { reset(); save() }
            GlideOutcomes.get(dir).run { reset(); save() }
            EmailMemory.get(dir).clear()
        }

        /** Learned uses since the last build after which hiding the keyboard rebuilds the frequencies. */
        private const val REBUILD_AFTER_WORDS = 50
        private const val TAG = "DevBoard"
        /** The file provider that hands clipboard pictures to the app they are inserted into (manifest). */
        private const val CLIP_AUTHORITY = "ai.smalltalk.android.clips"
        /** Autofill chips asked of the service at most. */
        private const val MAX_AUTOFILL = 6
        /** The keys' shares of the width in one-handed mode: what a press goes through, and how far they are dragged. */
        private val SIZES = floatArrayOf(0.72f, 0.8f, 0.9f)
        private const val NARROWEST = 0.6f
        private const val WIDEST = 0.95f
        /** The width of an emoji in the panel. */
        private const val EMOJI_DP = 45.8f
        /** What was said to look for an emoji comes with a full stop. */
        private val NOT_IN_A_NAME = Regex("[^\\p{L}\\p{M}\\p{N}]+")
    }
}

/** A field that is only written to: every question is answered at once with nothing. */
private class Unread(ic: InputConnection) : android.view.inputmethod.InputConnectionWrapper(ic, false) {
    override fun getTextBeforeCursor(n: Int, flags: Int): CharSequence? = null
    override fun getTextAfterCursor(n: Int, flags: Int): CharSequence? = null
    override fun getSelectedText(flags: Int): CharSequence? = null
    override fun getCursorCapsMode(reqModes: Int): Int = 0
    override fun getExtractedText(request: android.view.inputmethod.ExtractedTextRequest?, flags: Int): android.view.inputmethod.ExtractedText? = null
    override fun getSurroundingText(before: Int, after: Int, flags: Int): android.view.inputmethod.SurroundingText? = null
}
