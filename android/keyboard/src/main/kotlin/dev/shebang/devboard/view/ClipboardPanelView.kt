package dev.shebang.devboard.view

import android.content.Context
import android.widget.LinearLayout
import dev.shebang.devboard.R
import dev.shebang.devboard.ime.ClipboardHistory

/** What was copied lately, in place of the whole keyboard as the emoji are: the search and the way back above, and the cards. */
class ClipboardPanelView(context: Context) : LinearLayout(context) {

    interface Listener : PanelListener {
        fun onClipPaste(item: ClipboardHistory.Item)
        fun onClipPinned(key: String, pinned: Boolean)
        fun onClipRemove(key: String)
        fun onClipClear()
        fun onClipSearch()
    }

    var listener: Listener? = null
    val cards = ClipCards(context) { listener }.apply { clears = true }
    private val head = PanelHead(context, R.string.clipboard_search, { listener?.onClipSearch() }, { listener?.onPanelClose() })

    init {
        orientation = VERTICAL
        layoutDirection = LAYOUT_DIRECTION_LTR
        addView(head)
        addView(cards, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
    }

    fun setTheme(t: KeyboardTheme) {
        setBackgroundColor(t.background)
        head.setTheme(t)
        cards.setTheme(t)
    }
}
