package dev.shebang.devboard.ime

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Reads repeated within one event are asked of the field once (B29). */
class ReadCacheTest {
    private val field = FakeInputConnection("hello there world")
    private val later = ArrayList<Runnable>()
    private val cache = ReadCache { later += it }
    private val ic = cache.wrap(field)!!

    private fun asked() = field.calls.count { it == "read" }

    /** The event in hand ends. */
    private fun endEvent() {
        val run = later.toList()
        later.clear()
        run.forEach { it.run() }
    }

    @Test
    fun aShorterReadComesFromTheLongerOne() {
        assertEquals("there world", ic.getTextBeforeCursor(11, 0).toString())
        assertEquals("world", ic.getTextBeforeCursor(5, 0).toString())
        assertEquals("", ic.getTextBeforeCursor(0, 0).toString())
        assertEquals(1, asked())
    }

    @Test
    fun aLongerReadAsksAgainUnlessAllTheTextWasRead() {
        ic.getTextBeforeCursor(5, 0)
        assertEquals("there world", ic.getTextBeforeCursor(11, 0).toString())
        assertEquals(2, asked())
        // The whole text came back short of what was asked: there is no more to ask for.
        ic.getTextBeforeCursor(4000, 0)
        assertEquals("hello there world", ic.getTextBeforeCursor(9000, 0).toString())
        assertEquals(3, asked())
    }

    @Test
    fun aWriteForgetsWhatWasRead() {
        ic.getTextBeforeCursor(5, 0)
        ic.getSelectedText(0)
        ic.commitText("!", 1)
        assertEquals("orld!", ic.getTextBeforeCursor(5, 0).toString())
        assertNull(ic.getSelectedText(0))
        assertEquals(4, asked())
    }

    @Test
    fun theNextEventAsksAfresh() {
        ic.getTextBeforeCursor(5, 0)
        ic.getTextAfterCursor(5, 0)
        endEvent()
        field.text.append("s")
        field.cursor++
        assertEquals("orlds", ic.getTextBeforeCursor(5, 0).toString())
        assertEquals(3, asked())
        // One forgetting per event, however many reads.
        assertEquals(1, later.size)
    }

    @Test
    fun theFieldsReportOfAnEditForgetsToo() {
        ic.getTextBeforeCursor(5, 0)
        field.text.append("s")
        field.cursor++
        cache.forget()
        assertEquals("orlds", ic.getTextBeforeCursor(5, 0).toString())
    }

    @Test
    fun textAfterTheCursorIsKeptLikeTextBefore() {
        field.cursor = 5
        assertEquals(" there", ic.getTextAfterCursor(6, 0).toString())
        assertEquals(" th", ic.getTextAfterCursor(3, 0).toString())
        assertEquals(1, asked())
    }
}
