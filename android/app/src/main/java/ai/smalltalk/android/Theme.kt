package ai.smalltalk.android

import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.Drawable
import android.view.View

/** The colors of the desktop's windows, light and dark. There is one blue, for titles, sliders, voice bars and whatever is selected. */
data class Palette(
    val dark: Boolean, val face: Int, val hi: Int, val lt: Int, val sh: Int, val dk: Int,
    val field: Int, val ink: Int, val off: Int, val blue: Int, val thumb: Int,
    val tip: Int, val tipEdge: Int,
    /** Bad news as text. The red of the icons is too light to read. */
    val redInk: Int,
) {
    /** Text and icons on blue or red. */
    val onBlue get() = 0xFFFFFDF6.toInt()
    /** On the light blue of a slider's handle and of Enter. */
    val onThumb get() = 0xFF17161F.toInt()
    /** Behind a key that throws something away. */
    val red get() = 0xFFB8444E.toInt()
    /** Headings, and marks that belong to the text. */
    val heading get() = if (dark) thumb else blue

    companion object {
        private fun c(hex: Long) = (0xFF000000 or hex).toInt()
        val light = Palette(false, face = c(0xDAD6D0), hi = c(0xFFFEFA), lt = c(0xE9E6E1), sh = c(0x8E8A8C), dk = c(0x1D1C26),
            field = c(0xFFFDF6), ink = c(0x17161F), off = c(0x807C82), blue = c(0x22508A), thumb = c(0xB4C9E4),
            tip = c(0xFFF1BF), tipEdge = c(0x1D1C26), redInk = c(0x9E343E))
        val dark = Palette(true, face = c(0x383746), hi = c(0x6D6B80), lt = c(0x494859), sh = c(0x242330), dk = c(0x101018),
            field = c(0x1F1E2A), ink = c(0xF7F3EA), off = c(0x8E8B9A), blue = c(0x3B7AB8), thumb = c(0xA9C6E6),
            tip = c(0x383746), tipEdge = c(0x6D6B80), redInk = c(0xF0A0A6))

        fun of(context: Context, prefs: Prefs): Palette = when (prefs.theme) {
            "light" -> light
            "dark" -> dark
            else -> if (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES) dark else light
        }
    }
}

fun Context.dp(value: Float) = Math.round(value * resources.displayMetrics.density)
fun Context.dp(value: Int) = dp(value.toFloat())
fun View.dp(value: Int) = context.dp(value.toFloat())

/** The thickness of one line of a bevel, in whole pixels, so that it stays sharp. */
val Context.line get() = maxOf(1, Math.round(resources.displayMetrics.density * 0.75f))

/** Draws one-line and two-line edges on whole pixels. */
class Edges(private val p: Palette, private val unit: Int) {
    private val paint = Paint()

    fun fill(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, color: Int) {
        paint.color = color
        canvas.drawRect(l.toFloat(), t.toFloat(), r.toFloat(), b.toFloat(), paint)
    }

    /** One line: [light] above and at the left, [shade] below and at the right. */
    fun edge(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, light: Int, shade: Int) {
        fill(canvas, l, t, r, t + unit, light)
        fill(canvas, l, t, l + unit, b, light)
        fill(canvas, l, b - unit, r, b, shade)
        fill(canvas, r - unit, t, r, b, shade)
    }

    private fun both(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, fill: Int, light: Int, shade: Int, inLight: Int, inShade: Int) {
        fill(canvas, l, t, r, b, fill)
        edge(canvas, l, t, r, b, light, shade)
        edge(canvas, l + unit, t + unit, r - unit, b - unit, inLight, inShade)
    }

    fun raised(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, fill: Int = p.face) = both(canvas, l, t, r, b, fill, p.hi, p.dk, p.lt, p.sh)
    fun pressed(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, fill: Int = p.face) = both(canvas, l, t, r, b, fill, p.dk, p.hi, p.sh, p.lt)
    fun sunken(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, fill: Int = p.field) = both(canvas, l, t, r, b, fill, p.sh, p.hi, p.dk, p.lt)

    /** The dots around what has the focus. */
    fun dots(canvas: Canvas, l: Int, t: Int, r: Int, b: Int, color: Int) {
        paint.color = color
        var x = l
        while (x < r) {
            canvas.drawRect(x.toFloat(), t.toFloat(), (x + unit).toFloat(), (t + unit).toFloat(), paint)
            canvas.drawRect(x.toFloat(), (b - unit).toFloat(), (x + unit).toFloat(), b.toFloat(), paint)
            x += 2 * unit
        }
        var y = t
        while (y < b) {
            canvas.drawRect(l.toFloat(), y.toFloat(), (l + unit).toFloat(), (y + unit).toFloat(), paint)
            canvas.drawRect((r - unit).toFloat(), y.toFloat(), r.toFloat(), (y + unit).toFloat(), paint)
            y += 2 * unit
        }
    }

    /** A small picture out of whole pixels, [size] of them for each point. */
    fun pixels(canvas: Canvas, rows: Array<String>, x: Int, y: Int, size: Int, color: Int) {
        for ((down, row) in rows.withIndex()) for ((across, point) in row.withIndex()) if (point == '#')
            fill(canvas, x + across * size, y + down * size, x + (across + 1) * size, y + (down + 1) * size, color)
    }

    companion object {
        val TICK = arrayOf("........#", ".......##", "#.....###", "##...###.", "###.###..", ".#####...", "..###....", "...#.....")
        val DOWN = arrayOf("#######", ".#####.", "..###..", "...#...")
    }
}

abstract class Flat : Drawable() {
    override fun setAlpha(alpha: Int) {}
    override fun setColorFilter(colorFilter: ColorFilter?) {}
    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.TRANSLUCENT
}

/** The look of a surface: raised, pressed in, or a sunken field. With [follows], it goes in while its view is pressed. */
class Bevel(context: Context, private val p: Palette, fill: Int = p.face, look: Look = Look.RAISED,
        private val follows: Boolean = false, private val main: Boolean = false) : Flat() {
    enum class Look { RAISED, PRESSED, SUNKEN }

    private val unit = context.line
    private val edges = Edges(p, unit)
    var fill = fill
        set(value) { if (field != value) { field = value; invalidateSelf() } }
    var look = look
        set(value) { if (field != value) { field = value; invalidateSelf() } }
    private var held = false
    private var focused = false
    val pressed get() = held || look == Look.PRESSED

    override fun isStateful() = follows
    override fun onStateChange(state: IntArray): Boolean {
        val next = android.R.attr.state_pressed in state
        val focus = android.R.attr.state_focused in state
        if (next == held && focus == focused) return false
        held = next
        focused = focus
        invalidateSelf()
        return true
    }

    override fun draw(canvas: Canvas) {
        val b = bounds
        // A window's main button has a black rim.
        val rim = if (main) unit else 0
        if (rim > 0) edges.fill(canvas, b.left, b.top, b.right, b.bottom, p.dk)
        val l = b.left + rim; val t = b.top + rim; val r = b.right - rim; val bottom = b.bottom - rim
        when {
            pressed -> edges.pressed(canvas, l, t, r, bottom, fill)
            look == Look.SUNKEN -> edges.sunken(canvas, l, t, r, bottom, fill)
            else -> edges.raised(canvas, l, t, r, bottom, fill)
        }
        if (follows && (held || focused)) (3 * unit).let { edges.dots(canvas, l + it, t + it, r - it, bottom - it, p.ink) }
    }
}

/** A one-colour icon at a whole number of pixels for each of its points. */
class Glyph(context: Context, resource: Int, color: Int, dp: Int = 24) : Flat() {
    private val icon = context.getDrawable(resource)!!.mutate().apply { setTint(color) }
    private val size = maxOf(1, Math.round(context.resources.displayMetrics.density * dp / 16f)) * 16
    override fun getIntrinsicWidth() = size
    override fun getIntrinsicHeight() = size
    override fun draw(canvas: Canvas) {
        val b = bounds
        val x = b.left + (b.width() - size) / 2
        val y = b.top + (b.height() - size) / 2
        icon.setBounds(x, y, x + size, y + size)
        icon.draw(canvas)
    }
}

/** A picture from the desktop's window, drawn with sharp pixels. On dark windows its black lines are light. */
class Art(context: Context, resource: Int, palette: Palette, dp: Int = 32) : Flat() {
    private val picture = load(context, resource, palette.dark)
    private val times = maxOf(1, Math.round(context.resources.displayMetrics.density * dp / picture.width))
    private val sharp = Paint().apply { isFilterBitmap = false }
    private val from = Rect(0, 0, picture.width, picture.height)
    private val to = Rect()
    override fun getIntrinsicWidth() = picture.width * times
    override fun getIntrinsicHeight() = picture.height * times
    override fun draw(canvas: Canvas) {
        val b = bounds
        val x = b.left + (b.width() - intrinsicWidth) / 2
        val y = b.top + (b.height() - intrinsicHeight) / 2
        to.set(x, y, x + intrinsicWidth, y + intrinsicHeight)
        canvas.drawBitmap(picture, from, to, sharp)
    }

    companion object {
        private val loaded = HashMap<Pair<Int, Boolean>, Bitmap>()
        private fun load(context: Context, resource: Int, dark: Boolean) = loaded.getOrPut(resource to dark) {
            val picture = BitmapFactory.decodeResource(context.resources, resource, BitmapFactory.Options().apply { inScaled = false; inMutable = true })
            if (dark) for (y in 0 until picture.height) for (x in 0 until picture.width) when (picture.getPixel(x, y)) {
                0xFF17161F.toInt() -> picture.setPixel(x, y, 0xFF8E8B9A.toInt())
                0xFF22508A.toInt() -> picture.setPixel(x, y, 0xFF3B7AB8.toInt())
            }
            picture
        }
    }
}

/** The voice as a row of text blocks, ▁▂▃▅▃▂▁, on whole pixels. The heights are the desktop's. */
class WaveView(context: Context, private val palette: Palette, private val most: Int = 32) : View(context) {
    private val edges = Edges(palette, 1)
    private val step = dp(8)
    private val gap = context.line
    private var shown = ""
    private var live = false

    /** An even number that fits, so narrow phones stay centered. */
    val bars get() = if (width == 0) 20 else (width / step).coerceIn(2, most) / 2 * 2

    init {
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    /** [live] bars have the color of the voice. The others only keep the place. */
    fun show(level: Float, live: Boolean) {
        val next = Native.waveform(level, bars)
        if (next == shown && live == this.live) return
        shown = next
        this.live = live
        invalidate()
    }

    override fun onSizeChanged(w: Int, h: Int, oldW: Int, oldH: Int) {
        if (w != oldW) show(0f, live)
    }

    override fun onDraw(canvas: Canvas) {
        val color = if (live) palette.blue else palette.off
        val left = (width - shown.length * step + gap) / 2
        for ((index, bar) in shown.withIndex()) {
            val tall = maxOf(gap, height * (bar - '▁' + 1) / 8)
            edges.fill(canvas, left + index * step, height - tall, left + (index + 1) * step - gap, height, color)
        }
    }
}
