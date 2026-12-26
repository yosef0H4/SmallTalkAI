package dev.shebang.devboard.view

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Paint
import android.graphics.drawable.LayerDrawable
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.animation.DecelerateInterpolator
import android.widget.AbsListView
import android.widget.BaseAdapter
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import dev.shebang.devboard.R
import dev.shebang.devboard.dict.EmojiUses
import kotlin.math.abs

/**
 * The emoji, in place of the whole keyboard: the search and the way back above, every emoji the phone's font can draw in one long
 * list, where a swipe to the side goes to the next group, and one row below with ABC, the groups and Delete. Emoji come from Unicode's list (assets/emoji).
 */
class EmojiPanelView(context: Context) : LinearLayout(context) {

    interface Listener : PanelListener {
        fun onEmoji(emoji: String)
        fun onEmojiSearch()
    }

    var listener: Listener? = null
    private val density = resources.displayMetrics.density
    private fun dp(v: Int) = (v * density).toInt()
    private var theme = KeyboardTheme.current
    private val head = PanelHead(context, R.string.emoji_search, { listener?.onEmojiSearch() }, { listener?.onPanelClose() })
    private var list = ListView(context)
    /** The next group while the finger pulls it in. */
    private var beside = ListView(context)
    private val tabs = LinearLayout(context)
    private val tabScroll = HorizontalScrollView(context)
    private val letters = TextView(context)
    private val delete = View(context)
    /** How many stand beside each other. */
    var columns = COLUMNS
        set(v) {
            if (field == v) return
            field = v
            rebuild()
        }

    /** A group's name, or a line of emoji. */
    private class Line(val title: String?, val emoji: List<String>)

    /** The groups in order (the most used first) with where each starts in [lines]. */
    private val groupNames = ArrayList<String>()
    private val groupStart = ArrayList<Int>()
    private var lines: List<Line> = emptyList()
    private var all: List<Pair<String, List<String>>> = emptyList()
    private var marked = -1
    private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private val adapter = object : BaseAdapter() {
        override fun getCount() = lines.size
        override fun getItem(position: Int) = lines[position]
        override fun getItemId(position: Int) = position.toLong()
        override fun getViewTypeCount() = 2
        override fun getItemViewType(position: Int) = if (lines[position].title != null) 0 else 1
        override fun isEnabled(position: Int) = false
        override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
            val line = lines[position]
            if (line.title != null) return ((convertView as? TextView) ?: heading()).apply {
                text = groupName(line.title)
                setTextColor(theme.keyTextSecondary)
            }
            val row = (convertView as? LinearLayout) ?: LinearLayout(context).apply {
                layoutParams = AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(ROW_DP))
            }
            while (row.childCount < columns) row.addView(cell())
            while (row.childCount > columns) row.removeViewAt(row.childCount - 1)
            for (i in 0 until columns) (row.getChildAt(i) as TextView).apply {
                val e = line.emoji.getOrNull(i)
                text = e.orEmpty()
                contentDescription = e
                isClickable = e != null
                visibility = if (e != null) VISIBLE else INVISIBLE
            }
            return row
        }
    }

    private fun heading() = TextView(context).apply {
        gravity = Gravity.BOTTOM
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
        setPadding(dp(8), 0, dp(8), dp(4))
        layoutParams = AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(28))
    }

    private fun cell() = TextView(context).apply {
        gravity = Gravity.CENTER
        setTextSize(TypedValue.COMPLEX_UNIT_DIP, 28f)
        setTextColor(theme.keyText)
        includeFontPadding = false
        layoutParams = LayoutParams(0, LayoutParams.MATCH_PARENT, 1f)
        setOnClickListener { if (text.isNotEmpty()) pick(text.toString()) }
    }

    init {
        orientation = VERTICAL
        layoutDirection = LAYOUT_DIRECTION_LTR
        addView(head)
        val pages = Pages()
        for (l in listOf(list, beside)) {
            l.divider = null
            l.isVerticalScrollBarEnabled = false
            l.overScrollMode = OVER_SCROLL_NEVER
            l.selector = android.graphics.drawable.ColorDrawable(0)
            l.adapter = adapter
            l.setOnScrollListener(object : AbsListView.OnScrollListener {
                override fun onScrollStateChanged(view: AbsListView, state: Int) = Unit
                override fun onScroll(view: AbsListView, first: Int, visible: Int, total: Int) {
                    if (view === list) markTab(groupAt(first))
                }
            })
            pages.addView(l)
        }
        beside.visibility = GONE
        addView(pages, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
        val bottom = LinearLayout(context)
        fun key(v: View, width: Int) = bottom.addView(v, LayoutParams(dp(width), LayoutParams.MATCH_PARENT).apply { setMargins(dp(2), dp(3), dp(2), dp(3)) })
        letters.gravity = Gravity.CENTER
        letters.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        letters.contentDescription = context.getString(R.string.panel_back)
        letters.setOnClickListener { listener?.onPanelClose() }
        key(letters, 52)
        tabScroll.isHorizontalScrollBarEnabled = false
        tabScroll.overScrollMode = OVER_SCROLL_NEVER
        tabScroll.isHorizontalFadingEdgeEnabled = true
        tabScroll.setFadingEdgeLength(dp(16))
        tabScroll.addView(tabs, ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.MATCH_PARENT))
        bottom.addView(tabScroll, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f))
        delete.contentDescription = context.getString(R.string.key_delete)
        repeatWhileHeld(delete) { first -> listener?.onPanelBackspace(first) }
        key(delete, 52)
        addView(bottom, LayoutParams(LayoutParams.MATCH_PARENT, dp(50)))
    }

    /** Reads the emoji list once; keeps only what the font can draw. Call off the main thread. */
    fun loadEmoji(): List<Pair<String, List<String>>> {
        val paint = Paint()
        val out = ArrayList<Pair<String, List<String>>>()
        var name: String? = null
        var list = ArrayList<String>()
        context.assets.open(ASSET).bufferedReader().useLines { lines ->
            for (line in lines) {
                if (line.startsWith("= ")) {
                    name?.let { if (list.isNotEmpty()) out += it to list }
                    name = line.substring(2)
                    list = ArrayList()
                } else if (line.isNotEmpty()) {
                    val e = line.substringBefore('\t')
                    if (paint.hasGlyph(e)) list += e
                }
            }
        }
        name?.let { if (list.isNotEmpty()) out += it to list }
        return out
    }

    /** The groups to show, from [loadEmoji]. */
    fun setEmoji(groups: List<Pair<String, List<String>>>) {
        all = groups
        rebuild()
    }

    /** Shows the panel at its start, with the most used emoji as they are now. */
    fun open(lettersLabel: String) {
        letters.text = lettersLabel
        rebuild()
        list.setSelection(0)
        tabScroll.scrollTo(0, 0)
    }

    fun setTheme(t: KeyboardTheme) {
        theme = t
        setBackgroundColor(t.background)
        head.setTheme(t)
        letters.background = t.button()
        letters.setTextColor(t.keyText)
        delete.background = LayerDrawable(arrayOf(t.button(), IconDrawable(KeyIcon.BACKSPACE, t.keyText, 22 * density)))
        buildTabs()
        adapter.notifyDataSetChanged()
    }

    private var uses = EmojiUses.parse(prefs.getString(KEY_USED, null) ?: prefs.getString(KEY_RECENT, null).orEmpty())

    fun mostUsed(): List<String> = uses.order

    /** Writes [e] and counts it. The page keeps its order until it is opened again, so that nothing moves under the finger. */
    fun pick(e: String) {
        uses = uses.used(e)
        prefs.edit().putString(KEY_USED, uses.toString()).remove(KEY_RECENT).apply()
        listener?.onEmoji(e)
    }

    /** The list, which scrolls by itself, and a finger that goes to the side pulls in the group before or after. */
    private inner class Pages : FrameLayout(context) {
        private val slop = ViewConfiguration.get(context).scaledTouchSlop
        private var tracker: VelocityTracker? = null
        private var downX = 0f
        private var downY = 0f
        private var pulling = false
        /** The group that [beside] shows. */
        private var other = -1
        private var settling: Animator? = null

        private fun follow(e: MotionEvent) {
            if (e.actionMasked == MotionEvent.ACTION_DOWN) {
                settling?.end()
                tracker?.recycle()
                tracker = VelocityTracker.obtain()
                downX = e.x
                downY = e.y
                pulling = false
            }
            tracker?.addMovement(e)
        }

        override fun onInterceptTouchEvent(e: MotionEvent): Boolean {
            follow(e)
            if (e.actionMasked == MotionEvent.ACTION_MOVE && !pulling) {
                val x = abs(e.x - downX)
                if (x > slop && x > 1.5f * abs(e.y - downY)) {
                    pulling = true
                    // From here on, or the page would jump by what it took to know.
                    downX = e.x
                    parent.requestDisallowInterceptTouchEvent(true)
                }
            }
            return pulling
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            if (e.actionMasked != MotionEvent.ACTION_DOWN) follow(e)
            when (e.actionMasked) {
                MotionEvent.ACTION_MOVE -> if (pulling) pull(e.x - downX)
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pulling) {
                        tracker?.computeCurrentVelocity(1000)
                        settle(if (e.actionMasked == MotionEvent.ACTION_CANCEL) null else tracker?.xVelocity ?: 0f)
                    }
                    pulling = false
                    tracker?.recycle()
                    tracker = null
                }
            }
            return true
        }

        private fun pull(dx: Float) {
            val next = if (dx == 0f) -1 else marked + if (dx < 0) 1 else -1
            if (next !in groupStart.indices) {
                // Nothing further: it gives a little.
                other = -1
                beside.visibility = GONE
                list.translationX = dx / 4
                return
            }
            if (next != other) {
                other = next
                beside.visibility = VISIBLE
                beside.setSelection(groupStart[next])
            }
            list.translationX = dx
            beside.translationX = dx + if (dx < 0) width else -width
        }

        private fun settle(velocity: Float?) {
            val at = list.translationX
            val fast = velocity != null && abs(velocity) > FLING_DP * density
            val go = other >= 0 && velocity != null && if (fast) velocity * at > 0 else abs(at) > width / 3f
            val left = at < 0
            settling = ValueAnimator.ofFloat(at, if (!go) 0f else if (left) -width.toFloat() else width.toFloat()).apply {
                duration = 170
                interpolator = DecelerateInterpolator()
                addUpdateListener {
                    val x = it.animatedValue as Float
                    list.translationX = x
                    beside.translationX = x + if (left) width else -width
                }
                addListener(object : AnimatorListenerAdapter() {
                    override fun onAnimationEnd(animation: Animator) {
                        settling = null
                        if (go) list = beside.also { beside = list }
                        list.translationX = 0f
                        beside.visibility = GONE
                        if (go) markTab(other)
                        other = -1
                    }
                })
                start()
            }
        }
    }

    private fun rebuild() {
        groupNames.clear()
        groupStart.clear()
        val out = ArrayList<Line>()
        for ((name, emoji) in listOf(MOST_USED to uses.most(columns * 4, all.flatMapTo(HashSet()) { it.second }::contains)) + all) {
            if (emoji.isEmpty()) continue
            groupNames += name
            groupStart += out.size
            out += Line(name, emptyList())
            emoji.chunked(columns).mapTo(out) { Line(null, it) }
        }
        lines = out
        adapter.notifyDataSetChanged()
        buildTabs()
    }

    private fun groupAt(position: Int) = groupStart.indexOfLast { it <= position }.coerceAtLeast(0)

    private fun groupName(name: String) = GROUPS[name]?.let { context.getString(it.second) } ?: name

    private fun buildTabs() {
        tabs.removeAllViews()
        for ((i, name) in groupNames.withIndex()) {
            val v = View(context)
            v.contentDescription = groupName(name)
            v.setOnClickListener { list.setSelection(groupStart[i]) }
            tabs.addView(v, LayoutParams(dp(TAB_DP), LayoutParams.MATCH_PARENT))
        }
        marked = -1
        markTab(groupAt(list.firstVisiblePosition))
    }

    @SuppressLint("UseKtx")
    private fun markTab(index: Int) {
        if (index == marked) return
        marked = index
        for (i in 0 until tabs.childCount) {
            val icon = IconDrawable(GROUPS[groupNames[i]]?.first ?: KeyIcon.EMOJI, if (i == index) theme.keyText else theme.keyTextSecondary, 23 * density)
            tabs.getChildAt(i).background = if (i == index) LayerDrawable(arrayOf(KeycapDrawable(theme, theme.key, down = true), icon)) else icon
        }
        // The group being looked at stays in view.
        tabScroll.smoothScrollTo((index * dp(TAB_DP) - (tabScroll.width - dp(TAB_DP)) / 2).coerceAtLeast(0), 0)
    }

    companion object {
        const val ASSET = "emoji/emoji.txt"
        const val COLUMNS = 9
        private const val ROW_DP = 43
        private const val TAB_DP = 42
        /** The search, six rows, and the row below. */
        const val HEIGHT_DP = PanelHead.HEIGHT_DP + 6 * ROW_DP + 50
        private const val PREFS = "emoji"
        private const val KEY_USED = "used"
        /** Older versions kept the latest ones. */
        private const val KEY_RECENT = "recent"
        private const val MOST_USED = "Most used"
        /** Faster than this, in dp a second, a short swipe is enough. */
        private const val FLING_DP = 350
        /** The emoji list's group names (English in the asset), each with its icon and what people call it. */
        private val GROUPS = mapOf(
            MOST_USED to (KeyIcon.RECENT to R.string.emoji_most_used), "Smileys & Emotion" to (KeyIcon.EMOJI to R.string.emoji_smileys),
            "People & Body" to (KeyIcon.PEOPLE to R.string.emoji_people), "Animals & Nature" to (KeyIcon.ANIMALS to R.string.emoji_animals),
            "Food & Drink" to (KeyIcon.FOOD to R.string.emoji_food), "Travel & Places" to (KeyIcon.TRAVEL to R.string.emoji_travel),
            "Activities" to (KeyIcon.ACTIVITIES to R.string.emoji_activities), "Objects" to (KeyIcon.OBJECTS to R.string.emoji_objects),
            "Symbols" to (KeyIcon.SYMBOLS to R.string.emoji_symbols), "Flags" to (KeyIcon.FLAGS to R.string.emoji_flags),
        )
    }
}
