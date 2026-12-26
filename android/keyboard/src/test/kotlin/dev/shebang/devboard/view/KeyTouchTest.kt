package dev.shebang.devboard.view

import dev.shebang.devboard.ime.Lang
import dev.shebang.devboard.ime.LayoutRepository
import dev.shebang.devboard.layout.FieldVariant
import dev.shebang.devboard.layout.Key
import dev.shebang.devboard.layout.KeyAction
import dev.shebang.devboard.layout.KeyboardGeometry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** The keyboard's touch logic without a View (R26): touches in, what they mean out. */
class KeyTouchTest {
    private val layout = LayoutRepository { File("src/main/assets/$it").readText() }.apply { ctrlKey = true }.text(Lang.ENGLISH)
    private val geometry = KeyboardGeometry(layout, FieldVariant.PLAIN, 1080, 4 * 156, false, 12f, 20f, 1)

    private val symbols = KeyboardGeometry(LayoutRepository { File("src/main/assets/$it").readText() }.symbols(Lang.ENGLISH, LayoutRepository.Page.SYMBOLS),
        FieldVariant.PLAIN, 1080, 4 * 156, false, 12f, 20f, 2)

    private val events = ArrayList<String>()
    private var clock = 1_000L
    private var shift = ShiftState.OFF
    private var ctrl = ShiftState.OFF
    /** What Ctrl was said to be, and whether its key was down then. */
    private val ctrlSaid = ArrayList<Pair<ShiftState, Boolean>>()
    /** The app has a display for moving the cursor. */
    private var slides = false
    private var glideAllowed = true
    private val pending = HashMap<KeyTouch.Timer, Long>()

    private val listener = object : KeyboardView.Listener {
        override fun onKeyDown(key: Key) = Unit
        override fun onKeyTap(key: Key, shift: ShiftState) { events += "tap ${if (shift == ShiftState.OFF) name(key) else name(key).uppercase()}" }
        override fun onKeyRepeat(key: Key) { events += "repeat ${name(key)}" }
        override fun onAlternate(key: Key, text: String) { events += "alternate $text" }
        override fun onGlideStart(points: FloatArray, times: LongArray, count: Int) { events += "glide start" }
        override fun onGlidePoint(x: Float, y: Float, t: Long) = Unit
        override fun onGlideBoundary() { events += "glide boundary" }
        override fun onGlideEnd(x: Float, y: Float, t: Long, trailingSpace: Boolean) { events += "glide end" + if (trailingSpace) " with space" else "" }
        override fun onGlideCancel() { events += "glide cancel" }
        override fun onSpaceLongPress() { events += "space hold" }
        override fun onSlideStart(x: Float, y: Float) = slides.also { if (it) events += "slide" }
        override fun onSlideEnd(x: Float, y: Float, cancelled: Boolean) { events += "slide end" }
        override fun onCursorMove(steps: Int, select: Boolean) { events += "cursor $steps" }
        override fun onDeleteWordsPreview(words: Int) { events += "preview $words" }
        override fun onDeleteWords(words: Int) { events += "delete $words" }
        override fun onShiftChanged(state: ShiftState) = Unit
        override fun onModeHold() {
            events += "symbols"
            touch.geometry = symbols
        }
        override fun onModeRelease() {
            events += "letters"
            touch.geometry = geometry
        }
        override fun isGlideAllowed() = glideAllowed
        override fun onKeyboardWidthChanged(widthPx: Int) = Unit
    }

    private val popup = object : KeyTouch.Popup {
        var alternates: List<String>? = null
        var selected = -1
        override val isAlternates get() = alternates != null
        override fun showPreview(key: Key, label: String) = Unit
        override fun showAlternates(key: Key, alternates: List<String>) {
            this.alternates = alternates
            selected = 0
            events += "alternates ${alternates.joinToString(" ")}"
        }
        /** The one that is where the finger is. */
        var under = 0
        override fun updateSelection(x: Float, y: Float) { selected = under }
        override fun clearSelection() { selected = -1 }
        override fun selectedAlternate() = alternates?.getOrNull(selected)
        override fun dismiss() {
            alternates = null
            selected = -1
        }
    }

    private val touch: KeyTouch = KeyTouch(
        object : KeyTouch.Host {
            override val listener get() = this@KeyTouchTest.listener
            override val shiftState get() = shift
            override fun setShift(state: ShiftState) { shift = state }
            override val ctrlState get() = ctrl
            override fun setCtrl(state: ShiftState) {
                ctrl = state
                ctrlSaid += state to touch.ctrlHeld
            }
            override fun now() = clock
            override fun post(timer: KeyTouch.Timer, delayMs: Long) { pending[timer] = clock + delayMs }
            override fun cancel(timer: KeyTouch.Timer) { pending.remove(timer) }
            override fun redraw() = Unit
        },
        popup,
        density = 3f,
    ).also { it.geometry = geometry }

    private fun name(key: Key) = if (key.letter != 0.toChar()) key.letter.toString() else key.action.name.lowercase()
    private fun letter(c: Char) = geometry.letterKey(c)!!
    private fun action(a: KeyAction) = geometry.keys.first { it.action == a }

    /** Lets [ms] pass, firing the timers that fall due, in order. */
    private fun pass(ms: Long) {
        val end = clock + ms
        while (true) {
            val next = pending.entries.filter { it.value <= end }.minByOrNull { it.value } ?: break
            pending.remove(next.key)
            clock = next.value
            touch.fire(next.key)
        }
        clock = end
    }

    private fun down(k: Key, id: Int = 0) = touch.down(id, k.centerX, k.centerY, clock)
    private fun moveTo(x: Float, y: Float, id: Int = 0) {
        clock += 16
        touch.move(id, x, y, clock)
    }
    private fun up(x: Float, y: Float, id: Int = 0) {
        clock += 16
        touch.up(id, x, y, clock)
    }
    private fun tap(k: Key, id: Int = 0) {
        down(k, id)
        pass(60)
        touch.up(id, k.centerX, k.centerY, clock)
    }

    /** Slides from [from] to [to] in small steps, as a finger reports it. */
    private fun slide(fromX: Float, fromY: Float, toX: Float, toY: Float, steps: Int = 10) {
        for (i in 1..steps) moveTo(fromX + (toX - fromX) * i / steps, fromY + (toY - fromY) * i / steps)
    }

    @Test
    fun aTapTypesItsKeyWhereItCameDown() {
        val e = letter('e')
        tap(e)
        assertEquals(listOf("tap e"), events)
        assertEquals(e.centerX, touch.lastTapX, 0f)
    }

    @Test
    fun aSecondFingerTypesTheFirstKeyAtOnce() {
        down(letter('a'), id = 0)
        down(letter('b'), id = 1)
        assertEquals(listOf("tap a"), events)
        up(letter('b').centerX, letter('b').centerY, id = 1)
        // The first finger lifting later types nothing more.
        up(letter('a').centerX, letter('a').centerY, id = 0)
        assertEquals(listOf("tap a", "tap b"), events)
    }

    @Test
    fun holdingALetterPicksWhatItsCornerShows() {
        val e = letter('e')
        down(e)
        pass(KeyTouch.LONG_PRESS_MS)
        up(e.centerX, e.centerY)
        assertEquals("alternate 3", events.last())
    }

    @Test
    fun aHeldKeyWritesItsFirstSymbolUntilTheFingerReallyMoves() {
        val p = letter('p')
        down(p)
        pass(KeyTouch.LONG_PRESS_MS)
        popup.under = 1
        moveTo(p.centerX - 5, p.centerY + 5)
        up(p.centerX - 5, p.centerY + 5)
        assertEquals("alternate 0", events.last())
        down(p)
        pass(KeyTouch.LONG_PRESS_MS)
        moveTo(p.centerX - p.width, p.centerY)
        up(p.centerX - p.width, p.centerY)
        assertEquals("alternate }", events.last())
    }

    @Test
    fun backDownOutOfTheAlternatesTypesTheKeyItself() {
        val e = letter('e')
        down(e)
        pass(KeyTouch.LONG_PRESS_MS)
        // Up into the row, then back down onto the key.
        moveTo(e.centerX, e.top + e.height * 0.1f)
        moveTo(e.centerX, e.top + e.height * 0.9f)
        up(e.centerX, e.top + e.height * 0.9f)
        assertEquals("tap e", events.last())
    }

    @Test
    fun aSlideAcrossLettersIsAGlideNotATap() {
        val q = letter('q')
        val t = letter('t')
        down(q)
        slide(q.centerX, q.centerY, t.centerX, t.centerY)
        assertTrue(touch.gliding)
        up(t.centerX, t.centerY)
        assertEquals(listOf("glide start", "glide end"), events)
        assertFalse(touch.gliding)
    }

    @Test
    fun whereGlidingIsOffASlideIsTheTapItStartedOn() {
        glideAllowed = false
        val q = letter('q')
        val t = letter('t')
        down(q)
        slide(q.centerX, q.centerY, t.centerX, t.centerY)
        up(t.centerX, t.centerY)
        assertEquals(listOf("tap q"), events)
    }

    @Test
    fun aGlideOwnsTheKeyboardUntilItEnds() {
        val q = letter('q')
        val t = letter('t')
        down(q)
        slide(q.centerX, q.centerY, t.centerX, t.centerY)
        down(letter('m'), id = 1)
        up(letter('m').centerX, letter('m').centerY, id = 1)
        up(t.centerX, t.centerY)
        assertEquals(listOf("glide start", "glide end"), events)
    }

    @Test
    fun cancellingAGlideTellsTheListener() {
        val q = letter('q')
        val t = letter('t')
        down(q)
        slide(q.centerX, q.centerY, t.centerX, t.centerY)
        touch.cancel()
        assertEquals(listOf("glide start", "glide cancel"), events)
    }

    @Test
    fun swipingLeftFromBackspaceDeletesWords() {
        val del = action(KeyAction.BACKSPACE)
        val kw = geometry.letterKeyWidth
        down(del)
        slide(del.centerX, del.centerY, del.centerX - kw * 2.5f, del.centerY)
        up(del.centerX - kw * 2.5f, del.centerY)
        val previews = events.filter { it.startsWith("preview") }
        assertTrue(previews.isNotEmpty())
        assertEquals("delete ${previews.last().removePrefix("preview ")}", events.last())
        assertFalse(events.any { it.startsWith("tap") })
    }

    @Test
    fun aTouchFromBackspaceThatLeavesItsRowDeletesNothing() {
        // B16: a glide that began just beside a letter, on backspace, deleted words.
        val del = action(KeyAction.BACKSPACE)
        val kw = geometry.letterKeyWidth
        down(del)
        slide(del.centerX, del.centerY, del.centerX - kw * 2f, del.centerY)
        assertTrue(events.any { it.startsWith("preview") && it != "preview 0" })
        slide(del.centerX - kw * 2f, del.centerY, del.centerX - kw * 3f, del.centerY - del.height * 1.2f)
        assertEquals("preview 0", events.last())
        up(del.centerX - kw * 3f, del.centerY - del.height * 1.2f)
        // The swipe ends having deleted no words, and nothing is typed.
        assertEquals("delete 0", events.last())
        assertFalse(events.any { (it.startsWith("delete") && it != "delete 0") || it.startsWith("tap") })
    }

    @Test
    fun aTouchFromSpaceThatLeavesItsRowTypesNothing() {
        val space = action(KeyAction.SPACE)
        down(space)
        slide(space.centerX, space.centerY, space.centerX, space.centerY - space.height * 1.5f)
        up(space.centerX, space.centerY - space.height * 1.5f)
        assertEquals(emptyList<String>(), events)
    }

    @Test
    fun slidingAlongTheSpaceBarMovesTheCursor() {
        val space = action(KeyAction.SPACE)
        val kw = geometry.letterKeyWidth
        down(space)
        slide(space.centerX, space.centerY, space.centerX + kw * 3f, space.centerY)
        up(space.centerX + kw * 3f, space.centerY)
        val steps = events.filter { it.startsWith("cursor") }.sumOf { it.removePrefix("cursor ").toInt() }
        assertTrue("moved $steps", steps >= 3)
        assertFalse(events.any { it.startsWith("tap") })
    }

    @Test
    fun aSecondFingerDuringACursorDragNeitherStopsItNorTypes() {
        // B52: the second finger took the keyboard from the drag, which froze, and its lift typed a space.
        val space = action(KeyAction.SPACE)
        val kw = geometry.letterKeyWidth
        down(space)
        slide(space.centerX, space.centerY, space.centerX + kw * 2f, space.centerY)
        val q = letter('q')
        touch.down(1, q.centerX, q.centerY, clock)
        up(q.centerX, q.centerY, id = 1)
        slide(space.centerX + kw * 2f, space.centerY, space.centerX + kw * 4f, space.centerY)
        up(space.centerX + kw * 4f, space.centerY)
        val steps = events.filter { it.startsWith("cursor") }.sumOf { it.removePrefix("cursor ").toInt() }
        assertTrue("moved $steps", steps >= 4)
        assertFalse(events.toString(), events.any { it.startsWith("tap") })
    }

    @Test
    fun holdingSpaceIsItsLongPressAndTypesNothing() {
        val space = action(KeyAction.SPACE)
        down(space)
        pass(KeyTouch.LONG_PRESS_MS)
        up(space.centerX, space.centerY)
        assertEquals(listOf("space hold"), events)
    }

    @Test
    fun holdingBackspaceRepeatsLettersHoweverLong() {
        val del = action(KeyAction.BACKSPACE)
        down(del)
        pass(KeyTouch.REPEAT_DELAY_MS)
        assertEquals(listOf("repeat backspace"), events)
        pass(3000)
        up(del.centerX, del.centerY)
        assertTrue(events.size > 50 && events.all { it == "repeat backspace" })
    }

    @Test
    fun withCtrlHeldBackspaceGoesInFewerSteps() {
        fun repeats(): Int {
            val del = action(KeyAction.BACKSPACE)
            events.clear()
            down(del)
            pass(2000)
            up(del.centerX, del.centerY)
            return events.count { it == "repeat backspace" }
        }
        val letters = repeats()
        ctrl = ShiftState.ON
        val words = repeats()
        // A word is some five letters.
        assertTrue("$words words, $letters letters", words * 5 > letters && words < letters)
    }

    @Test
    fun shiftTapsGoOnThenCapsLockOnAQuickSecondTap() {
        val s = action(KeyAction.SHIFT)
        tap(s)
        assertEquals(ShiftState.ON, shift)
        pass(100)
        tap(s)
        assertEquals(ShiftState.LOCKED, shift)
        pass(1000)
        tap(s)
        assertEquals(ShiftState.OFF, shift)
        tap(s)
        pass(KeyTouch.DOUBLE_TAP_MS + 100)
        tap(s)
        assertEquals(ShiftState.OFF, shift)
    }

    @Test
    fun aDoubleTapLocksShiftWhereACapitalWasProposed() {
        shift = ShiftState.ON
        val s = action(KeyAction.SHIFT)
        tap(s)
        assertEquals(ShiftState.OFF, shift)
        pass(100)
        tap(s)
        assertEquals(ShiftState.LOCKED, shift)
    }

    @Test
    fun shiftHeldIsShiftForEveryKeyUntilItIsLetGo() {
        val s = action(KeyAction.SHIFT)
        down(s, id = 0)
        assertEquals(ShiftState.ON, shift)
        tap(letter('a'), id = 1)
        tap(letter('b'), id = 1)
        assertEquals(ShiftState.ON, shift)
        up(s.centerX, s.centerY, id = 0)
        assertEquals(ShiftState.OFF, shift)
        tap(letter('c'))
        assertEquals(listOf("tap A", "tap B", "tap c"), events)
    }

    @Test
    fun aKeyStillDownWhenShiftIsLetGoIsShifted() {
        val s = action(KeyAction.SHIFT)
        down(s, id = 0)
        down(letter('a'), id = 1)
        up(s.centerX, s.centerY, id = 0)
        up(letter('a').centerX, letter('a').centerY, id = 1)
        assertEquals(listOf("tap A"), events)
        assertEquals(ShiftState.OFF, shift)
    }

    @Test
    fun ctrlTappedIsForOneKeyAndHeldIsForAll() {
        tap(action(KeyAction.CTRL))
        assertEquals(ShiftState.ON to false, ctrlSaid.last())
        ctrl = ShiftState.OFF
        val c = action(KeyAction.CTRL)
        down(c, id = 0)
        assertEquals(ShiftState.ON to true, ctrlSaid.last())
        tap(letter('c'), id = 1)
        up(c.centerX, c.centerY, id = 0)
        assertEquals(ShiftState.OFF to false, ctrlSaid.last())
    }

    @Test
    fun shiftHeldForLongWithoutAnotherKeyDoesNothing() {
        val s = action(KeyAction.SHIFT)
        down(s)
        pass(KeyTouch.HELD_MS + 100)
        up(s.centerX, s.centerY)
        assertEquals(ShiftState.OFF, shift)
    }

    @Test
    fun capsLockOutlastsAHeldShift() {
        shift = ShiftState.LOCKED
        val s = action(KeyAction.SHIFT)
        down(s, id = 0)
        tap(letter('a'), id = 1)
        up(s.centerX, s.centerY, id = 0)
        assertEquals(ShiftState.LOCKED, shift)
    }

    @Test
    fun holdingSpaceMovesTheCursorWhereverTheFingerGoes() {
        slides = true
        val space = action(KeyAction.SPACE)
        down(space)
        pass(KeyTouch.LONG_PRESS_MS)
        slide(space.centerX, space.centerY, space.centerX, space.centerY - space.height * 3f)
        up(space.centerX, space.centerY - space.height * 3f)
        assertEquals(listOf("slide", "slide end"), events)
    }

    @Test
    fun aTapOnSpaceIsStillASpace() {
        slides = true
        tap(action(KeyAction.SPACE))
        assertEquals(listOf("tap space"), events)
    }

    @Test
    fun aDipIntoTheSpaceBarEndsAWordWhenPhraseGliding() {
        touch.phraseGlideEnabled = true
        val space = action(KeyAction.SPACE)
        val h = letter('h')
        val i = letter('i')
        down(h)
        slide(h.centerX, h.centerY, i.centerX, i.centerY)
        // Down past the bar's middle, then back up to a letter.
        val deep = space.centerY + space.height * 0.2f
        slide(i.centerX, i.centerY, space.centerX, deep)
        assertTrue(touch.spaceArmed)
        val t = letter('t')
        slide(space.centerX, deep, t.centerX, t.centerY)
        up(t.centerX, t.centerY)
        assertEquals(listOf("glide start", "glide boundary", "glide end"), events)
    }

    @Test
    fun liftingInTheArmedSpaceBarEndsTheGlideWithASpace() {
        touch.phraseGlideEnabled = true
        val space = action(KeyAction.SPACE)
        val h = letter('h')
        val i = letter('i')
        down(h)
        slide(h.centerX, h.centerY, i.centerX, i.centerY)
        val deep = space.centerY + space.height * 0.2f
        slide(i.centerX, i.centerY, space.centerX, deep)
        up(space.centerX, deep)
        assertEquals(listOf("glide start", "glide end with space"), events)
    }

    @Test
    fun withoutPhraseGlidingTheSpaceBarIsJustPartOfThePath() {
        val space = action(KeyAction.SPACE)
        val h = letter('h')
        val i = letter('i')
        down(h)
        slide(h.centerX, h.centerY, i.centerX, i.centerY)
        val deep = space.centerY + space.height * 0.2f
        slide(i.centerX, i.centerY, space.centerX, deep)
        assertFalse(touch.spaceArmed)
        up(space.centerX, deep)
        assertEquals(listOf("glide start", "glide end"), events)
    }

    @Test
    fun newKeysAbandonEveryTouch() {
        val q = letter('q')
        val t = letter('t')
        down(q)
        slide(q.centerX, q.centerY, t.centerX, t.centerY)
        touch.geometry = geometry
        up(t.centerX, t.centerY)
        assertEquals(listOf("glide start", "glide cancel"), events)
    }

    private fun symbol(c: String) = symbols.keys.first { it.def.text == c }

    @Test
    fun theSymbolsKeyTappedOpensThePage() {
        tap(action(KeyAction.MODE_CODE))
        assertEquals(listOf("tap mode_code"), events)
    }

    @Test
    fun theSymbolsStayWhileTheirKeyIsHeld() {
        val key = action(KeyAction.MODE_CODE)
        down(key)
        pass(KeyTouch.LONG_PRESS_MS)
        assertEquals(listOf("symbols"), events)
        // Other fingers type as many as they like.
        tap(symbol("%"), id = 1)
        tap(symbol("("), id = 1)
        up(key.centerX, key.centerY)
        assertEquals(listOf("symbols", "tap none", "tap none", "letters"), events)
        tap(letter('e'))
        assertEquals("tap e", events.last())
    }

    @Test
    fun aSecondFingerNeedNotWaitForTheSymbols() {
        val key = action(KeyAction.MODE_CODE)
        down(key)
        tap(symbol("%"), id = 1)
        up(key.centerX, key.centerY)
        assertEquals(listOf("symbols", "tap none", "letters"), events)
    }

    @Test
    fun slidingFromTheSymbolsKeyTypesTheOneItEndsOn() {
        down(action(KeyAction.MODE_CODE))
        pass(KeyTouch.LONG_PRESS_MS)
        val to = symbol("%")
        up(to.centerX, to.centerY)
        assertEquals(listOf("symbols", "tap none", "letters"), events)
    }

    @Test
    fun aHeldModifierThatAnotherViewUsedIsOver() {
        val key = action(KeyAction.CTRL)
        down(key)
        touch.useHeld()
        clock += 50
        up(key.centerX, key.centerY)
        assertEquals(ShiftState.OFF, ctrl)
    }
}
