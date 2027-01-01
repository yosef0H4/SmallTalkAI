package ai.smalltalk.android

import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import kotlin.math.abs
import kotlin.math.hypot

/** The rows of the grid that stands for a text an app does not share, in dp. */
private const val CELL_Y = 30f

/** How much text a slide on Space shows before and after the cursor. More would be slow, and the next slide goes on from there. */
private const val MOST_TEXT = 1500

/** Presses and releases a key in the field. */
fun chord(ic: InputConnection, code: Int, meta: Int) {
    val now = SystemClock.uptimeMillis()
    ic.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, code, 0, meta))
    ic.sendKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, code, 0, meta))
}

/**
 * Tap = space; hold or drag = the display grows and shows the text with a pointer in it that goes the
 * way of the finger, see [CursorSlide]. The app's own cursor follows, and with Shift on it selects. An
 * app that shares no text gets arrow keys. Holding on does nothing: only moving the finger moves the
 * cursor, a slow finger a little and a quick one far.
 */
class SpaceSlide(private val host: Host) {
    interface Host {
        val display: CursorSlide?
        val density: Float
        /** Whether a slide stops at every letter instead of at words. */
        val letters: Boolean
        /** The focused field, to remember the apps that do not do what they are told. */
        val field: String?
        /** The field shares no text, or must not be read. */
        val blind: Boolean
        val terminal: Boolean
        val busy: Boolean
        /** Tells the display where the row of the Space key is. */
        fun place()
        /** The slide begins now. Returns whether it selects. */
        fun begin(): Boolean
        fun tick()
        /** Runs something with the field, in order and off the main thread. */
        fun edit(action: (InputConnection) -> Unit)
        fun later(delay: Long, action: (InputConnection) -> Unit)
    }

    private val main = Handler(Looper.getMainLooper())
    private val density get() = host.density
    private val slide get() = host.display
    private var downX = 0f
    private var downY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var lastAt = 0L
    private var speed = 0f
    private var tickedAt = 0L
    @Volatile private var pressed = false
    private var open = false
    private var selecting = false
    private var letters = false
    private var gesture = 0
    // Which point of the text, or of the grid, the finger has brought the cursor to.
    private var goX = 0f
    private var goY = 0f
    private var text: SlideText? = null
    private var cursor = 0
    private var anchor = 0
    // An app that shares no text, or did not do what it was told, gets arrow keys.
    private var arrows = false
    private var column = 0
    private var row = 0
    private var distrusted: String? = null
    private val opener = Runnable { open() }

    // The editor thread's: the last selection made here. Editors report it sorted, which loses the moving end.
    private var lastAnchor = -1
    private var lastFocus = -1
    /** Where the cursor should go next, for the editor thread. A slow app only gets the newest place. */
    private val target = java.util.concurrent.atomic.AtomicReference<IntArray?>()

    fun down(x: Float, y: Float) {
        downX = x
        downY = y
        pressed = true
        open = false
        letters = host.letters
        text = null
        column = 0
        row = 0
        val current = ++gesture
        arrows = host.blind || host.field != null && host.field == distrusted
        host.place()
        main.postDelayed(opener, 250)
        // Read at once, so that the text is there when the finger starts to slide.
        val width = slide?.textWidth ?: return
        val room = slide?.textHeight ?: return
        if (!arrows) host.edit { ic ->
            val read = read(ic, width, room)
            main.post { if (pressed && gesture == current) ready(read) }
        }
    }

    private fun ready(read: Pair<SlideText, Int>?) {
        if (read == null) arrows = true
        else {
            val (it, fixed) = read
            text = it
            cursor = it.start
            anchor = fixed
            goX = it.x(cursor)
            goY = it.middle(it.line(cursor))
        }
        if (open) show()
    }

    /** Without waiting for the finger to move. */
    fun open() {
        if (open) return
        main.removeCallbacks(opener)
        open = true
        lastX = downX
        lastY = downY
        lastAt = SystemClock.uptimeMillis()
        speed = 0f
        selecting = host.begin()
        if (arrows) {
            goX = 0f
            goY = 0f
        }
        show()
    }

    private fun show() {
        val it = text
        if (it != null) slide?.show(it, goX, goY, cursor, if (selecting) anchor else cursor)
        else if (arrows) slide?.showGrid(goX, goY, cellX, CELL_Y * density)
    }

    private val cellX get() = (if (letters) 14f else 26f) * density

    fun move(x: Float, y: Float) {
        if (!open) {
            if (maxOf(abs(x - downX), abs(y - downY)) < 8f * density) return
            open()
        }
        var dx = x - lastX
        var dy = y - lastY
        val now = SystemClock.uptimeMillis()
        lastX = x
        lastY = y
        // In dp for each millisecond, over the last few moves.
        speed += (hypot(dx, dy) / density / (now - lastAt).coerceAtLeast(4) - speed) * 0.4f
        lastAt = now
        // A thumb moves in a bow: what goes mostly one way should not drift the other way.
        if (abs(dx) < 0.5f * abs(dy)) dx *= 0.3f
        if (abs(dy) < 0.5f * abs(dx)) dy *= 0.3f
        val quick = ((speed - 0.12f) / 0.7f).coerceIn(0f, 1f)
        steer(dx, dy, quick, now)
        show()
    }

    /** In the text on the display, and the app's cursor follows. */
    private fun steer(dx: Float, dy: Float, quick: Float, now: Long) {
        val it = text
        if (it != null) {
            val slow = if (letters) 1.2f else 2f
            val gain = slow + (5f - slow) * quick
            val across = if (letters) it.gain(goX, goY, cursor, slow) else slow
            goX += dx * (across + (5f - across) * quick)
            goY = (goY + dy * gain).coerceIn(it.middle(0), it.middle(it.layout.lineCount - 1))
            goX = goX.coerceIn(0f, it.layout.width.toFloat())
            val next = it.nearest(goX, goY, cursor)
            if (next != cursor) {
                cursor = next
                tick(now)
                aim(it)
            }
        } else if (arrows) {
            goX += dx * (1.5f + 1.5f * quick)
            goY += dy * (1.5f + 1.5f * quick)
            step(now)
        }
    }

    private fun tick(now: Long) {
        if (now - tickedAt < 40) return
        tickedAt = now
        host.tick()
    }

    private fun aim(it: SlideText) {
        val to = cursor + it.base
        val waits = target.getAndSet(intArrayOf(if (selecting) anchor + it.base else to, to)) != null
        if (!waits) host.edit { ic ->
            val (fixed, moving) = target.getAndSet(null) ?: return@edit
            // Chrome drops the keyboard when a selection arrives with its moving end first.
            ic.setSelection(minOf(fixed, moving), maxOf(fixed, moving))
            lastAnchor = fixed
            lastFocus = moving
        }
    }

    /** One arrow key for each cell, and sliding back goes back. */
    private fun step(now: Long) {
        val toColumn = Math.round(goX / cellX)
        val toRow = Math.round(goY / (CELL_Y * density))
        val across = toColumn - column
        val down = toRow - row
        if (across == 0 && down == 0) return
        column = toColumn
        row = toRow
        tick(now)
        val shift = if (selecting) KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON else 0
        val control = if (letters) 0 else KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON
        val terminal = host.terminal
        host.edit { ic ->
            fun go(count: Int, code: Int, meta: Int, forward: Boolean) = repeat(count) {
                // At the end of its text, an app would move on to its next field or button.
                val left = if (forward) ic.getTextAfterCursor(1, 0) else ic.getTextBeforeCursor(1, 0)
                if (!terminal && left?.isEmpty() == true) return@repeat
                chord(ic, code, meta)
            }
            go(abs(down), if (down > 0) KeyEvent.KEYCODE_DPAD_DOWN else KeyEvent.KEYCODE_DPAD_UP, shift, down > 0)
            go(abs(across), if (across > 0) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT, shift or control, across > 0)
        }
    }

    /** The text around the cursor, and the end of a selection that stays. */
    private fun read(ic: InputConnection, width: Int, room: Float): Pair<SlideText, Int>? {
        var all: CharSequence? = null
        var offset = 0
        var fixed = -1
        var moving = -1
        val surrounding = if (Build.VERSION.SDK_INT >= 31) ic.getSurroundingText(MOST_TEXT, MOST_TEXT, 0) else null
        if (Build.VERSION.SDK_INT >= 31 && surrounding != null && surrounding.offset >= 0) {
            all = surrounding.text
            offset = surrounding.offset
            fixed = surrounding.selectionStart
            moving = surrounding.selectionEnd
        } else ic.getExtractedText(ExtractedTextRequest(), 0)?.let {
            all = it.text
            offset = it.startOffset
            fixed = it.selectionStart
            moving = it.selectionEnd
        }
        val text = all?.toString() ?: return null
        if (fixed !in 0..text.length || moving !in 0..text.length) return null
        if (fixed != moving && moving + offset == lastAnchor && fixed + offset == lastFocus) fixed = moving.also { moving = fixed }
        var from = (moving - MOST_TEXT).coerceAtLeast(0)
        // Not from the middle of a word.
        if (from > 0) while (from < moving && !text[from - 1].isWhitespace()) from++
        val part = text.substring(from, (moving + MOST_TEXT).coerceAtMost(text.length))
        return SlideText(part, offset + from, moving - from, letters, width, room, density) to (fixed - from).coerceIn(0, part.length)
    }

    /** Some apps take a new place for the cursor and then do nothing. Their field gets arrow keys from then on. */
    private fun check(it: SlideText) {
        val field = host.field ?: return
        val current = gesture
        val expected = it.text.substring((cursor - 20).coerceAtLeast(0), cursor)
        host.later(300) { ic ->
            val found = ic.getTextBeforeCursor(20, 0)?.toString()
            main.post {
                if (found != null && gesture == current && !host.busy && host.field == field && !found.endsWith(expected.takeLast(found.length.coerceAtLeast(1)))) distrusted = field
            }
        }
    }

    /** Returns whether it was a slide. Otherwise it was a tap. */
    fun up(x: Float, y: Float, cancelled: Boolean): Boolean {
        main.removeCallbacks(opener)
        if (!cancelled && (open || abs(x - downX) > 8f * density)) move(x, y)
        pressed = false
        val was = open
        open = false
        slide?.hide()
        val it = text
        text = null
        if (was && it != null && !selecting && cursor != it.start) check(it)
        return was
    }
}
