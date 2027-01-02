package ai.smalltalk.android

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.abs

/**
 * The talk key of the full keyboard. It is also the display: while someone talks, their voice and the state stand on
 * the key itself, so that no other key has to go away and the text can be edited meanwhile.
 */
@SuppressLint("ViewConstructor")
class TalkBar(context: Context, private val palette: Palette, private val haptics: () -> Boolean) : LinearLayout(context) {
    /** What stands on the key. [text] is short, or null for the voice. [spoken] is for a screen reader. */
    data class Face(
        val icon: Int, val text: String?, val spoken: String, val iconColor: Int, val ink: Int, val fill: Int,
        val sunken: Boolean = false, val small: Boolean = false, val loaded: Boolean = false,
    )

    /**
     * A tap, however long. Until the finger is up it may still be a swipe that scrolls the row, so the key neither looks
     * pressed nor vibrates before that.
     */
    var onTap: (() -> Unit)? = null
    private val bevel = Bevel(context, palette, palette.lt)
    private val icon = View(context)
    private val words = TextView(context)
    val wave = WaveView(context, palette, 48)
    private var face: Face? = null
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private var startX = 0f
    private var startY = 0f
    private var tap = false

    init {
        background = bevel
        gravity = Gravity.CENTER
        layoutDirection = LAYOUT_DIRECTION_LTR
        isBaselineAligned = false
        setPadding(dp(17), dp(5), dp(12), dp(5))
        addView(icon, LayoutParams(dp(22), dp(22)))
        addView(wave, LayoutParams(0, LayoutParams.MATCH_PARENT, 1f).apply { marginStart = dp(8) })
        words.apply {
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.CENTER_VERTICAL
            textDirection = View.TEXT_DIRECTION_LOCALE
            includeFontPadding = false
        }
        addView(words, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply { marginStart = dp(8) })
        accessibilityDelegate = named(android.widget.Button::class.java)
    }

    fun show(next: Face) {
        if (next == face) return
        face = next
        bevel.fill = next.fill
        bevel.look = if (next.sunken) Bevel.Look.SUNKEN else Bevel.Look.RAISED
        val glyph = Glyph(context, next.icon, next.iconColor, 22)
        icon.background = if (next.loaded) LoadedGlyph(glyph, palette.loaded, next.fill) else glyph
        wave.visibility = if (next.text == null) View.VISIBLE else View.GONE
        words.visibility = if (next.text == null) View.GONE else View.VISIBLE
        words.text = next.text
        words.setTextColor(next.ink)
        words.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (next.small) 12f else 16f)
        words.typeface = if (next.small) android.graphics.Typeface.DEFAULT else android.graphics.Typeface.DEFAULT_BOLD
        contentDescription = next.spoken
    }

    override fun onInterceptTouchEvent(event: MotionEvent) = true

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                startX = event.x
                startY = event.y
                tap = true
            }
            MotionEvent.ACTION_MOVE ->
                if (abs(event.x - startX) > slop || abs(event.y - startY) > slop) tap = false
            MotionEvent.ACTION_CANCEL -> tap = false
            MotionEvent.ACTION_UP -> if (tap) {
                tap = false
                if (haptics()) performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                performClick()
            }
        }
        return true
    }

    override fun performClick(): Boolean {
        onTap?.invoke()
        return true
    }
}
