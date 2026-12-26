package dev.shebang.devboard.view

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.LayerDrawable
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.annotation.StringRes
import dev.shebang.devboard.R

/** What every page that stands in place of the keyboard (emoji, what was copied) can do. */
interface PanelListener {
    /** [first]: the press itself, not a repeat while held. */
    fun onPanelBackspace(first: Boolean)
    fun onPanelClose()
}

/** The top of such a page: the search, which brings the keys, and the way back to typing. */
@SuppressLint("ViewConstructor")
class PanelHead(context: Context, @StringRes search: Int, onSearch: () -> Unit, onClose: () -> Unit) : LinearLayout(context) {
    private val density = resources.displayMetrics.density
    private fun dp(v: Int) = (v * density).toInt()
    private val find = TextView(context).apply {
        text = context.getString(search)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(42), 0, dp(10), 0)
        setOnClickListener { onSearch() }
    }
    private val close = View(context).apply {
        contentDescription = context.getString(R.string.panel_back)
        setOnClickListener { onClose() }
    }

    init {
        fun add(v: View, width: Int, weight: Float) =
            addView(v, LayoutParams(width, LayoutParams.MATCH_PARENT, weight).apply { setMargins(dp(2), dp(3), dp(2), dp(3)) })
        add(find, 0, 1f)
        add(close, dp(44), 0f)
        layoutParams = LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(HEIGHT_DP))
    }

    fun setTheme(t: KeyboardTheme) {
        find.background = LayerDrawable(arrayOf(KeycapDrawable(t, t.field, down = true), IconDrawable(KeyIcon.SEARCH, t.keyTextSecondary, 20 * density, 22 * density)))
        find.setTextColor(t.keyTextSecondary)
        close.background = LayerDrawable(arrayOf(t.button(), IconDrawable(KeyIcon.CLOSE, t.keyText, 20 * density)))
    }

    companion object {
        const val HEIGHT_DP = 48
    }
}

private const val REPEAT_DELAY_MS = 400L
private const val REPEAT_MS = 60L

/** [onTap] is called for a press, then again and again while it is held. */
@SuppressLint("ClickableViewAccessibility")
internal fun repeatWhileHeld(v: View, onTap: (Boolean) -> Unit) {
    val handler = Handler(Looper.getMainLooper())
    val tick = object : Runnable {
        override fun run() {
            onTap(false)
            handler.postDelayed(this, REPEAT_MS)
        }
    }
    // A touch acts on the way down and repeats while held; a click that comes without a touch (from
    // TalkBack or another accessibility service) acts once.
    var touched = false
    v.setOnClickListener { if (touched) touched = false else onTap(true) }
    v.setOnTouchListener { view, e ->
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                view.isPressed = true
                onTap(true)
                handler.postDelayed(tick, REPEAT_DELAY_MS)
            }
            MotionEvent.ACTION_UP -> {
                view.isPressed = false
                handler.removeCallbacks(tick)
                touched = true
                view.performClick()
            }
            MotionEvent.ACTION_CANCEL -> {
                view.isPressed = false
                handler.removeCallbacks(tick)
            }
        }
        true
    }
}
