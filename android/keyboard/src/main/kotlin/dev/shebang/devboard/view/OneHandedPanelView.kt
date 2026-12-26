package dev.shebang.devboard.view

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.LayerDrawable
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.LinearLayout
import dev.shebang.devboard.R
import kotlin.math.abs

/**
 * The strip beside the keys in one-handed mode: a key that moves the keys to the other side, one that gives them the
 * whole width, and one that is dragged to size them. All are tall, so they are easy to reach.
 */
class OneHandedPanelView(context: Context) : LinearLayout(context) {
    interface Listener {
        fun onSwitchSide()
        fun onFullWidth()
        /** The keys should be [dx] pixels wider than when the drag began. */
        fun onResize(dx: Float)
        /** The drag ended. */
        fun onResized()
        /** Pressed without dragging: the next of a few sizes. */
        fun onNextSize()
    }

    var listener: Listener? = null
    private val density = resources.displayMetrics.density
    private val switchSide = button { listener?.onSwitchSide() }
    private val fullWidth = button { listener?.onFullWidth() }
    private val size = button { listener?.onNextSize() }
    private var theme: KeyboardTheme? = null
    private var keysOnLeft = false

    init {
        orientation = VERTICAL
        gravity = Gravity.CENTER
        val across = (2 * density).toInt()
        val down = (3 * density).toInt()
        for (v in listOf(switchSide, fullWidth, size)) addView(v, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f).apply { setMargins(across, down, across, down) })
        fullWidth.contentDescription = context.getString(R.string.one_handed_full_width)
        size.contentDescription = context.getString(R.string.one_handed_size)
        dragToSize()
    }

    private fun button(onClick: () -> Unit) = View(context).apply {
        isClickable = true
        isFocusable = false
        setOnClickListener { onClick() }
    }

    @SuppressLint("ClickableViewAccessibility") // A press without a drag performs the click.
    private fun dragToSize() {
        val slop = ViewConfiguration.get(context).scaledTouchSlop
        var from = 0f
        var dragging = false
        size.setOnTouchListener { v, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    // The key moves with the edge, so the finger is followed on the screen.
                    from = e.rawX
                    dragging = false
                    v.isPressed = true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = e.rawX - from
                    if (abs(dx) > slop) dragging = true
                    if (dragging) listener?.onResize(if (keysOnLeft) dx else -dx)
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    v.isPressed = false
                    if (dragging) listener?.onResized() else if (e.actionMasked == MotionEvent.ACTION_UP) v.performClick()
                }
            }
            true
        }
    }

    fun setTheme(t: KeyboardTheme) {
        theme = t
        setBackgroundColor(t.background)
        style()
    }

    /** Which side the keys are on: the first key moves them to the other one. */
    fun setKeysOnLeft(left: Boolean) {
        keysOnLeft = left
        style()
    }

    private fun style() {
        val t = theme ?: return
        val side = 22 * density
        fun look(icon: KeyIcon) = LayerDrawable(arrayOf(t.button(), IconDrawable(icon, t.keyText, side)))
        switchSide.background = look(if (keysOnLeft) KeyIcon.HAND_RIGHT else KeyIcon.HAND_LEFT)
        switchSide.contentDescription = context.getString(if (keysOnLeft) R.string.one_handed_move_right else R.string.one_handed_move_left)
        fullWidth.background = look(KeyIcon.FULL)
        size.background = look(KeyIcon.SIZE)
    }
}
