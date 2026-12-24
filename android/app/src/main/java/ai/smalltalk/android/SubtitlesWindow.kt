package ai.smalltalk.android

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
import org.json.JSONObject

/** The words over other apps. One finger moves them and two resize them. Once locked, touches go to the app below. */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class SubtitlesWindow(context: Context, private val strings: Strings, private val moved: (JSONObject) -> Unit,
        private val lock: () -> Unit) : View(context) {
    private val windows = context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private val frame = android.graphics.Paint().apply { style = android.graphics.Paint.Style.STROKE; color = 0x60FFFFFF; strokeWidth = dp(1).toFloat() }
    private val padlock = Glyph(context, R.drawable.key_lock, 0xFFB4B2AE.toInt(), 20)
    private val ink = TextPaint(TextPaint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    /** Draws the outline of the words, under them. */
    private val outline = TextPaint(TextPaint.ANTI_ALIAS_FLAG).apply {
        color = Color.BLACK
        style = android.graphics.Paint.Style.STROKE
        strokeJoin = android.graphics.Paint.Join.ROUND
    }
    private var edge: StaticLayout? = null
    private val shade = android.graphics.Paint().apply { color = BACK }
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
        ink.color = next.getJSONArray("inks").getInt(0) or OPAQUE
        // The sizes of src/subtitles/panel.rs.
        val thick = maxOf(1f, ink.fontSpacing / 13)
        outline.textSize = ink.textSize
        outline.strokeWidth = 2 * thick
        when (next.getString("style")) {
            "shadow" -> ink.setShadowLayer(thick * 2, thick * 0.7f, thick * 0.7f, Color.BLACK)
            "box" -> if (next.getInt("background") < 90) ink.setShadowLayer(dp(2).toFloat(), 0f, 0f, BACK) else ink.clearShadowLayer()
            else -> ink.clearShadowLayer()
        }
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
        val words = SpannableStringBuilder(if (unsure.isEmpty()) settled.trimEnd() else settled).append(unsure)
        if (words.isEmpty()) words.append(status.ifEmpty { if (held) strings.t("android.subtitles.move") else "" })
        else if (unsure.isNotEmpty()) words.setSpan(ForegroundColorSpan(look.getJSONArray("inks").getInt(1) or OPAQUE), words.length - unsure.length, words.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        if (words.isEmpty()) return hide()
        val (wide, high) = screen()
        val width = (wide * look.getDouble("width") / 100).toInt().coerceIn(dp(120), maxOf(wide, dp(120)))
        val room = width - 2 * SIDE
        fun lay(words: CharSequence, paint: TextPaint) =
            StaticLayout.Builder.obtain(words, 0, words.length, paint, room).setAlignment(Layout.Alignment.ALIGN_NORMAL).build()
        val laid = lay(words, ink)
        text = laid
        edge = if (look.getString("style") in listOf("outline", "yellow")) lay(words.toString(), outline) else null
        first = maxOf(0, laid.lineCount - look.getInt("lines"))
        val full = if (resizing) (look.getInt("lines") * ink.fontSpacing).toInt() else 0
        val height = maxOf(laid.height - laid.getLineTop(first), full) + 2 * TOP
        place.width = width
        place.height = height
        place.x = (wide * look.getDouble("x") / 100 - width / 2).toInt().coerceIn(0, maxOf(0, wide - width))
        place.y = (high * look.getDouble("y") / 100 - height).toInt().coerceIn(0, maxOf(0, high - height))
        if (added) windows.updateViewLayout(this, place) else {
            windows.addView(this, place)
            added = true
        }
        invalidate()
    }

    private fun hide() {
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
        val background = look.getInt("background").let { if (resizing) maxOf(it, 50) else it }
        canvas.drawColor(BACK and 0xFFFFFF or (background * 255 / 100 shl 24))
        val laid = text ?: return
        canvas.save()
        canvas.clipRect(0, 0, width, height)
        canvas.translate(SIDE.toFloat(), (height - TOP - laid.height).toFloat())
        canvas.clipRect(-SIDE, laid.getLineTop(first), width, laid.height + TOP)
        edge?.draw(canvas)
        laid.draw(canvas)
        canvas.restore()
        if (resizing) canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), frame)
        if (!held) return
        // Small, in the corner. The finger has more room than the picture.
        val size = padlock.intrinsicWidth
        canvas.drawRect((width - size - 2 * TOP).toFloat(), 0f, width.toFloat(), (size + 2 * TOP).toFloat(), shade)
        padlock.setBounds(width - size - TOP, TOP, width - TOP, TOP + size)
        padlock.draw(canvas)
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
        grab = Grab(at[0], at[1], at[2], at[3], place.width, look.getInt("lines"), place.x + place.width / 2f, (place.y + place.height).toFloat())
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
                val lines = Math.round(from.lines + (above - from.high) / ink.fontSpacing).coerceIn(1, 8)
                val width = (from.width + apart - from.wide).coerceIn(minOf(dp(120), wide).toFloat(), wide.toFloat())
                val middle = (from.middle + x - from.x).coerceIn(width / 2, wide - width / 2)
                // Taller and lower by the same amount, so that it grows around the fingers.
                val bottom = (from.bottom + y - from.y + (lines - from.lines) * ink.fontSpacing / 2).coerceIn(0f, high.toFloat())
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
                    moved(JSONObject().put("x", percent(place.x + place.width / 2.0, wide)).put("y", percent((place.y + place.height).toDouble(), high))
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
        const val BACK = 0xFF17161F.toInt()
    }
}
