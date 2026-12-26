package dev.shebang.devboard.view

import android.content.Context
import android.view.View
import dev.shebang.devboard.R
import dev.shebang.devboard.layout.BarItem

/**
 * The top row: buttons in the order that the user chose, which scroll, with the app's talk key among them. The talk key has
 * the room that the buttons before it leave, so that it ends at the edge, and it stays in sight when the row is scrolled.
 */
class TopBarView(context: Context) : TerminalBarView(context) {
    enum class Repeat { NOTHING, READY, CANCELS }

    private var talk: View? = null
    private var repeat = Repeat.NOTHING
    private var hand: Boolean? = null

    init {
        // The talk key at the edge would fade too.
        isHorizontalFadingEdgeEnabled = false
        isFillViewport = false
    }

    fun setTalk(view: View) {
        talk = view
        // Above the buttons that go by below it, without a shadow.
        view.outlineProvider = null
        view.translationZ = 1f
        config?.let(::setConfig)
    }

    fun setRepeat(now: Repeat) {
        if (repeat == now) return
        repeat = now
        showFaces()
    }

    /** The side that the keys are at for one hand, true for the left, or null. */
    fun setHand(left: Boolean?) {
        hand = left
        showFaces()
    }

    override fun viewFor(item: BarItem): View = if (item.isTalk) talk ?: View(context) else makeChip(item).apply {
        minWidth = 0
        maxLines = 1
        setPadding(0, 0, 0, 0)
    }

    override fun face(item: BarItem): Face {
        val usual = super.face(item)
        return when (item.action) {
            BarItem.ACTION_HAND_LEFT, BarItem.ACTION_HAND_RIGHT ->
                if (hand == (item.action == BarItem.ACTION_HAND_LEFT)) Face(KeyIcon.FULL, R.string.one_handed_full_width, usual.ink, usual.fill) else usual
            BarItem.ACTION_REPEAT -> when (repeat) {
                Repeat.NOTHING -> Face(usual.icon, usual.name, look.keyTextSecondary, usual.fill)
                Repeat.READY -> usual
                Repeat.CANCELS -> Face(KeyIcon.CLOSE, R.string.bar_action_cancel, look.onPressed, look.cancel)
            }
            else -> usual
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val room = MeasureSpec.getSize(widthMeasureSpec)
        val at = talk?.let(row::indexOfChild) ?: -1
        val (cell, wide) = widths(room, row.childCount, at, density)
        for (i in 0 until row.childCount) {
            val lp = row.getChildAt(i).layoutParams as MarginLayoutParams
            lp.width = (if (i == at) wide else cell) - lp.leftMargin - lp.rightMargin
        }
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        super.onLayout(changed, l, t, r, b)
        keepTalk()
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        keepTalk()
    }

    private fun keepTalk() {
        val v = talk ?: return
        if (v.parent !== row) return
        v.translationX = (v.left.coerceIn(scrollX, maxOf(scrollX, scrollX + width - v.width)) - v.left).toFloat()
    }

    companion object {
        private const val TALK_DP = 108
        private const val LEAST_DP = 35
        private const val MOST_DP = 45

        /** The widths of a button and of the talk key, which is number [talk] of [count], or -1 when it is not there. */
        internal fun widths(room: Int, count: Int, talk: Int, density: Float): Pair<Int, Int> {
            val most = (MOST_DP * density).toInt()
            val least = (LEAST_DP * density).toInt()
            // Closer together when all of them fit so.
            if (talk < 0) return (if (count == 0 || room / count < least) most else (room / count).coerceAtMost(most * 2)) to 0
            val talkLeast = (TALK_DP * density).toInt()
            // All of them fit: the talk key has what is left.
            if ((count - 1) * most + talkLeast <= room) return most to room - (count - 1) * most
            val cell = if (talk == 0) most else ((room - talkLeast) / talk).coerceIn(least, most)
            return cell to (room - talk * cell).coerceIn(talkLeast, maxOf(talkLeast, room * 55 / 100))
        }
    }
}
