package ai.smalltalk.android

import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.PixelFormat
import android.hardware.input.InputManager
import android.os.Build
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextPaint
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.animation.DecelerateInterpolator
import org.json.JSONObject
import kotlin.math.ceil

/** The words over other apps. One finger moves them and two resize them. Once locked, touches go to the app below. */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class SubtitlesWindow(context: Context, private val strings: Strings, private val moved: (JSONObject) -> Unit,
        private val lock: () -> Unit) : View(context) {
    private val windows = context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private val frame = android.graphics.Paint().apply { style = android.graphics.Paint.Style.STROKE; color = 0xFFDAD7D0.toInt(); strokeWidth = dp(2).toFloat() }
    private val padlock = Glyph(context, R.drawable.key_lock, 0xFF17161F.toInt(), 26)
    private val ink = TextPaint(TextPaint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    /** Draws the outline of the words, under them. */
    private val outline = TextPaint(TextPaint.ANTI_ALIAS_FLAG).apply {
        style = android.graphics.Paint.Style.STROKE
        strokeJoin = android.graphics.Paint.Join.ROUND
    }
    private var edge: StaticLayout? = null
    private val shade = android.graphics.Paint().apply { color = 0xFFDAD7D0.toInt() }
    private val button = dp(48)
    private var look = JSONObject()
    private var settled = ""
    private var unsure = ""
    private var status = ""
    private var statusEnds = false
    /** While it is touched, and a moment longer: shows the lock. */
    private var held = false
    /** While two fingers are on it: shows its full size. */
    private var resizing = false
    private var text: StaticLayout? = null
    private var first = 0
    private var added = false
    /** The height of one line. The layout has no space of its own above and below, which would move the words with every new line. */
    private var line = 0
    /** The height with all lines. The first line has its place from the start, so the next ones do not move it. */
    private var full = 0
    /** How much of a line the text still has to go up. */
    private var below = 0f
    private val slide = ValueAnimator.ofFloat(1f, 0f).apply {
        duration = 200
        interpolator = DecelerateInterpolator(1.5f)
        addUpdateListener { below = it.animatedValue as Float; invalidate() }
    }

    private val place = LayoutParams(0, 0, LayoutParams.TYPE_APPLICATION_OVERLAY, THROUGH, PixelFormat.TRANSLUCENT).apply {
        title = "SmallTalkAI subtitles"
        gravity = Gravity.TOP or Gravity.LEFT
        if (Build.VERSION.SDK_INT >= 30) fitInsetsTypes = 0
        if (Build.VERSION.SDK_INT >= 28) layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
    }
    private val hideStatus = Runnable { status = ""; place() }
    private val letGo = Runnable { held = false; place() }

    fun look(next: JSONObject) {
        look = next
        ink.textSize = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, next.getInt("text_size").toFloat(), resources.displayMetrics)
        line = ink.fontMetricsInt.run { descent - ascent }
        ink.color = next.getJSONArray("inks").getInt(0) or OPAQUE
        // The sizes of src/subtitles/panel.rs.
        val thick = maxOf(1f, ink.textSize * next.getInt("edge_size") / 100)
        val color = next.getInt("edge_color") or OPAQUE
        outline.textSize = ink.textSize
        outline.color = color
        outline.strokeWidth = 2 * thick
        if (next.getString("edge") == "shadow") ink.setShadowLayer(thick * 1.6f, thick * 0.5f, thick * 0.5f, color) else ink.clearShadowLayer()
        val locked = next.getBoolean("locked")
        if (locked) held = false
        place.flags = if (locked) THROUGH else TOUCHABLE
        // Android only lets touches through a window that is a little transparent.
        place.alpha = if (locked && Build.VERSION.SDK_INT >= 31) (context.getSystemService(Context.INPUT_SERVICE) as InputManager).maximumObscuringOpacityForTouch else 1f
        place()
    }

    fun show(settled: String, unsure: String) {
        this.settled = settled
        this.unsure = unsure
        if (settled.isNotEmpty() || unsure.isNotEmpty()) status = ""
        place()
    }

    /** Shown until there are words, or for some seconds. */
    fun status(text: String, seconds: Int = 0) {
        if (settled.isNotEmpty() || unsure.isNotEmpty()) return
        status = text
        removeCallbacks(hideStatus)
        if (seconds > 0) later.postDelayed(hideStatus, seconds * 1_000L)
        place()
    }
    private val later = android.os.Handler(android.os.Looper.getMainLooper())

    private fun screen(): Pair<Int, Int> = if (Build.VERSION.SDK_INT >= 30) windows.maximumWindowMetrics.bounds.let { it.width() to it.height() }
        else android.util.DisplayMetrics().let {
            @Suppress("DEPRECATION") windows.defaultDisplay.getRealMetrics(it)
            it.widthPixels to it.heightPixels
        }

    /** Lays out the newest lines and puts the window where the settings say, or away when there is nothing to show. */
    fun place() {
        if (look.length() == 0) return
        val (wide, high) = screen()
        val width = (wide * look.getDouble("width") / 100).toInt().coerceIn(dp(120), maxOf(wide, dp(120)))
        val room = width - 2 * SIDE
        val most = look.getInt("lines")
        // Also without words, so that the next ones start from the beginning.
        val (up, sure, open) = Native.subtitlesLines(settled, unsure, room, most) { ceil(ink.measureText(it)).toInt() }.split('\u0001')
        val words = SpannableStringBuilder(sure).append(open)
        if (words.isEmpty()) words.append(status.ifEmpty { if (held) strings.t("android.subtitles.move") else "" })
        else if (open.isNotEmpty()) words.setSpan(ForegroundColorSpan(look.getJSONArray("inks").getInt(1) or OPAQUE), sure.length, words.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        if (words.isEmpty()) return hide()
        if (resizing) slide.end() else if (up != "0") slide.start()
        fun lay(words: CharSequence, paint: TextPaint) =
            StaticLayout.Builder.obtain(words, 0, words.length, paint, room).setAlignment(Layout.Alignment.ALIGN_NORMAL).setIncludePad(false).build()
        val laid = lay(words, ink)
        text = laid
        edge = if (look.getString("edge") == "outline") lay(words.toString(), outline) else null
        first = maxOf(0, laid.lineCount - most)
        full = most * line + 2 * TOP
        val height = if (resizing) full else laid.height - laid.getLineTop(first) + 2 * TOP
        place.width = width
        place.height = height
        place.x = (wide * look.getDouble("x") / 100 - width / 2).toInt().coerceIn(0, maxOf(0, wide - width))
        place.y = (high * look.getDouble("y") / 100 - full).toInt().coerceIn(0, maxOf(0, high - full))
        if (added) windows.updateViewLayout(this, place) else {
            windows.addView(this, place)
            added = true
        }
        invalidate()
    }

    private fun hide() {
        slide.end()
        if (added) windows.removeView(this)
        added = false
    }

    fun close() {
        later.removeCallbacksAndMessages(null)
        held = false
        settled = ""; unsure = ""; status = ""
        hide()
    }

    override fun onDraw(canvas: Canvas) {
        // The finished picture is faded, so that the outline does not show through the words. The lock stays solid.
        val whole = canvas.saveLayerAlpha(0f, 0f, width.toFloat(), height.toFloat(), (100 - look.getInt("transparency")) * 255 / 100)
        drawWords(canvas)
        canvas.restoreToCount(whole)
        if (resizing) canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), frame)
        if (!held) return
        // Small, in the corner. The finger has more room than the picture.
        val size = padlock.intrinsicWidth
        canvas.drawRect((width - size - 2 * TOP).toFloat(), 0f, width.toFloat(), (size + 2 * TOP).toFloat(), shade)
        padlock.setBounds(width - size - TOP, TOP, width - TOP, TOP + size)
        padlock.draw(canvas)
    }

    private fun drawWords(canvas: Canvas) {
        val opacity = look.getInt("box_opacity").let { if (resizing) maxOf(it, 50) else it }
        canvas.drawColor(look.getInt("box_color") or (opacity * 255 / 100 shl 24))
        val laid = text ?: return
        canvas.save()
        canvas.clipRect(0, 0, width, height)
        val leaves = if (below > 0f && first > 0) 1 else 0
        val top = laid.getLineTop(first)
        canvas.translate(SIDE.toFloat(), TOP - top + below * (top - laid.getLineTop(first - leaves)))
        canvas.clipRect(-SIDE, laid.getLineTop(first - leaves), width, laid.height + TOP)
        edge?.draw(canvas)
        laid.draw(canvas)
        canvas.restore()
    }

    /** Where the fingers and the window were when the number of fingers last changed. */
    private class Grab(val x: Float, val y: Float, val wide: Float, val high: Float, val width: Int, val lines: Int, val middle: Float, val bottom: Float)
    private var grab: Grab? = null
    private var pressed = false

    /** The middle of the fingers and how far they are apart. `gone` has just been lifted. */
    private fun fingers(event: MotionEvent, gone: Int = -1): FloatArray {
        val on = (0 until event.pointerCount).filter { it != gone }.take(2)
        val (one, two) = on.first() to on.last()
        return floatArrayOf((event.getRawX(one) + event.getRawX(two)) / 2, (event.getRawY(one) + event.getRawY(two)) / 2,
            Math.abs(event.getRawX(one) - event.getRawX(two)), Math.abs(event.getRawY(one) - event.getRawY(two)))
    }
    private fun take(at: FloatArray) {
        grab = Grab(at[0], at[1], at[2], at[3], place.width, look.getInt("lines"), place.x + place.width / 2f, (place.y + full).toFloat())
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val onLock = event.x >= width - button - 2 * TOP && event.y <= button + 2 * TOP
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressed = held && onLock
                later.removeCallbacks(letGo)
                held = true
                place()
                take(fingers(event))
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                pressed = false
                resizing = true
                place()
                take(fingers(event))
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (event.pointerCount == 2) { resizing = false; place() }
                take(fingers(event, event.actionIndex))
            }
            MotionEvent.ACTION_MOVE -> if (!pressed) grab?.let { from ->
                val (x, y, apart, above) = fingers(event)
                val (wide, high) = screen()
                val lines = Math.round(from.lines + (above - from.high) / line).coerceIn(1, 8)
                val width = (from.width + apart - from.wide).coerceIn(minOf(dp(120), wide).toFloat(), wide.toFloat())
                val middle = (from.middle + x - from.x).coerceIn(width / 2, wide - width / 2)
                // Taller and lower by the same amount, so that it grows around the fingers.
                val bottom = (from.bottom + y - from.y + (lines - from.lines) * line / 2).coerceIn(0f, high.toFloat())
                look.put("lines", lines).put("width", width * 100.0 / wide).put("x", middle * 100.0 / wide).put("y", bottom * 100.0 / high)
                place()
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                grab = null
                resizing = false
                place()
                later.postDelayed(letGo, 3_000)
                if (pressed) { if (onLock && event.actionMasked == MotionEvent.ACTION_UP) lock() } else {
                    val (wide, high) = screen()
                    fun percent(part: Double, of: Int) = Math.round(part * 1000.0 / of) / 10.0
                    moved(JSONObject().put("x", percent(place.x + place.width / 2.0, wide)).put("y", percent((place.y + full).toDouble(), high))
                        .put("width", percent(place.width.toDouble(), wide).coerceIn(10.0, 100.0)).put("lines", look.getInt("lines")))
                }
            }
        }
        return true
    }

    private val SIDE = dp(10)
    private val TOP = dp(4)

    private companion object {
        const val TOUCHABLE = LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_NOT_TOUCH_MODAL or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS
        const val THROUGH = TOUCHABLE or LayoutParams.FLAG_NOT_TOUCHABLE
        const val OPAQUE = 0xFF shl 24
        /** The box of src/subtitles/panel.rs. */
    }
}
