package dev.shebang.devboard.view

import android.content.Context
import android.graphics.drawable.LayerDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.AbsListView
import android.widget.BaseAdapter
import android.widget.FrameLayout
import android.widget.GridView
import android.widget.LinearLayout
import android.widget.TextView
import dev.shebang.devboard.R
import dev.shebang.devboard.ime.ClipboardHistory

/**
 * The search for an emoji or for something copied, above the whole keyboard, which types into it: what was typed, and what
 * was found, which changes with every letter. Words to look for instead of an emoji stand where the suggestions are.
 */
class PanelSearchView(context: Context) : LinearLayout(context) {
    var onPick: ((String) -> Unit)? = null
    /** Back to the whole page. */
    var onBack: (() -> Unit)? = null
    /** Back to typing. */
    var onClose: (() -> Unit)? = null
    private val density = resources.displayMetrics.density
    private var theme = KeyboardTheme.current
    private fun dp(v: Int) = (v * density).toInt()
    private var found: List<String> = emptyList()

    private val back = key(R.string.emoji_back) { onBack?.invoke() }
    private val close = key(R.string.emoji_close_search) { onClose?.invoke() }
    private val field = TextView(context).apply {
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        gravity = Gravity.CENTER_VERTICAL
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.START
        setPadding(dp(10), 0, dp(10), 0)
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
    }
    private val grid = GridView(context)
    private val none = TextView(context).apply {
        text = context.getString(R.string.emoji_none)
        gravity = Gravity.CENTER
    }
    /** What was copied and fits; it has the place of the emoji. */
    val cards = ClipCards(context) { clips }.apply { none = R.string.clipboard_none }
    var clips: ClipboardPanelView.Listener? = null
    var columns
        get() = grid.numColumns
        set(v) { grid.numColumns = v }

    private val adapter = object : BaseAdapter() {
        override fun getCount() = found.size
        override fun getItem(position: Int) = found[position]
        override fun getItemId(position: Int) = position.toLong()
        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View =
            ((convertView as? TextView) ?: cell()).apply {
                text = found[position]
                contentDescription = found[position]
            }
    }

    private fun key(name: Int, onClick: () -> Unit) = View(context).apply {
        contentDescription = context.getString(name)
        setOnClickListener { onClick() }
    }

    init {
        orientation = VERTICAL
        layoutDirection = LAYOUT_DIRECTION_LTR
        val top = LinearLayout(context)
        fun add(v: View, width: Int, weight: Float = 0f) =
            top.addView(v, LayoutParams(width, LayoutParams.MATCH_PARENT, weight).apply { setMargins(dp(2), dp(3), dp(2), dp(3)) })
        add(back, dp(40))
        add(field, 0, 1f)
        add(close, dp(40))
        addView(top, LayoutParams(LayoutParams.MATCH_PARENT, dp(48)))
        grid.numColumns = EmojiPanelView.COLUMNS
        grid.stretchMode = GridView.STRETCH_COLUMN_WIDTH
        grid.isVerticalScrollBarEnabled = false
        grid.overScrollMode = OVER_SCROLL_NEVER
        grid.selector = android.graphics.drawable.ColorDrawable(0)
        grid.adapter = adapter
        val results = FrameLayout(context)
        results.addView(grid)
        results.addView(none)
        results.addView(cards)
        // Two rows, and enough of the third to say that there are more.
        addView(results, LayoutParams(LayoutParams.MATCH_PARENT, dp(2 * ROW_DP + ROW_DP / 2)))
    }

    fun setTheme(t: KeyboardTheme) {
        theme = t
        setBackgroundColor(t.background)
        fun look(icon: KeyIcon) = LayerDrawable(arrayOf(t.button(), IconDrawable(icon, t.keyText, 20 * density)))
        back.background = look(KeyIcon.BACK)
        close.background = look(KeyIcon.CLOSE)
        field.background = KeycapDrawable(t, t.field, down = true)
        none.setTextColor(t.keyTextSecondary)
        cards.setTheme(t)
        adapter.notifyDataSetChanged()
    }

    /** [ready] is false while the names are still being read. */
    fun show(query: String, emoji: List<String>, ready: Boolean) {
        ask(query, R.string.emoji_search, R.string.emoji_back)
        cards.visibility = GONE
        grid.visibility = VISIBLE
        found = emoji
        adapter.notifyDataSetChanged()
        grid.setSelection(0)
        none.visibility = if (ready && emoji.isEmpty()) VISIBLE else GONE
    }

    fun show(query: String, found: List<ClipboardHistory.Item>) {
        ask(query, R.string.clipboard_search, R.string.clipboard_title)
        cards.show(found)
        cards.scrollTo(0, 0)
        cards.visibility = VISIBLE
        grid.visibility = GONE
        none.visibility = GONE
    }

    private fun ask(query: String, empty: Int, page: Int) {
        field.text = query.ifEmpty { context.getString(empty) }
        field.setTextColor(if (query.isEmpty()) theme.keyTextSecondary else theme.keyText)
        back.contentDescription = context.getString(page)
    }

    private fun cell() = TextView(context).apply {
        gravity = Gravity.CENTER
        setTextSize(TypedValue.COMPLEX_UNIT_DIP, 28f)
        setTextColor(theme.stripText)
        includeFontPadding = false
        layoutParams = AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ROW_DP))
        setOnClickListener { onPick?.invoke(text.toString()) }
    }

    private companion object {
        const val ROW_DP = 43
    }
}
