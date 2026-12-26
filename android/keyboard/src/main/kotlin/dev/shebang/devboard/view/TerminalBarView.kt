package dev.shebang.devboard.view

import android.content.Context
import android.graphics.drawable.Drawable
import android.graphics.drawable.LayerDrawable
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import dev.shebang.devboard.input.ModState
import dev.shebang.devboard.input.Modifier
import dev.shebang.devboard.input.ModifierState
import dev.shebang.devboard.layout.BarConfig
import dev.shebang.devboard.layout.BarItem
import dev.shebang.devboard.R

/** The horizontally scrolling row of terminal keys, modifiers and snippets. */
open class TerminalBarView(context: Context) : HorizontalScrollView(context) {

    interface Listener {
        fun onBarKey(item: BarItem)
        fun onBarKeyRepeat(item: BarItem)
        fun onBarModifier(item: BarItem, modifier: Modifier)
        fun onBarSnippet(item: BarItem)
        /** A panel item: the emoji or the clipboard history in place of the keys. */
        fun onBarPanel(item: BarItem) = Unit
        /** An action item: an edit on the app's text, settings, or one-handed mode. */
        fun onBarAction(item: BarItem) = Unit
        /** An item that also does something when it is held. */
        fun onBarHold(item: BarItem, view: View) = Unit
        fun onBarPress()
    }

    var listener: Listener? = null
    protected val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
    }
    protected val density = resources.displayMetrics.density
    protected var look: KeyboardTheme = KeyboardTheme.current
    var config: BarConfig? = null
        private set
    private val modifierViews = HashMap<Modifier, TextView>()
    private val handler = Handler(Looper.getMainLooper())

    init {
        // A few keys share the whole width; more of them scroll.
        isFillViewport = true
        isHorizontalScrollBarEnabled = false
        overScrollMode = OVER_SCROLL_NEVER
        // Chips fade out where there is more to scroll, instead of being cut off (at the mic, or the edge).
        isHorizontalFadingEdgeEnabled = true
        setFadingEdgeLength((16 * density).toInt())
        addView(row, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.MATCH_PARENT))
    }

    fun setTheme(t: KeyboardTheme) {
        look = t
        setBackgroundColor(t.background)
        config?.let { setConfig(it) }
    }

    open fun setConfig(c: BarConfig) {
        config = c
        row.removeAllViews()
        modifierViews.clear()
        glyphs.clear()
        for (item in c.items) row.addView(viewFor(item), chipParams())
        showFaces()
    }

    protected open fun viewFor(item: BarItem): View = makeChip(item)

    /** The items drawn as icons, which may change what they show. */
    private val glyphs = HashMap<BarItem, View>()

    protected class Face(val icon: KeyIcon, val name: Int, val ink: Int, val fill: Int)

    protected open fun face(item: BarItem) = Face(glyphFor(item), glyphName(item), look.stripText, look.keyFunctional)

    protected fun showFaces() {
        for ((item, v) in glyphs) {
            val face = face(item)
            v.background = LayerDrawable(listOfNotNull(
                chipBackground(face.fill), IconDrawable(face.icon, face.ink, 21 * density),
                if (item.action == BarItem.ACTION_SETTINGS) IconDrawable(KeyIcon.MENU, look.keyTextSecondary, 13 * density, inCorner = true) else null,
            ).toTypedArray())
            v.contentDescription = context.getString(face.name)
        }
    }

    /** Highlights the modifiers that are on. */
    fun updateModifiers(state: ModifierState) {
        for ((m, v) in modifierViews) styleModifier(v, state.state(m))
    }

    private fun chipParams() = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
        val across = (2 * density).toInt()
        val down = (3 * density).toInt()
        setMargins(across, down, across, down)
    }

    private fun chipBackground(color: Int, down: Boolean = false): Drawable = KeycapDrawable(look, color, down)

    protected fun makeChip(item: BarItem): TextView {
        val v = TextView(context)
        v.text = item.label
        v.gravity = Gravity.CENTER
        v.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        v.minWidth = ((if (item.hasGlyph) 38 else 40) * density).toInt()
        if (!item.hasGlyph) v.setPadding((6 * density).toInt(), 0, (6 * density).toInt(), 0)
        v.isClickable = true
        v.isFocusable = false
        v.contentDescription = item.label
        when {
            item.isModifier -> {
                val mod = Modifier.parse(item.mod ?: "")
                if (mod != null) modifierViews[mod] = v
                styleModifier(v, ModState.OFF)
                v.setOnClickListener {
                    listener?.onBarPress()
                    if (mod != null) listener?.onBarModifier(item, mod)
                }
            }
            item.hasGlyph -> {
                // A single-colour glyph, like the mic, rather than the label.
                v.text = ""
                glyphs[item] = v
                if (item.action == BarItem.ACTION_SETTINGS) v.setOnLongClickListener {
                    listener?.onBarHold(item, it)
                    true
                }
                v.setOnClickListener {
                    listener?.onBarPress()
                    if (item.isPanel) listener?.onBarPanel(item) else listener?.onBarAction(item)
                }
            }
            item.isAction -> {
                v.background = chipBackground(look.keyFunctional)
                v.setTextColor(look.stripText)
                BarItem.ACTIONS[item.action]?.let { v.contentDescription = "${context.getString(it.labelRes)} ${item.label}" }
                v.setOnClickListener {
                    listener?.onBarPress()
                    listener?.onBarAction(item)
                }
            }
            item.isSnippet -> {
                v.background = chipBackground(look.key)
                v.setTextColor(look.fix)
                v.setOnClickListener {
                    listener?.onBarPress()
                    listener?.onBarSnippet(item)
                }
            }
            else -> {
                v.background = chipBackground(look.keyFunctional)
                v.setTextColor(look.stripText)
                if (item.repeat) attachRepeat(v, item) else v.setOnClickListener {
                    listener?.onBarPress()
                    listener?.onBarKey(item)
                }
            }
        }
        return v
    }

    private fun styleModifier(v: TextView, state: ModState) {
        v.background = chipBackground(look.keyFunctional, down = state != ModState.OFF)
        v.setTextColor(look.hint)
    }

    /** Tap fires once; holding repeats with acceleration. Scrolling cancels (the ScrollView intercepts), without a vibration. */
    @Suppress("ClickableViewAccessibility") // ACTION_UP performs the click; performClick is also wired below.
    private fun attachRepeat(v: View, item: BarItem) {
        v.setOnClickListener {
            listener?.onBarPress()
            listener?.onBarKey(item)
        }
        var fired = false
        var interval = 80L
        val tick = object : Runnable {
            override fun run() {
                if (!fired) listener?.onBarPress()
                fired = true
                listener?.onBarKeyRepeat(item)
                interval = (interval * 0.85f).toLong().coerceAtLeast(25L)
                handler.postDelayed(this, interval)
            }
        }
        v.setOnTouchListener { view, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    fired = false
                    interval = 80L
                    view.isPressed = true
                    handler.postDelayed(tick, 380L)
                    true
                }
                MotionEvent.ACTION_UP -> {
                    handler.removeCallbacks(tick)
                    view.isPressed = false
                    if (!fired) view.performClick()
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    handler.removeCallbacks(tick)
                    view.isPressed = false
                    true
                }
                else -> true
            }
        }
    }

    override fun onDetachedFromWindow() {
        handler.removeCallbacksAndMessages(null)
        super.onDetachedFromWindow()
    }

    companion object {
        /** The icon an item with [BarItem.hasGlyph] is drawn with. */
        fun glyphFor(item: BarItem): KeyIcon = when {
            item.type == BarItem.TYPE_EMOJI -> KeyIcon.EMOJI
            item.type == BarItem.TYPE_CLIPBOARD -> KeyIcon.CLIPBOARD
            else -> when (item.action) {
                BarItem.ACTION_UNDO -> KeyIcon.UNDO
                BarItem.ACTION_REDO -> KeyIcon.REDO
                BarItem.ACTION_SELECT_ALL -> KeyIcon.SELECT
                BarItem.ACTION_CUT -> KeyIcon.CUT
                BarItem.ACTION_COPY -> KeyIcon.COPY
                BarItem.ACTION_PASTE -> KeyIcon.PASTE
                BarItem.ACTION_HAND_LEFT -> KeyIcon.HAND_LEFT
                BarItem.ACTION_HAND_RIGHT -> KeyIcon.HAND_RIGHT
                BarItem.ACTION_REPEAT -> KeyIcon.REPEAT
                else -> KeyIcon.SETTINGS
            }
        }

        /** What an item with an icon is called, for a screen reader: a string resource. */
        @androidx.annotation.StringRes
        fun glyphName(item: BarItem): Int = when (item.type) {
            BarItem.TYPE_EMOJI -> R.string.bar_glyph_emoji
            BarItem.TYPE_CLIPBOARD -> R.string.bar_glyph_clipboard
            else -> BarItem.ACTIONS[item.action]?.labelRes ?: R.string.bar_action_settings
        }
    }
}
