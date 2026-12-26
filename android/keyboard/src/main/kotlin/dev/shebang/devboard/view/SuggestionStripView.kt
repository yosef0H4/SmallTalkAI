package dev.shebang.devboard.view

import android.content.Context
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView

/** Three candidate slots. Views are created once; showing new words only sets text. */
class SuggestionStripView(context: Context) : LinearLayout(context) {
    var onSuggestion: ((String) -> Unit)? = null
    private val slots = Array(3) { TextView(context) }
    /** The word each slot stands for (its label may carry a mark). */
    private val values = arrayOfNulls<String>(3)
    private var theme: KeyboardTheme = KeyboardTheme.current
    private val pad = (3 * resources.displayMetrics.density).toInt()

    init {
        orientation = HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        for ((i, s) in slots.withIndex()) {
            s.gravity = Gravity.CENTER
            s.setTextSize(TypedValue.COMPLEX_UNIT_SP, SIZE)
            s.maxLines = 1
            s.setPadding(pad, 0, pad, 0)
            // Cut from the middle, so a long email address keeps its name and its domain.
            s.ellipsize = android.text.TextUtils.TruncateAt.MIDDLE
            s.isClickable = true
            s.setOnClickListener { values[i]?.takeIf { it.isNotEmpty() }?.let { w -> onSuggestion?.invoke(w) } }
            addView(s, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f))
            if (i < slots.size - 1) {
                val divider = View(context)
                divider.tag = "divider"
                addView(divider, LayoutParams(1, (24 * resources.displayMetrics.density).toInt()))
            }
        }
        applyTheme()
    }

    fun setTheme(t: KeyboardTheme) {
        theme = t
        applyTheme()
    }

    private fun applyTheme() {
        setBackgroundColor(theme.background)
        for (s in slots) s.setTextColor(theme.stripText)
        for (i in 0 until childCount) {
            val v = getChildAt(i)
            if (v.tag == "divider") v.setBackgroundColor(theme.keyTextSecondary and 0x60FFFFFF)
        }
    }

    /**
     * One line across the whole strip: the words a glide will write if the finger lifts now, or dictation's
     * status. Not a word to pick: tapping it does nothing (a tap on "Listening — tap the mic to stop" wrote that
     * line into the text, B37).
     */
    fun showPreview(text: String) {
        setSideSlotsVisible(false)
        slots[1].text = text
        values[1] = null
        slots[1].setTextColor(theme.stripText)
        slots[1].setTypeface(null, android.graphics.Typeface.BOLD)
    }

    private fun setSideSlotsVisible(visible: Boolean) {
        val v = if (visible) VISIBLE else GONE
        if (slots[0].visibility == v) return
        slots[0].visibility = v
        slots[2].visibility = v
        for (i in 0 until childCount) {
            val c = getChildAt(i)
            if (c.tag == "divider") c.visibility = v
        }
    }

    fun show(words: List<String>) {
        // A word alone in the middle (a long email address, say) has the whole strip. Without words the lines stay.
        val filled = slots.indices.filter { words.getOrNull(it).orEmpty().isNotEmpty() }
        setSideSlotsVisible(filled != listOf(1))
        for (i in slots.indices) {
            slots[i].text = words.getOrNull(i) ?: ""
            values[i] = words.getOrNull(i)
            slots[i].setTextColor(theme.stripText)
            // The middle slot (best candidate) is bold, like most keyboards.
            slots[i].setTypeface(null, if (i == 1 && words.size > 1) android.graphics.Typeface.BOLD else android.graphics.Typeface.NORMAL)
        }
        share()
    }

    /**
     * Space will change [typed] to [fix]: [typed] on the left with a check mark (tap to keep it as typed),
     * [fix] in the middle in the accent colour (what space writes), [other] on the right.
     */
    fun showCorrection(typed: String, fix: String, other: String?) {
        setSideSlotsVisible(true)
        val words = arrayOf(typed, fix, other)
        for (i in slots.indices) {
            values[i] = words[i]
            slots[i].text = if (i == 0) "\u2713 $typed" else words[i] ?: ""
            slots[i].setTextColor(if (i == 1) theme.fix else theme.stripText)
            slots[i].setTypeface(null, if (i == 1) android.graphics.Typeface.BOLD else android.graphics.Typeface.NORMAL)
        }
        share()
    }

    /** All three have the same width and size; the letters shrink a little before a long word is cut. */
    private fun share() {
        for (s in slots) s.setTextSize(TypedValue.COMPLEX_UNIT_SP, SIZE)
        val longest = slots.maxOf { it.paint.measureText(it.text.toString()) }
        val room = width / slots.count { it.visibility == VISIBLE } - 2f * pad
        if (room <= 0 || longest <= room) return
        for (s in slots) s.setTextSize(TypedValue.COMPLEX_UNIT_SP, SIZE * (room / longest).coerceAtLeast(0.78f))
    }

    fun clear() = show(emptyList())

    private companion object { const val SIZE = 16f }
}
