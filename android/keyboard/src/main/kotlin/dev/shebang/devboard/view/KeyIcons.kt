package dev.shebang.devboard.view

import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable
import dev.shebang.devboard.ime.EnterKind

/** Everything the keyboard shows as a picture. */
enum class KeyIcon {
    BACKSPACE, ENTER, SEARCH, GO, SEND, DONE, NEXT, SHIFT, SHIFT_ON, SHIFT_LOCK, SPACE, EMOJI, CLIPBOARD, SETTINGS,
    HAND_LEFT, HAND_RIGHT, FULL, SELECT, COPY, CUT, PASTE, UNDO, REDO, MENU, REPEAT, BACK, PIN, CLOSE, SIZE,
    RECENT, PEOPLE, ANIMALS, FOOD, TRAVEL, ACTIVITIES, OBJECTS, SYMBOLS, FLAGS, KEYBOARD,
}

/** The icons, which the app gives: the ones it has everywhere else. */
object KeyIcons {
    var source: (KeyIcon) -> Drawable? = { null }
    private val made = HashMap<Long, Drawable>()

    /** After a change of the theme or the screen. */
    fun forget() = made.clear()

    fun enterFor(kind: EnterKind): KeyIcon = when (kind) {
        EnterKind.RETURN -> KeyIcon.ENTER
        EnterKind.SEARCH -> KeyIcon.SEARCH
        EnterKind.GO -> KeyIcon.GO
        EnterKind.SEND -> KeyIcon.SEND
        EnterKind.DONE -> KeyIcon.DONE
    }

    /** Draws [icon] around a point. Main thread only. */
    fun draw(canvas: Canvas, icon: KeyIcon, color: Int, size: Float, x: Float, y: Float) {
        val key = icon.ordinal.toLong() shl 32 or (color.toLong() and 0xFFFFFFFFL)
        val d = made[key] ?: (source(icon) ?: return).mutate().apply { setTint(color) }.also { made[key] = it }
        val left = Math.round(x - size / 2)
        val top = Math.round(y - size / 2)
        d.setBounds(left, top, left + Math.round(size), top + Math.round(size))
        d.draw(canvas)
    }
}

/** An icon in one colour, [sizePx] square, in the middle of its bounds or with its middle [atX] from the left. */
class IconDrawable(private val icon: KeyIcon, private val color: Int, private val sizePx: Float, private val atX: Float? = null, private val inCorner: Boolean = false) : Drawable() {
    override fun draw(canvas: Canvas) =
        if (inCorner) KeyIcons.draw(canvas, icon, color, sizePx, bounds.right - sizePx * 0.75f, bounds.top + sizePx * 0.55f)
        else KeyIcons.draw(canvas, icon, color, sizePx, atX?.let { bounds.left + it } ?: bounds.exactCenterX(), bounds.exactCenterY())
    override fun setAlpha(alpha: Int) = Unit
    override fun setColorFilter(colorFilter: ColorFilter?) = Unit

    @Deprecated("Deprecated in Java")
    override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
}
