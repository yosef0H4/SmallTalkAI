package dev.shebang.devboard.view

import dev.shebang.devboard.glide.TapModel
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import androidx.core.view.ViewCompat
import dev.shebang.devboard.input.CtrlTool
import dev.shebang.devboard.layout.Key
import dev.shebang.devboard.layout.KeyAction
import dev.shebang.devboard.layout.KeyboardGeometry
import dev.shebang.devboard.R

enum class ShiftState { OFF, ON, LOCKED }

/**
 * The keyboard: every key drawn on a Canvas, with its own multitouch handling.
 *
 * Touch paths are kept in primitive arrays and paints/rects are preallocated, so a keystroke allocates
 * nothing on the main thread. Geometry is swapped in as a whole when the size, layout or variant changes.
 *
 * A glide is streamed to the listener while the finger moves: every recorded point with its touch time
 * (historical samples included), and, with phrase gliding on, a word boundary each time the finger dips
 * deliberately into the space bar (past its middle, or resting there).
 */
class KeyboardView(context: Context) : View(context) {

    interface Listener {
        /** Finger down on a key: feedback only. */
        fun onKeyDown(key: Key)
        /** A tap (or a click-after-hold of a non-repeating key). */
        fun onKeyTap(key: Key, shift: ShiftState)
        /** Hold-to-repeat tick. The tap on release is suppressed once this has fired. */
        /** A key that repeated was let go. */
        fun onKeyRepeated() = Unit
        fun onKeyRepeat(key: Key)
        /** Alternate chosen from the long-press popup. */
        fun onAlternate(key: Key, text: String)
        /** A touch became a glide: the points so far, x,y interleaved in [points], touch times in [times]. */
        fun onGlideStart(points: FloatArray, times: LongArray, count: Int)
        /** The next recorded point of the glide. */
        fun onGlidePoint(x: Float, y: Float, t: Long)
        /** Phrase gliding: the finger dipped into the space bar, ending one word. */
        fun onGlideBoundary()
        /** The finger lifted; [trailingSpace] when it lifted in the space bar after a dip. */
        fun onGlideEnd(x: Float, y: Float, t: Long, trailingSpace: Boolean)
        /** The glide was abandoned (touch cancelled). */
        fun onGlideCancel()
        fun onSpaceLongPress()
        /**
         * The space bar is held, or swiped along: the finger moves the cursor from here on, wherever it goes.
         * Returns false when there is nothing to do that with; [onCursorMove] then gets the swipe.
         */
        fun onSlideStart(x: Float, y: Float): Boolean = false
        fun onSlideMove(x: Float, y: Float) = Unit
        fun onSlideEnd(x: Float, y: Float, cancelled: Boolean) = Unit
        /** The mode key (#! or ABC) held down. */
        fun onModeLongPress() = Unit
        /** ?123 is held, and let go. */
        fun onModeHold() = Unit
        fun onModeRelease() = Unit
        /** Cursor drag along the space bar: +1 right, -1 left; with [select] (shift on) the selection grows. */
        fun onCursorMove(steps: Int, select: Boolean)
        /** Swiping left from backspace: [words] words before the cursor would go (0: none). */
        fun onDeleteWordsPreview(words: Int) = Unit
        /** The swipe from backspace ended: delete [words] words (0: nothing). */
        fun onDeleteWords(words: Int) = Unit
        fun onShiftChanged(state: ShiftState)
        fun onCtrlChanged(state: ShiftState) = Unit
        /** Whether a touch starting on a letter may become a glide right now (field and setting). */
        fun isGlideAllowed(): Boolean
        /** The view was laid out at a width the current geometry was not built for. */
        fun onKeyboardWidthChanged(widthPx: Int)
    }

    var listener: Listener? = null
    var geometry: KeyboardGeometry? = null
        private set
    var theme: KeyboardTheme = KeyboardTheme.current
        set(value) {
            field = value
            if (::popup.isInitialized) popup.setTheme(value)
            applyTheme()
            invalidate()
        }
    var shiftState: ShiftState = ShiftState.OFF
        private set
    var ctrlState: ShiftState = ShiftState.OFF
        private set
    val shiftHeld get() = touch.shiftHeld
    val ctrlHeld get() = touch.ctrlHeld
    var keyPreviewEnabled: Boolean
        get() = touch.keyPreviewEnabled
        set(value) {
            touch.keyPreviewEnabled = value
        }
    /** The Enter key's glyph, from what the field does with Enter. */
    var enterKind = dev.shebang.devboard.ime.EnterKind.RETURN
        set(value) {
            if (field == value) return
            field = value
            invalidate()
        }
    /** What a screen reader says for the Enter key ([dev.shebang.devboard.ime.FieldInfo.enterSpoken]). */
    @androidx.annotation.StringRes
    var enterSpoken: Int = R.string.key_enter
    var glideTrailEnabled = true
    /** Dipping into the space bar during a glide starts the next word. */
    var phraseGlideEnabled: Boolean
        get() = touch.phraseGlideEnabled
        set(value) {
            touch.phraseGlideEnabled = value
        }

    private val density = resources.displayMetrics.density
    /** The preview/alternates overlay, owned by the IME root so it can draw above the top row. */
    lateinit var popup: KeyPopup
    private val handler = Handler(Looper.getMainLooper())

    // Paints and scratch, allocated once.
    private val bgPaint = Paint()
    private val bevels = Bevels()
    private val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val hintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.RIGHT }
    private val trailPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val rect = RectF()
    private var labelSize = 0f
    private var hintSize = 0f
    private var iconSize = 0f
    /** What the key back to the letters says, and the one that changes the alphabet. */
    var lettersLabel = ""
    var languageLabel = ""
    var hintsEnabled = true
        set(value) {
            field = value
            invalidate()
        }
    var holdDelayMs: Long
        get() = touch.holdDelayMs
        set(value) { touch.holdDelayMs = value }

    /** The letters show what Ctrl does with them: small, and while it is on, instead of the letter. */
    var ctrlTools = false
        get() = field && hasCtrl
        set(value) {
            field = value
            invalidate()
        }
    private var hasCtrl = false
    /** By the key's place in the geometry. */
    private var tools = arrayOfNulls<CtrlTool>(0)
    private val toolNames = CtrlTool.entries.associateWith { context.getString(it.label) }
    private val wordName = context.getString(R.string.key_word)

    /** What the space bar says: the language, when there is more than one. */
    var spaceLabel = ""
        set(value) {
            field = value
            invalidate()
        }

    /** What touches mean: taps, holds, swipes and glides ([KeyTouch]); this View feeds it and draws. */
    private val touch: KeyTouch = KeyTouch(
        object : KeyTouch.Host {
            override val listener: Listener? get() = this@KeyboardView.listener
            override val shiftState: ShiftState get() = this@KeyboardView.shiftState
            override fun setShift(state: ShiftState) = this@KeyboardView.setShift(state)
            override val ctrlState: ShiftState get() = this@KeyboardView.ctrlState
            override fun setCtrl(state: ShiftState) {
                showCtrl(state)
                listener?.onCtrlChanged(state)
            }
            override fun now() = SystemClock.uptimeMillis()
            override fun post(timer: KeyTouch.Timer, delayMs: Long) {
                val r = timerRunnables[timer.ordinal]
                handler.removeCallbacks(r)
                handler.postDelayed(r, delayMs)
            }
            override fun cancel(timer: KeyTouch.Timer) = handler.removeCallbacks(timerRunnables[timer.ordinal])
            override fun redraw() = invalidate()
        },
        object : KeyTouch.Popup {
            override val isAlternates get() = popup.isAlternates
            override fun showPreview(key: Key, label: String) = popup.showPreview(this@KeyboardView, key, label)
            override fun showAlternates(key: Key, alternates: List<String>) = popup.showAlternates(this@KeyboardView, key, alternates)
            override fun updateSelection(x: Float, y: Float) = popup.updateSelection(x, y)
            override fun clearSelection() = popup.clearSelection()
            override fun selectedAlternate() = popup.selectedAlternate()
            override fun dismiss() = popup.dismiss()
        },
        density,
    )
    /** Shift or Ctrl, if held, was used by a key above these. */
    fun useHeld() = touch.useHeld()

    private val timerRunnables: List<Runnable> = KeyTouch.Timer.entries.map { t -> Runnable { touch.fire(t) } }

    /**
     * Where this user's taps land on the letter keys. When set, a touch on a letter key means the letter
     * whose usual landing spot is nearest, so a habitual lean (taps a little left of each key) still types
     * the key meant. Other keys go by their drawn edges.
     */
    var tapModel: TapModel?
        get() = touch.tapModel
        set(value) {
            touch.tapModel = value
        }

    /** How likely each letter a..z is next in the word being typed, weighed with where a tap landed; null: none. */
    var letterPrior: FloatArray?
        get() = touch.letterPrior
        set(value) {
            touch.letterPrior = value
        }

    /** Whether a letter tap just above the space bar may be taken as a space. */
    var spaceFromLetters: Boolean
        get() = touch.spaceFromLetters
        set(value) {
            touch.spaceFromLetters = value
        }
    /** Whether the last tap reported was a letter tap turned into a space. */
    val lastSpaceFromLetter: Boolean get() = touch.lastSpaceFromLetter

    /** Where the finger came down for the tap being reported to [Listener.onKeyTap], in view pixels. */
    val lastTapX: Float get() = touch.lastTapX
    val lastTapY: Float get() = touch.lastTapY

    /** The keys as virtual views for screen readers. */
    private val accessibility = KeyboardAccessibility(this)

    init {
        applyTheme()
        isClickable = true
        ViewCompat.setAccessibilityDelegate(this, accessibility)
    }

    /** The key a screen reader's exploring finger is on, for lift-to-type. */
    private var exploredKey: Key? = null

    // With a screen reader's explore-by-touch on, a finger arrives as hover events, which find the keys. Lifting
    // the finger on the key it is exploring types it (lift-to-type, as keyboards do for TalkBack; the screen
    // reader leaves that to the keyboard); a double tap types the focused key through the accessibility node.
    override fun dispatchHoverEvent(event: MotionEvent): Boolean {
        val am = context.getSystemService(android.view.accessibility.AccessibilityManager::class.java)
        if (am?.isTouchExplorationEnabled == true) {
            val key = geometry?.keys?.firstOrNull { !it.def.spacer && it.contains(event.x, event.y) }
            when (event.actionMasked) {
                MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> exploredKey = key
                MotionEvent.ACTION_HOVER_EXIT -> {
                    if (key != null && key === exploredKey) accessibilityTap(key)
                    exploredKey = null
                }
            }
        }
        return accessibility.dispatchHoverEvent(event) || super.dispatchHoverEvent(event)
    }

    /** A key activated through a screen reader: typed as a tap on it would type it. */
    internal fun accessibilityTap(key: Key) {
        listener?.onKeyDown(key)
        if (key.action == KeyAction.SHIFT) touch.shiftTap() else if (key.action == KeyAction.CTRL) touch.ctrlTap() else listener?.onKeyTap(key, shiftState)
    }

    private fun applyTheme() {
        bgPaint.color = theme.background
        trailPaint.color = theme.trail
    }

    fun setGeometry(g: KeyboardGeometry) {
        geometry = g
        hasCtrl = g.keys.any { it.action == KeyAction.CTRL }
        tools = Array(g.keys.size) { CtrlTool.of(g.keys[it].def.text) }
        accessibility.invalidateRoot()
        // By the row height, but no wider than the key allows: on a taller keyboard the keys grow taller, not
        // wider, and a capital "W" would reach the hint in the corner. The width caps are the proportions at
        // the default height, which they leave unchanged.
        labelSize = minOf(g.rowHeightPx * 0.42f, g.letterKeyWidth * 0.6f)
        hintSize = minOf(g.rowHeightPx * 0.22f, g.letterKeyWidth * 0.32f)
        iconSize = g.rowHeightPx * 0.44f
        labelPaint.textSize = labelSize
        hintPaint.textSize = hintSize
        labelPaint.typeface = Typeface.DEFAULT
        // The keys moved: every touch is abandoned.
        touch.geometry = g
        invalidate()
    }

    fun setShift(state: ShiftState, notify: Boolean = true) {
        if (shiftState == state) {
            // Pressing Shift under a capital the keyboard proposed makes it the user's.
            if (notify && state != ShiftState.OFF) listener?.onShiftChanged(state)
            return
        }
        shiftState = state
        if (notify) listener?.onShiftChanged(state)
        accessibility.invalidateRoot()
        invalidate()
    }

    /** Ctrl's state, from its key or from what used it up. */
    fun showCtrl(state: ShiftState) {
        if (ctrlState == state) return
        ctrlState = state
        accessibility.invalidateRoot()
        invalidate()
    }

    /** After a letter is typed with one-shot shift the keyboard returns to lowercase. Caps lock stays, and so does a held key. */
    fun releaseOneShotShift() {
        if (shiftState == ShiftState.ON && !touch.shiftHeld) setShift(ShiftState.OFF)
    }

    val isGliding: Boolean get() = touch.gliding

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        val g = geometry
        if (w > 0 && (g == null || g.widthPx != w)) listener?.onKeyboardWidthChanged(w)
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = geometry?.heightPx ?: (4 * 52 * density).toInt()
        setMeasuredDimension(w, h)
    }

    // ---- Drawing -------------------------------------------------------------------------------------

    override fun onDraw(canvas: Canvas) {
        val g = geometry ?: return
        canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), bgPaint)
        val keys = g.keys
        val shifted = shiftState != ShiftState.OFF
        for (i in keys.indices) drawKey(canvas, keys[i], shifted, if (ctrlTools) tools[i] else null)
        if (touch.gliding && glideTrailEnabled && touch.glideCount > 1) drawTrail(canvas)
    }

    private fun drawKey(canvas: Canvas, key: Key, shifted: Boolean, tool: CtrlTool?) {
        val pressed = touch.isPressed(key) || (touch.spaceArmed && key === touch.spaceKey)
        val action = key.action
        val ctrlOn = ctrlState != ShiftState.OFF
        val byCtrl = ctrlOn && (tool != null || (ctrlTools && action == KeyAction.BACKSPACE))
        val accentKey = action == KeyAction.SHIFT && shiftState == ShiftState.LOCKED
        val face = when {
            accentKey -> theme.accent
            key.def.functional -> theme.keyFunctional
            else -> theme.key
        }
        rect.set(key.left, key.top, key.right, key.bottom)
        val l = Math.round(key.left)
        val t = Math.round(key.top)
        val r = Math.round(key.right)
        val b = Math.round(key.bottom)
        if (pressed || (action == KeyAction.CTRL && ctrlOn)) {
            bevels.pressed(canvas, theme, l, t, r, b, if (accentKey) face else theme.keyPressed)
            // What stands on a key goes in with it.
            rect.offset(theme.line.toFloat(), theme.line.toFloat())
        } else bevels.raised(canvas, theme, l, t, r, b, face)

        if (byCtrl) {
            drawTool(canvas, tool?.icon ?: KeyIcon.BACKSPACE, tool?.let(toolNames::get) ?: wordName)
            return
        }
        val fg = when {
            action == KeyAction.CTRL -> theme.hint
            accentKey -> theme.onAccent
            else -> theme.keyText
        }
        when (action) {
            KeyAction.BACKSPACE -> {
                drawIcon(canvas, KeyIcon.BACKSPACE, fg)
                if (ctrlTools && hintsEnabled) {
                    labelPaint.color = theme.hint
                    labelPaint.textSize = hintSize * 0.9f
                    canvas.drawText(wordName, rect.left + 3 * density + labelPaint.measureText(wordName) / 2, rect.top + hintSize + density, labelPaint)
                }
            }
            // An icon for what Enter does here, never a word: the user's choice.
            KeyAction.ENTER -> drawIcon(canvas, KeyIcons.enterFor(enterKind), fg)
            KeyAction.EMOJI -> drawIcon(canvas, KeyIcon.EMOJI, fg)
            KeyAction.PREVIOUS -> drawIcon(canvas, KeyIcon.KEYBOARD, fg)
            KeyAction.SHIFT -> drawIcon(canvas, when (shiftState) {
                ShiftState.OFF -> KeyIcon.SHIFT
                ShiftState.ON -> KeyIcon.SHIFT_ON
                ShiftState.LOCKED -> KeyIcon.SHIFT_LOCK
            }, fg)
            KeyAction.SPACE -> if (spaceLabel.isEmpty()) drawIcon(canvas, KeyIcon.SPACE, theme.keyTextSecondary)
                else drawLabel(canvas, spaceLabel, theme.keyTextSecondary, 0.62f)
            else -> {
                val label = when {
                    action == KeyAction.MODE_TEXT && lettersLabel.isNotEmpty() -> lettersLabel
                    action == KeyAction.LANGUAGE -> languageLabel
                    shifted -> key.shiftedLabel
                    else -> key.label
                }
                if ('\n' in label) {
                    drawLines(canvas, label, fg)
                    return
                }
                val scale = if (label.length > 1) (if (action == KeyAction.CTRL || key.keyCode != 0) 0.6f else 0.7f) else 1f
                drawLabel(canvas, label, fg, scale)
                // Letters show their first alternate. Shifted, a
                // letter's long-press row is its capital accents, so the hint is the first of those (B53).
                if (hintsEnabled && key.alternates.isNotEmpty() && key.letter != 0.toChar()) {
                    hintPaint.color = theme.keyTextSecondary
                    val hint = if (shifted && key.letter != 0.toChar()) key.shiftedAlternates[0] else key.alternates[0]
                    canvas.drawText(hint, rect.right - 4 * density, rect.top + hintSize + 2 * density, hintPaint)
                }
                if (hintsEnabled && tool != null) KeyIcons.draw(canvas, tool.icon, theme.hint, hintSize * 1.15f, rect.left + 3 * density + hintSize * 0.55f, rect.top + 3 * density + hintSize * 0.55f)
            }
        }
    }

    /** What a key does with Ctrl: its picture, and the word for it below. */
    private fun drawTool(canvas: Canvas, icon: KeyIcon, name: String) {
        val size = iconSize * 0.86f
        KeyIcons.draw(canvas, icon, theme.hint, size, rect.centerX(), rect.top + rect.height() * 0.38f)
        labelPaint.color = theme.hint
        labelPaint.textSize = hintSize
        val wide = labelPaint.measureText(name)
        if (wide > rect.width() - 4 * density) labelPaint.textSize = hintSize * (rect.width() - 4 * density) / wide
        canvas.drawText(name, rect.centerX(), rect.bottom - rect.height() * 0.14f, labelPaint)
    }

    /** Two short lines, for the number pad's key. */
    private fun drawLines(canvas: Canvas, label: String, color: Int) {
        labelPaint.color = color
        labelPaint.textSize = labelSize * 0.62f
        val line = labelPaint.textSize * 1.05f
        val (above, below) = label.split('\n')
        val middle = rect.centerY() - (labelPaint.descent() + labelPaint.ascent()) / 2f
        canvas.drawText(above, rect.centerX(), middle - line / 2, labelPaint)
        canvas.drawText(below, rect.centerX(), middle + line / 2, labelPaint)
    }

    /** A label centred on the key face in [rect]. */
    private fun drawLabel(canvas: Canvas, label: String, color: Int, scale: Float) {
        labelPaint.color = color
        labelPaint.textSize = labelSize * scale
        val baseline = rect.centerY() - (labelPaint.descent() + labelPaint.ascent()) / 2f
        canvas.drawText(label, rect.centerX(), baseline, labelPaint)
    }

    private fun drawIcon(canvas: Canvas, icon: KeyIcon, color: Int) =
        KeyIcons.draw(canvas, icon, color, iconSize, rect.centerX(), rect.centerY())

    private fun drawTrail(canvas: Canvas) {
        // Newest segments are wide and opaque, older ones fade out.
        val n = touch.glideCount
        val glidePoints = touch.glidePoints
        val visible = minOf(n, TRAIL_SEGMENTS)
        val start = n - visible
        val maxWidth = 7 * density
        for (i in start + 1 until n) {
            val t = (i - start).toFloat() / visible
            trailPaint.alpha = (255 * t * t).toInt().coerceIn(0, 255)
            trailPaint.strokeWidth = maxWidth * (0.3f + 0.7f * t)
            canvas.drawLine(glidePoints[2 * i - 2], glidePoints[2 * i - 1], glidePoints[2 * i], glidePoints[2 * i + 1], trailPaint)
        }
    }

    // ---- Touch ---------------------------------------------------------------------------------------

    override fun performClick(): Boolean {
        super.performClick()
        return true
    }

    @Suppress("ClickableViewAccessibility") // Keys are drawn, not child views; taps are reported through the listener.
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (geometry == null) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val idx = event.actionIndex
                touch.down(event.getPointerId(idx), event.getX(idx), event.getY(idx), event.eventTime)
            }
            MotionEvent.ACTION_MOVE -> {
                for (i in 0 until event.pointerCount) {
                    val id = event.getPointerId(i)
                    // Touchscreens report faster than the display: batched samples keep the path and its timing.
                    for (h in 0 until event.historySize) {
                        touch.move(id, event.getHistoricalX(i, h), event.getHistoricalY(i, h), event.getHistoricalEventTime(h))
                    }
                    touch.move(id, event.getX(i), event.getY(i), event.eventTime)
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val idx = event.actionIndex
                touch.up(event.getPointerId(idx), event.getX(idx), event.getY(idx), event.eventTime)
            }
            MotionEvent.ACTION_CANCEL -> touch.cancel()
        }
        return true
    }

    fun cancelAllTouches() = touch.cancel()

    override fun onDetachedFromWindow() {
        cancelAllTouches()
        super.onDetachedFromWindow()
    }

    companion object {
        private const val TRAIL_SEGMENTS = 60
        /** How long backspace is held before it deletes whole words. */
    }
}
