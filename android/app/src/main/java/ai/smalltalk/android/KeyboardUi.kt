package ai.smalltalk.android

import android.annotation.SuppressLint
import android.content.Context
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView

/** Touch callbacks for one key. */
interface KeyTouch {
    fun down(key: KeyView, event: MotionEvent) {}
    fun move(key: KeyView, event: MotionEvent) {}
    fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {}
}

@SuppressLint("ViewConstructor")
class KeyView(context: Context, private val palette: Palette, fill: Int, unit: Float, private val haptics: () -> Boolean) : TextView(context) {
    val bevel = Bevel(palette, fill, unit)
    var touch: KeyTouch? = null
    private var glyphId = 0
    private var glyphColor = 0
    private var glyph: android.graphics.drawable.Drawable? = null

    fun showIcon(resource: Int, label: String, color: Int = palette.ink) {
        contentDescription = label
        if (resource == glyphId && color == glyphColor) return
        glyphId = resource
        glyphColor = color
        glyph = context.getDrawable(resource)?.mutate()?.apply { setTint(color) }
        invalidate()
    }

    override fun onDraw(canvas: android.graphics.Canvas) {
        super.onDraw(canvas)
        glyph?.let { icon ->
            val x = (width - icon.intrinsicWidth) / 2
            val y = (height - icon.intrinsicHeight) / 2
            icon.setBounds(x, y, x + icon.intrinsicWidth, y + icon.intrinsicHeight)
            icon.draw(canvas)
        }
    }

    /** Shows a toggle key as on: pressed in and tinted. */
    fun setToggled(on: Boolean) {
        isSelected = on
        toggled = on
        bevel.sunken = on
        setTextColor(if (on) palette.accent else palette.ink)
        bevel.fill(if (on) blend(palette.raised, palette.accent) else palette.raised)
    }

    private var toggled = false

    private fun blend(base: Int, tint: Int): Int {
        fun mix(shift: Int) = ((base shr shift and 255) * 3 + (tint shr shift and 255)) / 4 shl shift
        return (255 shl 24) or mix(16) or mix(8) or mix(0)
    }

    init {
        background = bevel
        gravity = Gravity.CENTER
        setTextColor(palette.ink)
        typeface = Fonts.ui
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        isHapticFeedbackEnabled = true
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEnabled) return false
        val handler = touch ?: return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                bevel.sunken = true
                if (haptics()) performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                handler.down(this, event)
            }
            MotionEvent.ACTION_MOVE -> handler.move(this, event)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                bevel.sunken = toggled
                handler.up(this, event, event.actionMasked == MotionEvent.ACTION_CANCEL)
                if (event.actionMasked == MotionEvent.ACTION_UP) performClick()
            }
        }
        return true
    }

    override fun performClick(): Boolean = super.performClick()
}

/** The keyboard layout: an LCD-style display (waveform + status) above a few big keys. */
class KeyboardUi(private val context: Context, val palette: Palette, prefs: Prefs, private val strings: Strings) {
    private val density = context.resources.displayMetrics.density
    private fun dp(v: Float) = (v * density).toInt()
    private val unit = maxOf(1f, density.coerceAtMost(3f) * 0.75f)
    private val haptics = { prefs.haptics }

    val root = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(palette.paper)
        // Android draws its hide and switch-keyboard buttons over the bottom 48 dp of the
        // keyboard window, even when gesture navigation reports a smaller inset.
        val bottomClearance = dp(64f)
        setPadding(dp(4f), dp(4f), dp(4f), bottomClearance)
        layoutDirection = View.LAYOUT_DIRECTION_LTR
        // Keep the bottom row clear of the gesture bar / navigation buttons.
        setOnApplyWindowInsetsListener { view, insets ->
            val bottom = if (android.os.Build.VERSION.SDK_INT >= 30) {
                insets.getInsets(android.view.WindowInsets.Type.navigationBars()).bottom
            } else {
                @Suppress("DEPRECATION")
                insets.stableInsetBottom
            }
            view.setPadding(view.paddingLeft, view.paddingTop, view.paddingRight, maxOf(bottomClearance, dp(16f) + bottom))
            insets
        }
    }

    val wave = TextView(context).apply {
        typeface = Fonts.mono(context)
        setTextColor(palette.screenInk)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
        maxLines = 1
        gravity = Gravity.CENTER
        includeFontPadding = false
    }

    /** The most bars that fit, up to 32, so narrow phones and large fonts stay centered. */
    val waveBars get() = if (wave.width == 0) 20
        else (wave.width / wave.paint.measureText("\u2584")).toInt().coerceIn(2, 32) / 2 * 2

    val status = TextView(context).apply {
        typeface = Fonts.mono(context)
        setTextColor(palette.screenInk)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
        textDirection = View.TEXT_DIRECTION_LOCALE
        gravity = Gravity.CENTER_VERTICAL or Gravity.START
    }

    /** A checkbox on the display, in the status line's own type, so it reads as part of it. */
    val returnAfter = TextView(context).apply {
        typeface = Fonts.mono(context)
        setTextColor(palette.screenInk)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        maxLines = 1
        text = strings.t("android.key.backWhenDone")
        contentDescription = strings.t("android.key.returnAfter")
        gravity = Gravity.CENTER_VERTICAL
        compoundDrawablePadding = dp(6f)
        setPadding(dp(10f), 0, dp(10f), 0)
    }

    fun setReturnAfter(on: Boolean) {
        returnAfter.isSelected = on
        val box = context.getDrawable(if (on) R.drawable.key_checked else R.drawable.key_unchecked)?.mutate() ?: return
        box.setTint(palette.screenInk)
        box.setBounds(0, 0, dp(15f), dp(15f))
        returnAfter.setCompoundDrawablesRelative(box, null, null, null)
    }

    private val display = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = Bevel(palette, palette.screen, unit).apply { sunken = true }
        setPadding(0, dp(6f), 0, 0)
        addView(wave, LinearLayout.LayoutParams(-1, dp(26f)).apply { setMargins(dp(10f), 0, dp(10f), 0) })
        addView(LinearLayout(context).apply {
            // The keys stay left to right; this line reads in the app's language.
            layoutDirection = if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
            addView(status, LinearLayout.LayoutParams(0, -1, 1f).apply { marginStart = dp(10f) })
            addView(returnAfter, LinearLayout.LayoutParams(-2, -1))
        }, LinearLayout.LayoutParams(-1, 0, 1f))
    }

    private fun key(label: String, weight: Float, fill: Int = palette.raised, size: Float = 15f): KeyView =
        KeyView(context, palette, fill, unit, haptics).apply {
            text = label
            setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
            layoutParams = LinearLayout.LayoutParams(0, -1, weight).apply { setMargins(dp(2f), dp(2f), dp(2f), dp(2f)) }
        }

    private fun row(height: Float, vararg keys: View) = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        keys.forEach { addView(it) }
        root.addView(this, LinearLayout.LayoutParams(-1, dp(height)))
    }

    private fun icon(resource: Int, label: String, weight: Float) =
        key("", weight).apply { showIcon(resource, strings.t(label)) }

    val copy = icon(R.drawable.key_copy, "android.key.copy", 1f)
    val cut = icon(R.drawable.key_cut, "android.key.cut", 1f)
    val paste = icon(R.drawable.key_paste, "android.key.paste", 1f)
    val selectAll = icon(R.drawable.key_select, "android.key.selectAll", 1f)
    val undo = icon(R.drawable.key_undo, "android.key.undo", 1f)
    val redo = icon(R.drawable.key_redo, "android.key.redo", 1f)
    val settings = icon(R.drawable.key_settings, "android.key.settings", 1f)

    val shift = icon(R.drawable.key_shift, "android.key.shift", 1f)
    val talk = key("", 4f, fill = palette.titleBar)
    val delete = icon(R.drawable.key_delete, "android.key.delete", 1f)

    val back = icon(R.drawable.key_back, "android.key.previousKeyboard", 0.9f)
    val language = key("EN", 0.9f)
    val space = icon(R.drawable.key_space, "android.key.space", 3.4f)
    val enter = icon(R.drawable.key_enter, "android.key.enter", 1.1f)

    init {
        root.addView(display, LinearLayout.LayoutParams(-1, dp(76f)).apply { setMargins(dp(2f), 0, dp(2f), dp(4f)) })
        row(44f, copy, cut, paste, selectAll, undo, redo, settings)
        row(62f, shift, talk, delete)
        row(52f, back, language, space, enter)
    }

    fun setTalking(active: Boolean, hint: String) {
        talk.showIcon(if (active) R.drawable.key_stop else R.drawable.key_record, hint, palette.titleInk)
        talk.bevel.sunken = active
        talk.setTextColor(palette.titleInk)
    }
}
