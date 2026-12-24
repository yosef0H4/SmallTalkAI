package ai.smalltalk.android

import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.Drawable

/** The desktop Settings palette (web/settings/src/app.css), light and dark. */
data class Palette(
    val paper: Int, val raised: Int, val ink: Int, val muted: Int, val line: Int,
    val accent: Int, val frame: Int, val bevelLight: Int, val bevelMid: Int,
    val titleBar: Int, val titleInk: Int, val danger: Int, val success: Int, val screen: Int, val screenInk: Int,
) {
    /** Behind a key that throws something away. The key's icon has the color of a title. */
    val stop get() = 0xFF9B1C24.toInt()

    /** Behind Enter, which sends or ends a line. Its icon has the color of a title too. */
    val go get() = 0xFF1C6B41.toInt()

    /** Stands out from text and from the cursor. */
    val pointer get() = if (raised and 0xFF < 0x80) 0xFFFFB454.toInt() else 0xFFA85500.toInt()

    companion object {
        private fun c(hex: Long) = hex.toInt()
        val dark = Palette(
            paper = c(0xFF303030), raised = c(0xFF202020), ink = c(0xFFF5F5F5), muted = c(0xFFC8C8C8),
            line = c(0xFF777777), accent = c(0xFFA5CFFF), frame = c(0xFF151515), bevelLight = c(0xFF999999),
            bevelMid = c(0xFF494949), titleBar = c(0xFF194772), titleInk = c(0xFFF9FCFF),
            danger = c(0xFFFFA7AD), success = c(0xFF9AE1BC), screen = c(0xFF101810), screenInk = c(0xFF9AE1BC),
        )
        val light = Palette(
            paper = c(0xFFD8D8D8), raised = c(0xFFF7F7F7), ink = c(0xFF252525), muted = c(0xFF525252),
            line = c(0xFF858585), accent = c(0xFF214C78), frame = c(0xFF595959), bevelLight = c(0xFFFAFAFA),
            bevelMid = c(0xFFEBEBEB), titleBar = c(0xFF194772), titleInk = c(0xFFF9FCFF),
            danger = c(0xFF87161D), success = c(0xFF14542E), screen = c(0xFFE9F0E4), screenInk = c(0xFF14542E),
        )

        fun of(context: Context, prefs: Prefs): Palette = when (prefs.theme) {
            "light" -> light
            "dark" -> dark
            else -> if (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES) dark else light
        }
    }
}

object Fonts {
    private var mono: Typeface? = null
    fun mono(context: Context): Typeface = mono ?: runCatching {
        Typeface.createFromAsset(context.assets, "fonts/JetBrainsMono-Regular.ttf")
    }.getOrDefault(Typeface.MONOSPACE).also { mono = it }
    val ui: Typeface = Typeface.create("sans-serif-condensed", Typeface.BOLD)
}

/** Classic two-pixel bevel: raised for keys, sunken when pressed or for wells. */
class Bevel(private val p: Palette, private var fill: Int, private val unit: Float) : Drawable() {
    var sunken = false
        set(value) {
            field = value
            invalidateSelf()
        }
    private val paint = Paint()

    fun fill(color: Int) {
        fill = color
        invalidateSelf()
    }

    override fun draw(canvas: Canvas) {
        val b = bounds
        val l = b.left.toFloat(); val t = b.top.toFloat(); val r = b.right.toFloat(); val bt = b.bottom.toFloat()
        val u = unit
        paint.color = fill
        canvas.drawRect(l, t, r, bt, paint)
        val (outerLight, outerDark, innerLight, innerDark) = if (sunken)
            listOf(p.frame, p.bevelLight, p.line, p.bevelMid) else listOf(p.bevelLight, p.frame, p.bevelMid, p.line)
        fun edge(inset: Float, light: Int, dark: Int) {
            paint.color = light
            canvas.drawRect(l + inset, t + inset, r - inset, t + inset + u, paint)
            canvas.drawRect(l + inset, t + inset, l + inset + u, bt - inset, paint)
            paint.color = dark
            canvas.drawRect(l + inset, bt - inset - u, r - inset, bt - inset, paint)
            canvas.drawRect(r - inset - u, t + inset, r - inset, bt - inset, paint)
        }
        edge(0f, outerLight, outerDark)
        edge(u, innerLight, innerDark)
    }

    override fun setAlpha(alpha: Int) {}
    override fun setColorFilter(colorFilter: ColorFilter?) {}
    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.OPAQUE
}
