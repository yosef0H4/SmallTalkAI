package ai.smalltalk.android

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.text.SpannableString
import android.text.Spanned
import android.text.TextUtils
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView

/** Touch callbacks for one key. */
interface KeyTouch {
    fun down(key: KeyView, event: MotionEvent) {}
    fun move(key: KeyView, event: MotionEvent) {}
    fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {}
}

@SuppressLint("ViewConstructor", "AppCompatCustomView")
class KeyView(context: Context, private val palette: Palette, fill: Int, private val haptics: () -> Boolean, main: Boolean = false) : TextView(context) {
    val bevel = Bevel(context, palette, fill, main = main)
    var touch: KeyTouch? = null
    private var glyphId = 0
    private var glyphColor = 0
    private var glyph: Drawable? = null
    private var caption = ""
    private val gap = dp(10)

    /** The label is for a screen reader, and with [caption] it is written beside the icon too. */
    fun showIcon(resource: Int, label: String, color: Int = palette.ink, art: Boolean = false, caption: Boolean = false) {
        contentDescription = label
        val written = if (caption) label else ""
        if (resource == glyphId && color == glyphColor && written == this.caption) return
        glyphId = resource
        glyphColor = color
        this.caption = written
        glyph = if (art) Art(context, resource, palette) else Glyph(context, resource, color)
        setTextColor(color)
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        // What is on a key moves with it.
        if (bevel.pressed) canvas.translate(context.line.toFloat(), context.line.toFloat())
        super.onDraw(canvas)
        val icon = glyph ?: return
        paint.color = currentTextColor
        val wide = if (caption.isEmpty()) 0f else paint.measureText(caption)
        // Next to a narrow or enlarged label there is no room for the icon.
        val both = icon.intrinsicWidth + gap + wide
        val beside = caption.isNotEmpty() && both <= width - 2 * gap
        if (caption.isEmpty() || beside) {
            val x = if (beside) ((width - both) / 2).toInt() else (width - icon.intrinsicWidth) / 2
            val y = (height - icon.intrinsicHeight) / 2
            icon.setBounds(x, y, x + icon.intrinsicWidth, y + icon.intrinsicHeight)
            icon.draw(canvas)
        }
        if (caption.isNotEmpty()) canvas.drawText(caption, if (beside) (width - both) / 2 + icon.intrinsicWidth + gap else (width - wide) / 2,
            height / 2f - (paint.ascent() + paint.descent()) / 2, paint)
    }

    /** Shows a toggle key as on: pressed in and blue. */
    fun setToggled(on: Boolean) {
        isSelected = on
        toggled = on
        bevel.look = if (on) Bevel.Look.PRESSED else Bevel.Look.RAISED
        bevel.fill = if (on) palette.blue else palette.face
    }

    private var toggled = false

    init {
        background = bevel
        gravity = Gravity.CENTER
        setTextColor(palette.ink)
        typeface = Typeface.DEFAULT_BOLD
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        isHapticFeedbackEnabled = true
        accessibilityDelegate = named(android.widget.Button::class.java)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEnabled) return false
        val handler = touch ?: return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                bevel.look = Bevel.Look.PRESSED
                if (haptics()) performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                handler.down(this, event)
            }
            MotionEvent.ACTION_MOVE -> handler.move(this, event)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                bevel.look = if (toggled) Bevel.Look.PRESSED else Bevel.Look.RAISED
                handler.up(this, event, event.actionMasked == MotionEvent.ACTION_CANCEL)
                if (event.actionMasked == MotionEvent.ACTION_UP) performClick()
            }
        }
        return true
    }

    override fun performClick(): Boolean = super.performClick()
}

/** The keyboard layout: a sunken display with the voice bars and the status, above a few big keys. */
class KeyboardUi(private val context: Context, val palette: Palette, private val prefs: Prefs, private val strings: Strings) {
    private val density = context.resources.displayMetrics.density
    private fun dp(v: Float) = context.dp(v)
    private val haptics = { prefs.haptics }

    val slide = CursorSlide(context, palette)

    val root = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(palette.face)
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

    val wave = WaveView(context, palette)

    val status = TextView(context).apply {
        setTextColor(palette.ink)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
        textDirection = View.TEXT_DIRECTION_FIRST_STRONG
        gravity = Gravity.CENTER_VERTICAL or Gravity.START
    }

    /** The text of what is going on, always under the bars. A red dot means that the microphone is on. */
    fun showStatus(text: String, recording: Boolean, problem: Boolean) {
        status.setTextColor(if (problem) palette.redInk else palette.ink)
        status.typeface = if (recording) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
        status.text = if (recording) SpannableString("● $text").apply {
            setSpan(ForegroundColorSpan(if (palette.dark) palette.redInk else palette.red), 0, 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        } else text
    }

    private val tick = Tick(context, palette, maxOf(1, dp(1.2f)))

    /** A checkbox on the display, in the status line's own type, so it reads as part of it. */
    val returnAfter = TextView(context).apply {
        setTextColor(palette.ink)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        maxLines = 1
        text = strings.t("android.key.backWhenDone")
        contentDescription = strings.t("android.key.returnAfter")
        gravity = Gravity.CENTER_VERTICAL
        compoundDrawablePadding = dp(6f)
        setPadding(dp(10f), dp(8f), dp(10f), dp(8f))
        accessibilityDelegate = named(android.widget.CheckBox::class.java)
    }

    /** The box says what happens after this dictation. The line under it means that it is the default. */
    fun setReturnAfter(on: Boolean, always: Boolean) {
        returnAfter.isSelected = on
        tick.setBounds(0, 0, tick.intrinsicWidth, tick.intrinsicHeight)
        returnAfter.setCompoundDrawablesRelative(tick, null, null, null)
        returnAfter.paintFlags = returnAfter.paintFlags and Paint.UNDERLINE_TEXT_FLAG.inv() or if (always) Paint.UNDERLINE_TEXT_FLAG else 0
        returnAfter.stateDescription(strings.t(if (always) "android.status.alwaysBack" else "android.status.alwaysStay"))
    }

    private fun View.stateDescription(text: String) {
        if (android.os.Build.VERSION.SDK_INT >= 30) stateDescription = text
    }

    // The keys stay left to right; this line reads in the app's language.
    private val statusLine = LinearLayout(context).apply {
        layoutDirection = if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
    }

    /** One on each side of the display, where the thumb of that hand is. On the side in use it leads back. */
    private val sides = listOf("left", "right").map { side ->
        side to icon(R.drawable.key_full, "android.key.handFull", 1f).apply {
            touch = object : KeyTouch {
                override fun up(key: KeyView, event: MotionEvent, cancelled: Boolean) {
                    if (cancelled) return
                    prefs.hand = if (prefs.hand == side) "full" else side
                    arrange()
                }
            }
        }
    }

    private fun showSides() {
        for ((side, key) in sides) when {
            prefs.hand == side -> key.showIcon(R.drawable.key_full, strings.t("android.key.handFull"))
            side == "left" -> key.showIcon(R.drawable.key_hand_left, strings.t("android.key.handLeft"))
            else -> key.showIcon(R.drawable.key_hand_right, strings.t("android.key.handRight"))
        }
    }

    private val display = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = Bevel(context, palette, palette.field, Bevel.Look.SUNKEN)
        setPadding(0, dp(8f), 0, context.line)
        addView(wave, LinearLayout.LayoutParams(-1, dp(24f)).apply { setMargins(dp(10f), 0, dp(10f), 0) })
        addView(statusLine, LinearLayout.LayoutParams(-1, 0, 1f))
    }

    private fun key(label: String, weight: Float, fill: Int = palette.face, main: Boolean = false): KeyView =
        KeyView(context, palette, fill, haptics, main).apply {
            text = label
            layoutParams = LinearLayout.LayoutParams(0, -1, weight).apply { setMargins(dp(2f), dp(2f), dp(2f), dp(2f)) }
        }

    private val keys = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
    private val body = LinearLayout(context)

    private fun row(height: Float, keys: List<Pair<View, Float>>) = LinearLayout(context).apply {
        for ((key, weight) in keys) {
            (key.parent as? ViewGroup)?.removeView(key)
            (key.layoutParams as LinearLayout.LayoutParams).weight = weight
            addView(key)
        }
        this@KeyboardUi.keys.addView(this, LinearLayout.LayoutParams(-1, dp(height)))
    }

    /** Puts everything that is pressed where the hand is. The display only shows things, so it stays. */
    private fun arrange() {
        val hand = prefs.hand
        val left = hand == "left"
        keys.removeAllViews()
        body.removeAllViews()
        statusLine.removeAllViews()
        val full = hand == "full"
        showSides()
        if (full) {
            row(48f, listOf(copy, cut, paste, selectAll, undo, redo, settings).map { it to 1f })
            row(62f, listOf(shift to 1f, again to 1f, talk to 4f, delete to 1f))
            row(54f, listOf(back to 1f, language to 1f, space to 4f, enter to 1f))
            body.addView(keys, LinearLayout.LayoutParams(0, -2, 1f))
        } else {
            // Seven columns beside each other would be too narrow for a thumb, which needs about 9 mm.
            // So there are five, and what is needed most is on the side of the thumb.
            fun side(height: Float, vararg keys: Pair<View, Float>) = row(height, if (left) keys.reversed() else keys.toList())
            side(48f, settings to 1f, selectAll to 1f, copy to 1f, cut to 1f, paste to 1f)
            if (left) side(48f, language to 1f, redo to 1f, undo to 1f, delete to 2f)
            else side(48f, language to 1f, undo to 1f, redo to 1f, delete to 2f)
            side(62f, again to 1f, talk to 3f, shift to 1f)
            side(54f, space to 3f, back to 1f, enter to 1f)
            val wide = LinearLayout.LayoutParams(minOf(dp(330f), (context.resources.displayMetrics.widthPixels * 0.8f).toInt()), -2)
            body.gravity = if (left) Gravity.LEFT else Gravity.RIGHT
            body.addView(keys, wide)
        }
        // The box on the display is pressed too.
        val line = listOf(status to LinearLayout.LayoutParams(0, -1, 1f).apply { marginStart = dp(10f); marginEnd = dp(if (left != strings.arabic && !full) 10f else 0f) },
            returnAfter to LinearLayout.LayoutParams(-2, -1))
        val boxFirst = !full && left != strings.arabic
        for ((view, params) in if (boxFirst) line.reversed() else line) statusLine.addView(view, params)
    }

    // Keys with arrows look alike, so delete, the other keyboard and Enter have their own colors.
    private fun icon(resource: Int, label: String, weight: Float, color: Int = palette.ink, fill: Int = palette.face) =
        key("", weight, fill).apply { showIcon(resource, strings.t(label), color) }

    val copy = icon(R.drawable.key_copy, "android.key.copy", 1f)
    val cut = icon(R.drawable.key_cut, "android.key.cut", 1f)
    val paste = icon(R.drawable.key_paste, "android.key.paste", 1f)
    val selectAll = icon(R.drawable.key_select, "android.key.selectAll", 1f)
    val undo = icon(R.drawable.key_undo, "android.key.undo", 1f)
    val redo = icon(R.drawable.key_redo, "android.key.redo", 1f)
    val settings = icon(R.drawable.key_settings, "android.key.settings", 1f)

    val shift = icon(R.drawable.key_shift, "android.key.shift", 1f)
    /** Stops a dictation while there is one, and otherwise types the last one again. */
    val again = icon(R.drawable.key_repeat, "android.key.repeat", 1f)
    // The seven columns of the row above.
    val talk = key("", 4f, main = true)
    val delete = icon(R.drawable.key_delete, "android.key.delete", 1f, palette.redInk)

    val back = icon(R.drawable.key_back, "android.key.previousKeyboard", 0.9f, palette.heading)
    val language = key("EN", 0.9f)
    val space = icon(R.drawable.key_space, "android.key.space", 3.4f)
    val enter = icon(R.drawable.key_enter, "android.key.enter", 1.1f, palette.onThumb, palette.thumb)

    init {
        val top = LinearLayout(context)
        for (view in listOf(sides[0].second, display, sides[1].second)) top.addView(view, (if (view === display) LinearLayout.LayoutParams(0, -1, 1f)
            else LinearLayout.LayoutParams(dp(48f), -1)).apply { setMargins(dp(2f), 0, dp(2f), 0) })
        root.addView(top, LinearLayout.LayoutParams(-1, dp(88f)).apply { bottomMargin = dp(4f) })
        root.addView(body, LinearLayout.LayoutParams(-1, -2))
        arrange()
        root.overlay.add(slide)
    }

    /** While the display holds the text of a slide, the finger has the row of the Space key. */
    fun placeSlide() {
        val at = IntArray(2).also(space::getLocationInWindow)
        val origin = IntArray(2).also(root::getLocationInWindow)
        slide.setBounds(0, 0, root.width, root.height)
        val top = (at[1] - origin[1]).toFloat()
        slide.stand(top, top + space.height)
    }

    fun setAgain(cancels: Boolean, available: Boolean) {
        if (cancels) again.showIcon(R.drawable.key_close, strings.t("android.key.cancel"), palette.onBlue)
        else again.showIcon(R.drawable.key_repeat, strings.t("android.key.repeat"), if (available) palette.ink else palette.off)
        again.bevel.fill = if (cancels) palette.red else palette.face
    }

    fun setTalking(active: Boolean, hint: String, usable: Boolean) {
        if (active) talk.showIcon(R.drawable.key_stop, hint, palette.onBlue, caption = true)
        else talk.showIcon(R.drawable.art_mic, hint, if (usable) palette.ink else palette.off, art = true, caption = true)
        talk.setToggled(active)
    }
}
