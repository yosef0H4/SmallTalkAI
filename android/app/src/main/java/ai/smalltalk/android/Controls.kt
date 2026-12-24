package ai.smalltalk.android

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/** Touch targets are never smaller than this, in dp. */
const val TOUCH = 48

/** The controls of the small dictation window, in the look of the Settings window. */
class Ui(val context: Context, val palette: Palette, val strings: Strings) {
    fun dp(value: Int) = context.dp(value)
    fun t(key: String, vararg args: Pair<String, Any>) = strings.t(key, *args)

    fun text(text: CharSequence, size: Float = 16f, color: Int = palette.ink, bold: Boolean = false) = TextView(context).apply {
        this.text = text
        setTextColor(color)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
        typeface = if (bold) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
        textAlignment = View.TEXT_ALIGNMENT_VIEW_START
        // The app's language can be another one than the phone's.
        textDirection = if (strings.arabic) View.TEXT_DIRECTION_RTL else View.TEXT_DIRECTION_LTR
    }

    /** Set on each control with uneven sides: one that is made before it is in the window can keep those of the phone's language. */
    private val direction = if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR

    fun button(label: String, icon: Int = 0, main: Boolean = false, press: () -> Unit) = PushButton(context, palette, icon, main).apply {
        layoutDirection = direction
        text = label
        setOnClickListener { press() }
    }
}

fun named(kind: Class<*>) = object : View.AccessibilityDelegate() {
    override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(host, info)
        info.className = kind.name
    }
}

@SuppressLint("ViewConstructor", "AppCompatCustomView")
class PushButton(context: Context, private val palette: Palette, icon: Int = 0, main: Boolean = false) : Button(context) {
    private val resource = icon
    private val bevel = Bevel(context, palette, follows = true, main = main)
    private var glyph = if (icon == 0) null else Glyph(context, icon, palette.ink, 20)
    private val gap = dp(8)

    init {
        background = bevel
        stateListAnimator = null
        isAllCaps = false
        letterSpacing = 0f
        typeface = Typeface.DEFAULT
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        setTextColor(palette.ink)
        minHeight = dp(TOUCH)
        minimumHeight = dp(TOUCH)
        minWidth = dp(72)
        minimumWidth = dp(72)
        setPaddingRelative(dp(14) + (glyph?.let { it.intrinsicWidth + gap } ?: 0), dp(8), dp(14), dp(8))
    }

    override fun setEnabled(enabled: Boolean) {
        super.setEnabled(enabled)
        setTextColor(if (enabled) palette.ink else palette.off)
        if (resource != 0) glyph = Glyph(context, resource, if (enabled) palette.ink else palette.off, 20)
        // The light edge that makes an unusable label look carved in.
        if (enabled) setShadowLayer(0f, 0f, 0f, 0) else setShadowLayer(0.01f, context.line.toFloat(), context.line.toFloat(), if (palette.dark) palette.sh else palette.hi)
    }

    override fun onDraw(canvas: Canvas) {
        if (bevel.pressed) canvas.translate(context.line.toFloat(), context.line.toFloat())
        super.onDraw(canvas)
        val icon = glyph ?: return
        val lines = layout ?: return
        val rtl = layoutDirection == LAYOUT_DIRECTION_RTL
        val x = if (rtl) totalPaddingLeft + (0 until lines.lineCount).maxOf(lines::getLineRight) + gap
            else totalPaddingLeft + (0 until lines.lineCount).minOf(lines::getLineLeft) - gap - icon.intrinsicWidth
        val y = (height - icon.intrinsicHeight) / 2
        icon.setBounds(x.toInt(), y, x.toInt() + icon.intrinsicWidth, y + icon.intrinsicHeight)
        icon.draw(canvas)
    }
}

/** The box of a checkbox. [point] is an eleventh of its inside, in pixels. */
class Tick(context: Context, private val palette: Palette, private val point: Int) : Flat() {
    private val unit = context.line
    private val edges = Edges(palette, unit)
    private val side = point * 11 + 4 * unit
    private val mark = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        strokeWidth = point * 1.7f
        strokeCap = Paint.Cap.SQUARE
    }
    var on = false
        set(value) { field = value; invalidateSelf() }
    private var usable = true
    private var held = false
    override fun isStateful() = true
    override fun onStateChange(state: IntArray): Boolean {
        on = android.R.attr.state_checked in state || android.R.attr.state_selected in state
        usable = android.R.attr.state_enabled in state
        held = android.R.attr.state_pressed in state
        return true
    }
    override fun getIntrinsicWidth() = side
    override fun getIntrinsicHeight() = side
    override fun draw(canvas: Canvas) {
        val x = bounds.left
        val y = bounds.top + (bounds.height() - side) / 2
        edges.sunken(canvas, x, y, x + side, y + side, if (usable && !held) palette.field else palette.face)
        if (!on) return
        mark.color = if (usable) palette.ink else palette.off
        val at = { across: Float, down: Float -> (x + 2 * unit + across * point) to (y + 2 * unit + down * point) }
        val (a, b, c) = Triple(at(2f, 5.4f), at(4.4f, 7.8f), at(9f, 3.2f))
        canvas.drawLines(floatArrayOf(a.first, a.second, b.first, b.second, b.first, b.second, c.first, c.second), mark)
    }
}

/** The blue bar on top of a window, with room for buttons at its end. */
@SuppressLint("ViewConstructor")
class TitleBar(private val ui: Ui, title: String) : LinearLayout(ui.context) {
    val name = ui.text(title, 18f, ui.palette.onBlue, bold = true).apply {
        maxLines = 1
        ellipsize = android.text.TextUtils.TruncateAt.END
        if (android.os.Build.VERSION.SDK_INT >= 28) isAccessibilityHeading = true
    }

    init {
        gravity = Gravity.CENTER_VERTICAL
        setBackgroundColor(ui.palette.blue)
        minimumHeight = dp(TOUCH)
        setPaddingRelative(dp(10), 0, dp(2), 0)
        addView(name, LayoutParams(0, -2, 1f))
    }

    fun icon(drawable: android.graphics.drawable.Drawable) = addView(ImageView(context).apply {
        setImageDrawable(drawable)
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }, 0, LayoutParams(dp(28), dp(28)).apply { marginEnd = dp(8) })

    /** The raised part is smaller than what the finger can hit. */
    fun button(icon: Int, label: String, press: () -> Unit) = ImageView(context).apply {
        setImageDrawable(Glyph(context, icon, ui.palette.ink, 16))
        scaleType = ImageView.ScaleType.CENTER
        background = android.graphics.drawable.InsetDrawable(Bevel(context, ui.palette, follows = true), dp(6))
        contentDescription = label
        isFocusable = true
        accessibilityDelegate = named(Button::class.java)
        setOnClickListener { press() }
        this@TitleBar.addView(this, LayoutParams(dp(TOUCH), dp(TOUCH)))
    }
}

/** What the microphone hears and what the app is doing with it, always both. */
@SuppressLint("ViewConstructor")
class VoiceBox(ui: Ui) : LinearLayout(ui.context) {
    val wave = WaveView(context, ui.palette)
    val status = ui.text("", 16f, bold = true).apply {
        gravity = Gravity.CENTER
        textAlignment = TEXT_ALIGNMENT_CENTER
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
    }

    init {
        orientation = VERTICAL
        background = Bevel(context, ui.palette, ui.palette.field, Bevel.Look.SUNKEN)
        setPadding(dp(12), dp(12), dp(12), dp(10))
        addView(wave, LayoutParams(-1, dp(28)))
        addView(status, LayoutParams(-1, -2).apply { topMargin = dp(8) })
    }
}
