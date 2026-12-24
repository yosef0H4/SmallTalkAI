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

/** The words over other apps. Touches go through to the app below until it is unlocked to be moved. */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class SubtitlesWindow(context: Context, private val strings: Strings, private val moved: (Double, Double) -> Unit,
        private val lock: () -> Unit) : View(context) {
    private val windows = context.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private val palette = Palette.light
    private val edges = Edges(palette, context.line)
    private val frame = android.graphics.Paint().apply { style = android.graphics.Paint.Style.STROKE; color = 0xFF3B7AB8.toInt(); strokeWidth = dp(3).toFloat() }
    private val padlock = Glyph(context, R.drawable.key_lock, palette.ink, 24)
    private val ink = TextPaint(TextPaint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val button = dp(48)
    private var look = JSONObject()
    private var settled = ""
    private var unsure = ""
    private var status = ""
    private var statusEnds = false
    private var unlocked = false
    private var text: StaticLayout? = null
    private var first = 0
    private var added = false

    private val place = LayoutParams(0, 0, LayoutParams.TYPE_APPLICATION_OVERLAY, THROUGH, PixelFormat.TRANSLUCENT).apply {
        title = "SmallTalkAI subtitles"
        gravity = Gravity.TOP or Gravity.LEFT
        // Android only lets touches through a window that is a little transparent.
        if (Build.VERSION.SDK_INT >= 31) alpha = (context.getSystemService(Context.INPUT_SERVICE) as InputManager).maximumObscuringOpacityForTouch
        if (Build.VERSION.SDK_INT >= 30) fitInsetsTypes = 0
        if (Build.VERSION.SDK_INT >= 28) layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
    }
    private val hideStatus = Runnable { status = ""; place() }

    fun look(next: JSONObject) {
        look = next
        ink.textSize = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, next.getInt("text_size").toFloat(), resources.displayMetrics)
        // Keeps words readable on a light picture.
        if (next.getInt("background") < 90) ink.setShadowLayer(dp(2).toFloat(), 0f, 0f, BACK) else ink.clearShadowLayer()
        place()
    }

    fun show(settled: String, unsure: String) {
        this.settled = settled
        this.unsure = unsure
        if (settled.isNotEmpty() || unsure.isNotEmpty()) status = ""
        place()
    }

    /** Shown until there are words, or for two seconds. */
    fun status(text: String, clears: Boolean = false) {
        if (settled.isNotEmpty() || unsure.isNotEmpty()) return
        status = text
        removeCallbacks(hideStatus)
        if (clears) handlerPost()
        place()
    }
    private fun handlerPost() = android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(hideStatus, 2_000)

    fun unlock(value: Boolean) {
        unlocked = value
        place.flags = if (value) TOUCHABLE else THROUGH
        place()
    }

    private fun screen(): Pair<Int, Int> = if (Build.VERSION.SDK_INT >= 30) windows.maximumWindowMetrics.bounds.let { it.width() to it.height() }
        else android.util.DisplayMetrics().let {
            @Suppress("DEPRECATION") windows.defaultDisplay.getRealMetrics(it)
            it.widthPixels to it.heightPixels
        }

    /** Lays out the newest lines and puts the window where the settings say, or away when there is nothing to show. */
    fun place() {
        if (look.length() == 0) return
        val words = SpannableStringBuilder(if (unsure.isEmpty()) settled.trimEnd() else settled).append(unsure)
        if (words.isEmpty()) words.append(status.ifEmpty { if (unlocked) strings.t("android.subtitles.move") else "" })
        else if (unsure.isNotEmpty()) words.setSpan(ForegroundColorSpan(UNSURE), words.length - unsure.length, words.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        if (words.isEmpty()) return hide()
        val (wide, high) = screen()
        val width = (wide * look.getDouble("width") / 100).toInt().coerceIn(dp(120), maxOf(wide, dp(120)))
        val room = width - 2 * SIDE - if (unlocked) button + dp(4) else 0
        val laid = StaticLayout.Builder.obtain(words, 0, words.length, ink, room).setAlignment(Layout.Alignment.ALIGN_NORMAL).build()
        text = laid
        first = maxOf(0, laid.lineCount - look.getInt("lines"))
        val height = maxOf(laid.height - laid.getLineTop(first) + 2 * TOP, if (unlocked) button + 2 * TOP else 0)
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
        settled = ""; unsure = ""; status = ""
        hide()
    }

    override fun onDraw(canvas: Canvas) {
        val background = look.getInt("background").let { if (unlocked) maxOf(it, 50) else it }
        canvas.drawColor(BACK and 0xFFFFFF or (background * 255 / 100 shl 24))
        val laid = text ?: return
        canvas.save()
        canvas.clipRect(0, 0, width, height)
        canvas.translate(SIDE.toFloat(), (TOP - laid.getLineTop(first)).toFloat())
        canvas.clipRect(-SIDE, laid.getLineTop(first), width, laid.height + TOP)
        laid.draw(canvas)
        canvas.restore()
        if (!unlocked) return
        canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), frame)
        val left = width - button - TOP
        edges.raised(canvas, left, TOP, left + button, TOP + button)
        val inset = (button - padlock.intrinsicWidth) / 2
        padlock.setBounds(left + inset, TOP + inset, left + button - inset, TOP + button - inset)
        padlock.draw(canvas)
    }

    private var grabbed = 0f to 0f
    private var start = 0 to 0
    private var pressed = false

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val onLock = event.x >= width - button - 2 * TOP
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                grabbed = event.rawX to event.rawY
                start = place.x to place.y
                pressed = onLock
            }
            MotionEvent.ACTION_MOVE -> if (!pressed) {
                val (wide, high) = screen()
                place.x = (start.first + event.rawX - grabbed.first).toInt().coerceIn(0, maxOf(0, wide - width))
                place.y = (start.second + event.rawY - grabbed.second).toInt().coerceIn(0, maxOf(0, high - height))
                windows.updateViewLayout(this, place)
            }
            MotionEvent.ACTION_UP -> if (pressed) { if (onLock) lock() } else {
                val (wide, high) = screen()
                fun percent(part: Int, of: Int) = Math.round(part * 1000.0 / of) / 10.0
                val x = percent(place.x + width / 2, wide)
                val y = percent(place.y + height, high)
                look.put("x", x).put("y", y)
                moved(x, y)
            }
        }
        return true
    }

    private val SIDE = dp(10)
    private val TOP = dp(4)

    private companion object {
        const val TOUCHABLE = LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_NOT_TOUCH_MODAL or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS
        const val THROUGH = TOUCHABLE or LayoutParams.FLAG_NOT_TOUCHABLE
        /** The colours of src/subtitles/panel.rs. */
        const val BACK = 0xFF17161F.toInt()
        const val UNSURE = 0xFFA9C6E6.toInt()
    }
}
