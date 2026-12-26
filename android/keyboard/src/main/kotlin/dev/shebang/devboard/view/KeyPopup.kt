package dev.shebang.devboard.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.os.SystemClock
import android.view.View
import dev.shebang.devboard.layout.Key

/**
 * Key-press preview and long-press alternates, drawn by one overlay view that covers the whole IME window
 * (strip and keyboard). Nothing is created per tap: no PopupWindow, no child views, no allocation.
 *
 * A pressed key grows out of the row to twice its height, with its letter above the finger, and is gone at once when it
 * is let go. The alternates sit just above the key, overlapping its upper part so that the top row's still fit
 * inside the strip's height rather than needing a window of its own.
 */
class KeyPopup(context: Context) : View(context) {
    private var theme: KeyboardTheme? = null

    /** The key that is down, in this view's coordinates, what stands on it, and since when. */
    private val pressed = RectF()
    private var label: String? = null
    private var from = 0L
    private var alternates: List<String>? = null
    private var selected = 0
    private var cellWidth = 0f
    private var grid = AlternatesGrid(1, 1)
    /** One row's height: the whole popup's for a preview or a single row of alternates. */
    private var rowHeight = 0f
    private val rect = RectF()
    /** The key whose alternates show. */
    private val held = RectF()
    private val cell = RectF()
    private val bevels = Bevels()
    private val hi = Paint()
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val density = context.resources.displayMetrics.density
    private val anchorLocation = IntArray(2)
    private val ownLocation = IntArray(2)
    private var showing = false

    init {
        isClickable = false
        isFocusable = false
    }

    val isShowing: Boolean get() = showing
    val isAlternates: Boolean get() = showing && alternates != null

    fun setTheme(t: KeyboardTheme) {
        theme = t
        hi.color = t.pressed
        text.color = t.popupText
        invalidate()
    }

    fun showPreview(anchor: View, key: Key, label: String) {
        alternates = null
        locate(anchor)
        pressed.set(key.left, key.top, key.right, key.bottom)
        pressed.offset(offsetX, offsetY)
        this.label = label
        from = SystemClock.uptimeMillis()
        showing = true
        invalidate()
    }

    private fun locate(anchor: View) {
        anchor.getLocationInWindow(anchorLocation)
        getLocationInWindow(ownLocation)
        offsetX = (anchorLocation[0] - ownLocation[0]).toFloat()
        offsetY = (anchorLocation[1] - ownLocation[1]).toFloat()
    }

    /**
     * Shows [alternates] in a row, the first one above the key and selected, the others to the right of it and then to the
     * left: beside the edge there is no room on the right. A row wider than the keyboard wraps into
     * rows stacked upwards, the first alternates in the one nearest the key: the full stop's 18 ran off the
     * screen, and @ and the symbols after it could not be reached (B38).
     */
    fun showAlternates(anchor: View, key: Key, alternates: List<String>) {
        this.alternates = alternates
        selected = 0
        cellWidth = maxOf(key.width, 40 * density)
        val columns = AlternatesGrid.fitting(alternates.size, cellWidth, anchor.width.toFloat()).columns
        val w = cellWidth * columns
        var left = key.left
        if (left + w > anchor.width) left = (anchor.width - w).coerceAtLeast(0f)
        grid = AlternatesGrid(alternates.size, columns, home = ((key.centerX - left) / cellWidth).toInt())
        place(anchor, key, w, left, grid.rows)
    }

    /** Highlights no alternate: letting go then picks none ([selectedAlternate] is null). */
    fun clearSelection() {
        if (alternates == null || selected < 0) return
        selected = -1
        invalidate()
    }

    /** Updates the highlighted alternate from a point in anchor (keyboard) space: its column, and its row upwards. */
    fun updateSelection(anchorX: Float, anchorY: Float) {
        if (alternates == null) return
        val column = ((anchorX + offsetX - rect.left) / cellWidth).toInt()
        val rowUp = ((rect.bottom - (anchorY + offsetY)) / rowHeight).toInt()
        val i = grid.indexAt(column, rowUp)
        if (i != selected) {
            selected = i
            invalidate()
        }
    }

    fun selectedAlternate(): String? = if (selected < 0) null else alternates?.getOrNull(selected)

    private var offsetX = 0f
    private var offsetY = 0f

    private fun place(anchor: View, key: Key, w: Float, anchorLeft: Float, rows: Int) {
        label = null
        locate(anchor)
        held.set(key.left, key.top, key.right, key.bottom)
        held.offset(offsetX, offsetY)
        rowHeight = key.height * 1.15f
        // Bottom edge a third of the way down the key, so the top row's popup stays inside the window.
        val bottom = offsetY + key.top + key.height * 0.35f
        var top = bottom - rowHeight * rows
        if (top < 0f) top = 0f
        rect.set(anchorLeft + offsetX, top, anchorLeft + offsetX + w, bottom)
        showing = true
        invalidate()
    }

    fun dismiss() {
        if (!showing) return
        showing = false
        alternates = null
        label = null
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val t = theme ?: return
        label?.let { drawPress(canvas, t, it) }
        val alts = alternates ?: return
        // The key and what came out of it are one: its own letter would stand there twice.
        bevels.raised(canvas, t, Math.round(held.left), Math.round(held.top), Math.round(held.right), Math.round(held.bottom), t.pressed)
        bevels.raised(canvas, t, Math.round(rect.left), Math.round(rect.top), Math.round(rect.right), Math.round(rect.bottom), t.popup)
        text.textSize = rowHeight * 0.42f
        val centring = (text.descent() + text.ascent()) / 2f
        for (i in alts.indices) {
            val left = rect.left + grid.column(i) * cellWidth
            val cellBottom = rect.bottom - grid.rowUp(i) * rowHeight
            if (i == selected) {
                val inset = 2f * t.line
                cell.set(left + inset, cellBottom - rowHeight + inset, left + cellWidth - inset, cellBottom - inset)
                canvas.drawRect(cell, hi)
                text.color = t.onPressed
            } else {
                text.color = t.popupText
            }
            canvas.drawText(alts[i], left + cellWidth / 2f, cellBottom - rowHeight / 2f - centring, text)
        }
    }

    private fun drawPress(canvas: Canvas, t: KeyboardTheme, label: String) {
        // Most of the way at once, as a fast typist sees only a few frames of it.
        val out = if (ValueAnimator.areAnimatorsEnabled()) ease((SystemClock.uptimeMillis() - from) / GROW_MS) else 1f
        val key = pressed
        val top = (key.top - key.height() * RISE * (START + (1 - START) * out)).coerceAtLeast(0f)
        bevels.raised(canvas, t, Math.round(key.left), Math.round(top), Math.round(key.right), Math.round(key.bottom), t.pressed)
        text.color = t.onPressed
        text.textSize = key.height() * 0.5f
        val wide = text.measureText(label)
        if (wide > key.width() * 0.9f) text.textSize *= key.width() * 0.9f / wide
        canvas.drawText(label, key.centerX(), top + key.height() * 0.5f - (text.descent() + text.ascent()) / 2f, text)
        if (out < 1f) postInvalidateOnAnimation()
    }

    private fun ease(x: Float): Float {
        val left = 1 - x.coerceIn(0f, 1f)
        return 1 - left * left * left
    }

    private companion object {
        const val GROW_MS = 50f
        /** How far a key is out in its first frame, and how far it comes out, in heights of the key. */
        const val START = 0.6f
        const val RISE = 1.05f
    }
}

/**
 * How [count] long-press alternates are laid out: [columns] cells a row, the rows stacked upwards from the one
 * nearest the key, which holds the first ones. Each row begins in column [home], goes on to its right, and then to its left. Kept apart from the view so it can be tested.
 */
internal class AlternatesGrid(val count: Int, val columns: Int, home: Int = 0) {
    private val home = home.coerceIn(0, columns - 1)
    val rows: Int = (count + columns - 1) / columns

    fun column(i: Int) = (i % columns).let { if (it < columns - home) home + it else columns - 1 - it }

    /** The row of alternate [i], counted upwards from the key's. */
    fun rowUp(i: Int) = i / columns

    /** The alternate under [column] in row [rowUp] (each clamped to the grid; past a short top row's end, its last). */
    fun indexAt(column: Int, rowUp: Int): Int {
        val r = rowUp.coerceIn(0, rows - 1)
        val c = column.coerceIn(0, columns - 1)
        return (r * columns + if (c >= home) c - home else columns - 1 - c).coerceAtMost(count - 1)
    }

    companion object {
        /** As many [cellWidth] cells a row as fit in [width], in as few rows as that allows. */
        fun fitting(count: Int, cellWidth: Float, width: Float): AlternatesGrid {
            val fit = if (cellWidth > 0f) (width / cellWidth).toInt() else count
            return AlternatesGrid(maxOf(count, 1), fit.coerceIn(1, maxOf(count, 1)))
        }
    }
}
