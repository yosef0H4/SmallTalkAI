package dev.shebang.devboard.view

import android.content.Context
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import dev.shebang.devboard.layout.BarConfig
import dev.shebang.devboard.settings.StripMode

/**
 * What is above the keys: the top row with the talk key and the buttons that the user chose ([TopBarView]), and below it
 * the whole width for the suggestions, or for chips (autofill, a paste, addresses), what the app has to say about talking,
 * and in a terminal, which has no words to suggest, its keys. Above both are the tools for those who want them, or the
 * search of a page. Without letters below, the talk key is a big one under all of them.
 */
class TopStripView(context: Context) : LinearLayout(context) {
    /** Undo, copy, paste and so on. */
    val tools = TerminalBarView(context)
    val buttons = TopBarView(context)
    /** A terminal's keys. */
    val terminal = TerminalBarView(context)
    val suggestions = SuggestionStripView(context)
    /** Words to look for, while an emoji is being looked for. */
    val finds = SuggestionStripView(context)
    val autofill = AutofillStripView(context)
    val search = PanelSearchView(context)
    private val density = resources.displayMetrics.density
    /** The row with the talk key. */
    val topHeight = (46 * density).toInt()
    /** The row of suggestions. */
    val rowHeight = (40 * density).toInt()
    private val top = LinearLayout(context)
    private val middle = FrameLayout(context)
    private var panel: View? = null
    /** The talk key has a row of its own. */
    private var bigTalk: View? = null
    /** What is left of the strip over a page while someone talks. */
    val talkHeight get() = if (bigTalk == null || searching) topHeight else (BIG_TALK_DP * density).toInt()
    private var mode = StripMode.WORDS
    private var composing = false
    /** The suggestions are next-word predictions, not a word in progress. */
    private var predicting = false
    private var inTerminal = false
    private var voice = false
    private var searching = false
    /** Something copied is being looked for, for which there are no words to propose. */
    private var inClips = false
    /** A page stands in place of the keys. */
    private var paged = false
    private var hasAutofill = false
    /** The user swiped the chips away in this field; new suggestions for it stay hidden. */
    private var autofillDismissed = false
    /** The chips were swiped away: the clipboard chip's clip counts as handled. */
    var onChipsDismissed: (() -> Unit)? = null
    /** The address cards were swiped away (the other chips stay). */
    var onEmailsDismissed: (() -> Unit)? = null

    init {
        orientation = VERTICAL
        // The keys and the talk key keep their sides in every language, as the keys below do.
        layoutDirection = LAYOUT_DIRECTION_LTR
        middle.layoutDirection = LAYOUT_DIRECTION_LTR
        fun fill(into: FrameLayout, vararg views: View) {
            for (v in views) into.addView(v, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        }
        fill(middle, terminal, suggestions, autofill)
        addView(search, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        addView(tools, LayoutParams(LayoutParams.MATCH_PARENT, (42 * density).toInt()))
        addView(top, LayoutParams(LayoutParams.MATCH_PARENT, topHeight))
        addView(middle, LayoutParams(LayoutParams.MATCH_PARENT, rowHeight))
        top.addView(finds, LayoutParams(0, LayoutParams.MATCH_PARENT, 5f))
        top.addView(buttons, LayoutParams(0, LayoutParams.MATCH_PARENT, 4f))
        autofill.onDismiss = dismiss@{
            if (autofill.hasEmails) {
                // Only the address cards go: the password manager's chips come back when the typing stops.
                autofill.setEmails(emptyList())
                apply()
                onEmailsDismissed?.invoke()
                return@dismiss
            }
            autofillDismissed = true
            hasAutofill = false
            autofill.setClip(null)
            apply()
            autofill.clear()
            onChipsDismissed?.invoke()
        }
        apply()
    }

    /** The app's talk key, a [big] one or among the buttons, and what the app has to say about talking. */
    fun setVoiceViews(talk: View, panel: View, big: Boolean) {
        this.panel = panel
        middle.addView(panel, FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        if (big) {
            bigTalk = talk
            val gap = (2 * density).toInt()
            addView(talk, LayoutParams(LayoutParams.MATCH_PARENT, talkHeight - 2 * gap).apply { setMargins(gap, gap, gap, gap) })
        } else buttons.setTalk(talk)
        apply()
    }

    fun setTheme(t: KeyboardTheme) {
        setBackgroundColor(t.background)
        tools.setTheme(t)
        buttons.setTheme(t)
        terminal.setTheme(t)
        suggestions.setTheme(t)
        finds.setTheme(t)
        search.setTheme(t)
    }

    fun setMode(m: StripMode) {
        mode = m
        apply()
    }

    /** The app has something to say about talking. */
    fun setVoice(active: Boolean) {
        if (voice == active) return
        voice = active
        apply()
    }

    /** An emoji is being looked for, and the suggestions are words to look for; or something copied ([clips]). */
    fun setSearching(on: Boolean, clips: Boolean = false) {
        searching = on
        inClips = clips
        composing = false
        suggestions.clear()
        finds.clear()
        apply()
    }

    /** Over a page only the talk key's row stays, for whoever is talking. */
    fun setPaged(on: Boolean) {
        if (paged == on) return
        paged = on
        apply()
    }

    fun setButtons(next: BarConfig) {
        if (next == buttons.config) return
        buttons.setConfig(next)
        apply()
    }

    /** A terminal shows no suggestions, but keys. */
    fun setTerminal(on: Boolean) {
        if (inTerminal == on) return
        inTerminal = on
        apply()
    }

    /** Suggestions are showing ([c]); [predicting] when they are next words after a space, not a word typed. */
    fun setComposing(c: Boolean, predicting: Boolean = false) {
        val p = c && predicting
        if (composing == c && this.predicting == p) return
        composing = c
        this.predicting = p
        apply()
    }

    /** The clipboard chip, or null to remove it; it shares the autofill chips' row and its swipe. */
    fun setClip(chip: View?) {
        autofill.setClip(chip)
        apply()
    }

    /** Cards for remembered addresses (or removes them when [chips] is empty); they show while a word is typed. */
    fun setEmails(chips: List<View>) {
        autofill.setEmails(chips)
        apply()
    }

    /** A new field: its chips show even if the last field's were swiped away. */
    fun resetAutofill() {
        autofillDismissed = false
        buttons.scrollTo(0, 0)
        setAutofill(emptyList())
    }

    /** Shows the autofill chips (or removes them when [chips] is empty). */
    fun setAutofill(chips: List<View>) {
        if (autofillDismissed) return
        hasAutofill = chips.isNotEmpty()
        // The row is shown before the chips go in: a chip attached while hidden gives up its surface for good.
        apply()
        if (chips.isEmpty()) autofill.clear() else autofill.show(chips)
    }

    private fun apply() {
        val words = composing && mode.words
        val wordInProgress = words && !predicting
        // Address cards are offered for what is being typed, so they show over a word in progress.
        val chips = autofill.hasEmails || ((hasAutofill || autofill.hasClip) && !wordInProgress)
        val shown = when {
            voice -> panel
            inTerminal -> terminal
            chips -> autofill
            words -> suggestions
            // There are no suggestions to leave the row to.
            bigTalk != null -> panel
            // Empty, with its lines, so that the row looks the same before the first word.
            mode.words -> suggestions
            else -> null
        }
        for (i in 0 until middle.childCount) middle.getChildAt(i).let { it.visibility = if (it === shown) VISIBLE else GONE }
        // What was found has the place of the suggestions. Without them the row only comes for something else.
        middle.visibility = if (if (searching || paged) !voice else shown == null && !mode.words) GONE else VISIBLE
        top.visibility = if (paged && bigTalk != null) GONE else if (searching || buttons.config?.items?.isNotEmpty() == true) VISIBLE else GONE
        finds.visibility = if (searching && !inClips) VISIBLE else GONE
        search.visibility = if (searching) VISIBLE else GONE
        // The letters are out during a search, and what was found needs the space more.
        bigTalk?.run {
            val height = talkHeight - 2 * (layoutParams as LayoutParams).topMargin
            if (layoutParams.height != height) layoutParams = layoutParams.apply { this.height = height }
        }
        tools.visibility = if (mode.tools && !searching && !paged && !inTerminal) VISIBLE else GONE
        if (!words) suggestions.clear()
    }

    private companion object {
        const val BIG_TALK_DP = 72
    }
}
