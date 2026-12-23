package ai.smalltalk.android

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.widget.FrameLayout
import android.widget.ImageView
import kotlin.math.abs

/**
 * A screenshot to draw one box on. Lifting the finger is the answer. The box is roomier than the
 * stroke, so a quick one over some text takes all of it. One small button takes the whole screen;
 * it steps aside while drawing, and a stroke may start on it.
 * [answer] gets the area in the picture, or null when Back was pressed.
 */
@SuppressLint("ViewConstructor")
class ScreenshotPicker(context: Context, palette: Palette, strings: Strings, private val picture: Bitmap, private val above: Int, private val below: Int,
        private val answer: (Rect?) -> Unit) : FrameLayout(context) {
    private val shade = Paint().apply { color = 0x88000000.toInt() }
    private val smooth = Paint(Paint.FILTER_BITMAP_FLAG)
    private val edge = Paint().apply {
        color = Palette.dark.accent // Light in both themes: it is drawn over a darkened picture.
        style = Paint.Style.STROKE
        strokeWidth = dp(3f).toFloat()
    }
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    /** Where the picture is drawn, and the box inside it. */
    private val image = Rect()
    private val area = Rect()
    private var startX = 0f
    private var startY = 0f
    private var dragging = false
    private var answered = false
    private val full = ImageView(context).apply {
        setImageResource(R.drawable.key_full)
        imageTintList = ColorStateList.valueOf(palette.ink)
        scaleType = ImageView.ScaleType.CENTER
        contentDescription = strings.t("android.float.full")
        background = Bevel(palette, palette.raised, dp(1f).toFloat())
        alpha = 0.85f
        setOnClickListener { finish(screen()) }
    }

    private fun dp(value: Float) = (value * resources.displayMetrics.density).toInt()

    init {
        setWillNotDraw(false)
        setBackgroundColor(0xFF000000.toInt())
        isFocusableInTouchMode = true
        addView(full, LayoutParams(dp(52f), dp(52f), Gravity.BOTTOM or Gravity.RIGHT).apply { rightMargin = dp(12f) })
    }

    private fun finish(chosen: Rect?) {
        if (answered) return
        answered = true
        answer(chosen)
    }

    /** Everything except Android's own bars, whose clock and battery nobody wants to hear. */
    private fun screen(): Rect {
        val whole = Rect(0, 0, picture.width, picture.height)
        if (image.isEmpty) return whole
        val scale = picture.width.toFloat() / image.width()
        val part = Rect(0, (above * scale).toInt(), picture.width, picture.height - (below * scale).toInt())
        return if (part.isEmpty) whole else part
    }

    /** The box in the picture's own pixels. */
    private fun chosen(): Rect? {
        val scale = picture.width.toFloat() / image.width()
        val part = Rect(((area.left - image.left) * scale).toInt(), ((area.top - image.top) * scale).toInt(),
            ((area.right - image.left) * scale).toInt(), ((area.bottom - image.top) * scale).toInt())
        return part.takeIf { it.intersect(0, 0, picture.width, picture.height) }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        requestFocus()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode != KeyEvent.KEYCODE_BACK) return super.dispatchKeyEvent(event)
        if (event.action == KeyEvent.ACTION_UP) finish(null)
        return true
    }

    override fun onSizeChanged(w: Int, h: Int, oldW: Int, oldH: Int) {
        val scale = minOf(w.toFloat() / picture.width, h.toFloat() / picture.height)
        val wide = (picture.width * scale).toInt()
        val high = (picture.height * scale).toInt()
        image.set((w - wide) / 2, (h - high) / 2, (w + wide) / 2, (h + high) / 2)
        area.setEmpty()
        // Within the thumb's reach, but above the preview of the screenshot that Android shows at the bottom.
        (full.layoutParams as LayoutParams).bottomMargin = below + h / 5
    }

    override fun onDraw(canvas: Canvas) {
        if (answered) return
        canvas.drawBitmap(picture, null, image, smooth)
        if (area.isEmpty) return
        val (l, t, r, b) = listOf(area.left, area.top, area.right, area.bottom).map(Int::toFloat)
        canvas.drawRect(image.left.toFloat(), image.top.toFloat(), image.right.toFloat(), t, shade)
        canvas.drawRect(image.left.toFloat(), b, image.right.toFloat(), image.bottom.toFloat(), shade)
        canvas.drawRect(image.left.toFloat(), t, l, b, shade)
        canvas.drawRect(r, t, image.right.toFloat(), b, shade)
        canvas.drawRect(l, t, r, b, edge)
    }

    private fun drag(x: Float, y: Float) {
        area.set(minOf(startX, x).toInt() - dp(28f), minOf(startY, y).toInt() - dp(10f),
            maxOf(startX, x).toInt() + dp(28f), maxOf(startY, y).toInt() + dp(10f))
        // Nearly at the side of the screen means all the way.
        if (area.left < image.left + dp(28f)) area.left = image.left
        if (area.right > image.right - dp(28f)) area.right = image.right
        if (!area.intersect(image)) area.setEmpty()
    }

    private fun moved(event: MotionEvent) = abs(event.x - startX) > slop || abs(event.y - startY) > slop

    /** A tap belongs to the button. A stroke that starts on it draws. */
    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            startX = event.x
            startY = event.y
            dragging = false
        }
        return event.actionMasked == MotionEvent.ACTION_MOVE && moved(event)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_MOVE -> if (dragging || moved(event)) {
                dragging = true
                full.visibility = INVISIBLE
                drag(event.x, event.y)
                invalidate()
            }
            MotionEvent.ACTION_UP -> if (dragging) {
                drag(event.x, event.y)
                // A mark too small to hold text was a slip.
                val slip = abs(event.x - startX) < dp(12f) && abs(event.y - startY) < dp(8f)
                val part = if (slip || area.isEmpty) null else chosen()
                if (part != null) finish(part) else again()
            }
            MotionEvent.ACTION_CANCEL -> again()
        }
        return true
    }

    private fun again() {
        dragging = false
        area.setEmpty()
        full.visibility = VISIBLE
        invalidate()
    }
}
