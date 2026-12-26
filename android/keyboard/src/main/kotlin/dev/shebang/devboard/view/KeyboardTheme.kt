package dev.shebang.devboard.view

import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable

/**
 * The keyboard's colours, which the app gives it: the same surfaces, bevels and one blue as the app's windows.
 * Drawing reads plain ints.
 */
class KeyboardTheme(
    val isDark: Boolean,
    /** Behind the keys, and the function keys' face. */
    val background: Int,
    /** A character key's face. */
    val key: Int,
    val keyFunctional: Int,
    val keyPressed: Int,
    val keyText: Int,
    val keyTextSecondary: Int,
    /** Caps lock and the chosen alternate. */
    val accent: Int,
    val onAccent: Int,
    val popup: Int,
    val popupText: Int,
    val stripText: Int,
    val trail: Int,
    /** The word that Space will write. */
    val fix: Int,
    /** Delete. */
    val danger: Int,
    /** The bevel, from the outside light to the outside dark. */
    val hi: Int,
    val lt: Int,
    val sh: Int,
    val dk: Int,
    /** A sunken field. */
    val field: Int,
    /** A key under the finger. */
    val pressed: Int,
    val onPressed: Int,
    /** Behind what ends a dictation; [onPressed] stands on it. */
    val cancel: Int,
    /** Ctrl, and what it does. */
    val hint: Int,
    /** One line of a bevel, in whole pixels. */
    val line: Int,
) {
    /** A key or button in this look, going in while its view is pressed. */
    fun button(face: Int = keyFunctional): Drawable = KeycapDrawable(this, face)

    companion object {
        /** What the views show until the app has given its own. */
        var current = KeyboardTheme(
            isDark = false, background = 0xFFDAD6D0.toInt(), key = 0xFFE9E6E1.toInt(), keyFunctional = 0xFFDAD6D0.toInt(), keyPressed = 0xFFDAD6D0.toInt(),
            keyText = 0xFF17161F.toInt(), keyTextSecondary = 0xFF807C82.toInt(), accent = 0xFFB4C9E4.toInt(), onAccent = 0xFF17161F.toInt(), popup = -1,
            popupText = 0xFF17161F.toInt(), stripText = 0xFF17161F.toInt(), trail = 0xFF22508A.toInt(), fix = 0xFF22508A.toInt(), danger = 0xFF9E343E.toInt(),
            hi = 0xFFFFFEFA.toInt(), lt = 0xFFE9E6E1.toInt(), sh = 0xFF8E8A8C.toInt(), dk = 0xFF1D1C26.toInt(), field = 0xFFFFFDF6.toInt(),
            pressed = 0xFF22508A.toInt(), onPressed = 0xFFFFFDF6.toInt(), cancel = 0xFFB8444E.toInt(), hint = 0xFF22508A.toInt(), line = 2,
        )
    }
}

/** Draws two-line bevels on whole pixels, as the app's windows have them. */
class Bevels {
    private val paint = Paint()

    private fun fill(c: Canvas, l: Int, t: Int, r: Int, b: Int, color: Int) {
        paint.color = color
        c.drawRect(l.toFloat(), t.toFloat(), r.toFloat(), b.toFloat(), paint)
    }

    private fun edge(c: Canvas, l: Int, t: Int, r: Int, b: Int, u: Int, light: Int, shade: Int) {
        fill(c, l, t, r, t + u, light)
        fill(c, l, t, l + u, b, light)
        fill(c, l, b - u, r, b, shade)
        fill(c, r - u, t, r, b, shade)
    }

    fun raised(c: Canvas, t: KeyboardTheme, l: Int, top: Int, r: Int, b: Int, face: Int) {
        fill(c, l, top, r, b, face)
        edge(c, l, top, r, b, t.line, t.hi, t.dk)
        edge(c, l + t.line, top + t.line, r - t.line, b - t.line, t.line, t.lt, t.sh)
    }

    fun pressed(c: Canvas, t: KeyboardTheme, l: Int, top: Int, r: Int, b: Int, face: Int) {
        fill(c, l, top, r, b, face)
        edge(c, l, top, r, b, t.line, t.dk, t.hi)
        edge(c, l + t.line, top + t.line, r - t.line, b - t.line, t.line, t.sh, t.lt)
    }
}

/** A raised surface for keys that are views, sinking while its view is pressed or [down]. */
class KeycapDrawable(private val theme: KeyboardTheme, private val face: Int, private val down: Boolean = false) : Drawable() {
    private val bevels = Bevels()
    private var pressed = false

    override fun isStateful(): Boolean = true

    override fun onStateChange(state: IntArray): Boolean {
        val now = state.contains(android.R.attr.state_pressed)
        if (now == pressed) return false
        pressed = now
        invalidateSelf()
        return true
    }

    override fun draw(canvas: Canvas) {
        val b = bounds
        if (pressed || down) bevels.pressed(canvas, theme, b.left, b.top, b.right, b.bottom, face)
        else bevels.raised(canvas, theme, b.left, b.top, b.right, b.bottom, face)
    }

    override fun setAlpha(alpha: Int) = Unit
    override fun setColorFilter(colorFilter: ColorFilter?) = Unit

    @Deprecated("Deprecated in Java")
    override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
}
