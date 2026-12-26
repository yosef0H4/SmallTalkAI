package dev.shebang.devboard.view

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TopBarViewTest {
    /** Before anything is scrolled, the talk key ends at the edge, on phones and in one-handed mode. */
    @Test
    fun theTalkKeyEndsAtTheEdge() {
        for (room in listOf(288, 330, 360, 411)) for (before in 3..5) {
            val (cell, talk) = TopBarView.widths(room, 11, before, 1f)
            assertTrue("$room $before", before * cell + talk in room - 60..room)
            assertTrue("$room $before: $talk", talk >= 84)
        }
    }

    @Test
    fun aFewButtonsLeaveItTheRest() {
        assertEquals(45 to 360 - 2 * 45, TopBarView.widths(360, 3, 1, 1f))
        assertEquals(360, TopBarView.widths(360, 1, 0, 1f).second)
    }

    @Test
    fun withoutItTheButtonsShareTheRow() {
        assertEquals(90, TopBarView.widths(360, 3, -1, 1f).first)
        assertEquals(60, TopBarView.widths(360, 6, -1, 1f).first)
        assertEquals(45, TopBarView.widths(360, 20, -1, 1f).first)
    }
}
