package ai.smalltalk.android

import android.animation.ValueAnimator
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable
import android.icu.text.BreakIterator
import android.os.SystemClock
import android.text.Layout
import android.text.SpannableString
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.style.LeadingMarginSpan
import android.text.style.LineHeightSpan
import kotlin.math.abs

/** In dp, and not in sp: the text is large already. */
private val SIZES = listOf(26f, 23f, 20f, 18f)
/** Smaller than this only to keep a line of the text on one line. */
private const val SMALLEST = 15f
private const val GROW_MS = 110f

/**
 * The text around the cursor as the display shows it, and the places in it where a slide can stop: before each word and at the end of each
 * paragraph, or at every letter. [start] is where the cursor was, which always stays a stop, so sliding
 * back undoes the way. [base] is where [text] begins in the field.
 */
class SlideText(val text: String, val base: Int, val start: Int, letters: Boolean, width: Int, room: Float, private val density: Float) {
    val paint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    /**
     * Only the real ends of lines are known, not where the app wraps them. So each line stays on one line
     * where that is readable, and the parts of a longer one stand close together and further in. A few
     * words are set large. A long text scrolls instead of shrinking.
     */
    val layout: StaticLayout = run {
        paint.textSize = SMALLEST * density
        val widest = text.split('\n').map { Layout.getDesiredWidth(it, paint) }.filter { it <= width }.maxOrNull() ?: 0f
        val most = if (widest > 0f) SMALLEST * width / widest * 0.99f else SIZES.first()
        val sizes = if (text.length > 400) SIZES.takeLast(1) else SIZES
        sizes.firstNotNullOfOrNull { size -> set(minOf(size, most), width).takeIf { it.height <= room } }
            ?: set(minOf(SIZES.last(), most.coerceAtLeast(SMALLEST)), width)
    }

    private fun set(size: Float, width: Int): StaticLayout {
        paint.textSize = size * density
        val spaced = SpannableString(text)
        if ('\n' in text) {
            spaced.setSpan(LeadingMarginSpan.Standard(0, (18f * density).toInt()), 0, text.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
            spaced.setSpan(LineHeightSpan { it, _, end, _, _, metrics ->
                if (end > 0 && it[end - 1] == '\n') {
                    metrics.descent += (5f * density).toInt()
                    metrics.bottom += (5f * density).toInt()
                }
            }, 0, text.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
        }
        return StaticLayout.Builder.obtain(spaced, 0, text.length, paint, width.coerceAtLeast(1))
            .setLineSpacing((if ('\n' in text) 2f else 6f) * density, 1f).setIncludePad(false)
            .setTextDirection(TextDirectionHeuristics.FIRSTSTRONG_LTR).build()
    }

    private val stops: IntArray = sortedSetOf(0, start, text.length).apply {
        if (letters) {
            val each = BreakIterator.getCharacterInstance().apply { setText(text) }
            var at = each.first()
            while (at != BreakIterator.DONE) { add(at); at = each.next() }
        } else for (i in 1 until text.length) {
            if (text[i] == '\n' || !text[i].isWhitespace() && text[i - 1].isWhitespace()) add(i)
        }
    }.toIntArray()

    fun x(at: Int) = layout.getPrimaryHorizontal(at)
    fun line(at: Int) = layout.getLineForOffset(at)
    fun middle(line: Int) = (layout.getLineTop(line) + layout.getLineBaseline(line) + 4f * density) / 2f

    /** The stop nearest to a point. The one it is at holds on a little, so that nothing flickers between two. */
    fun nearest(toX: Float, toY: Float, from: Int): Int {
        val old = line(from)
        val slack = 5f * density
        val room = 9f * density
        val line = if (toY > layout.getLineTop(old) - room && toY < layout.getLineBottom(old) + room) old
            else layout.getLineForVertical(toY.toInt())
        // A word longer than a line leaves lines without a stop.
        for (away in 0 until layout.lineCount) for (each in intArrayOf(line - away, line + away)) {
            if (each !in 0 until layout.lineCount) continue
            var best = -1
            var least = Float.MAX_VALUE
            val found = stops.binarySearch(layout.getLineStart(each))
            for (i in (if (found < 0) -found - 1 else found) until stops.size) {
                val stop = stops[i]
                if (stop >= layout.getLineEnd(each) && each < layout.lineCount - 1) break
                val far = abs(x(stop) - toX) - if (stop == from) slack else 0f
                if (far < least) {
                    least = far
                    best = stop
                }
            }
            if (best >= 0) return best
        }
        return from
    }
}

/**
 * Over the keys during a hold on Space. The display grows down to the row of the Space key and holds the text, with a pointer that
 * goes the way of the finger and the cursor at the place nearest to it. The finger has the row below, which
 * it may leave, so it covers nothing. An app that shares no text gets arrow keys, one for each cell of a grid.
 */
class CursorSlide(private val palette: Palette, private val density: Float) : Drawable() {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val path = Path()
    private val unit = maxOf(1f, density.coerceAtMost(3f) * 0.75f)
    private val screen = Bevel(palette, palette.screen, unit).apply { sunken = true }
    private val pad = Bevel(palette, palette.raised, unit).apply { sunken = true }
    private var rowTop = 0f
    private var rowBottom = 0f
    private var small = 0f
    private var shown = false
    private var text: SlideText? = null
    private var grid = false
    private var cellX = 0f
    private var cellY = 0f
    private var cursor = 0
    private var anchor = 0
    private var goX = 0f
    private var goY = 0f
    private var scroll = 0f
    private var grownAt = 0L
    private val step = Runnable { invalidateSelf() }

    private val side get() = 2f * density
    private val margin get() = 12f * density
    private val low get() = rowTop - 4f * density
    val textWidth get() = (bounds.width() - 2 * side - 2 * margin).toInt()
    val textHeight get() = low - 2 * margin

    /** The row of the Space key, and the height of the display before it grows. */
    fun stand(rowTop: Float, rowBottom: Float, small: Float) {
        this.rowTop = rowTop
        this.rowBottom = rowBottom
        this.small = small
    }

    /** [goX] and [goY] are the pointer in the text. */
    fun show(text: SlideText, goX: Float, goY: Float, cursor: Int, anchor: Int) {
        val fresh = this.text !== text
        if (fresh && this.text == null) grownAt = SystemClock.uptimeMillis()
        this.text = text
        this.cursor = cursor
        this.anchor = anchor
        this.goX = goX
        this.goY = goY
        // The page stands still while the pointer is well inside of it.
        val most = (text.layout.height - textHeight).coerceAtLeast(0f)
        val edge = textHeight * 0.22f
        scroll = if (fresh) goY - textHeight / 2 else scroll.coerceIn(goY - textHeight + edge, goY - edge)
        scroll = scroll.coerceIn(0f, most)
        shown = true
        invalidateSelf()
    }

    fun showGrid(goX: Float, goY: Float, cellX: Float, cellY: Float) {
        if (!grid) grownAt = SystemClock.uptimeMillis()
        grid = true
        this.goX = goX
        this.goY = goY
        this.cellX = cellX
        this.cellY = cellY
        shown = true
        invalidateSelf()
    }

    fun hide() {
        shown = false
        text = null
        grid = false
        invalidateSelf()
    }

    override fun draw(canvas: Canvas) {
        if (!shown) return
        val width = bounds.width().toFloat()
        paint.color = palette.paper
        canvas.drawRect(0f, 0f, width, bounds.height().toFloat(), paint)
        val now = SystemClock.uptimeMillis()
        val part = if (ValueAnimator.areAnimatorsEnabled()) ((now - grownAt) / GROW_MS).coerceIn(0f, 1f) else 1f
        if (part < 1f) scheduleSelf(step, now + 8)
        val bottom = small + (low - small) * (1f - (1f - part) * (1f - part))
        screen.setBounds(side.toInt(), 0, (width - side).toInt(), bottom.toInt())
        screen.draw(canvas)
        canvas.save()
        canvas.clipRect(side + 2 * unit, 2 * unit, width - side - 2 * unit, bottom - 2 * unit)
        text?.let {
            canvas.translate(side + margin, margin - scroll)
            words(canvas, it)
        } ?: run {
            canvas.translate(width / 2 - goX, low / 2 - goY)
            cells(canvas)
        }
        canvas.restore()
        finger(canvas, width)
    }

    /** Where the finger is to move. */
    private fun finger(canvas: Canvas, width: Float) {
        pad.setBounds(side.toInt(), rowTop.toInt(), (width - side).toInt(), rowBottom.toInt())
        pad.draw(canvas)
        paint.color = palette.line
        paint.alpha = 150
        val gap = 14f * density
        val middle = (rowTop + rowBottom) / 2
        val across = ((width / 2 - margin) / gap).toInt()
        for (column in -across..across) for (row in -1..1)
            canvas.drawCircle(width / 2 + column * gap, middle + row * gap, 1.25f * density, paint)
    }

    private fun words(canvas: Canvas, text: SlideText) {
        val layout = text.layout
        if (anchor != cursor) {
            path.rewind()
            layout.getSelectionPath(minOf(anchor, cursor), maxOf(anchor, cursor), path)
            paint.color = palette.screenInk
            paint.alpha = 75
            canvas.drawPath(path, paint)
        }
        text.paint.color = palette.screenInk
        layout.draw(canvas)
        // The pointer goes with the finger and is faint. The cursor is where letting go leaves it.
        val half = text.paint.textSize * 0.62f
        paint.color = palette.pointer
        paint.alpha = 95
        canvas.drawRect(goX - 2f * density, goY - half, goX + 2f * density, goY + half, paint)
        caret(canvas, text.x(cursor), text.middle(text.line(cursor)), half)
    }

    private fun cells(canvas: Canvas) {
        paint.color = palette.screenInk
        paint.alpha = 130
        val column = Math.round(goX / cellX)
        val row = Math.round(goY / cellY)
        for (across in column - 16..column + 16) for (down in row - 10..row + 10) canvas.drawCircle(across * cellX, down * cellY, 1.5f * density, paint)
        caret(canvas, column * cellX, row * cellY, 12f * density)
    }

    private fun caret(canvas: Canvas, x: Float, y: Float, half: Float) {
        paint.color = palette.screen
        canvas.drawRect(x - 3f * density, y - half - density, x + 3f * density, y + half + density, paint)
        paint.color = palette.pointer
        canvas.drawRect(x - 2f * density, y - half, x + 2f * density, y + half, paint)
    }

    override fun setAlpha(alpha: Int) {}
    override fun setColorFilter(colorFilter: ColorFilter?) {}
    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.TRANSLUCENT
}
