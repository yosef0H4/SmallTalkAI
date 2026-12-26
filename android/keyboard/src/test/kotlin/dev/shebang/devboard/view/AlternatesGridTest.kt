package dev.shebang.devboard.view

import org.junit.Assert.assertEquals
import org.junit.Test

/** How a long-press row is laid out when it does not fit the keyboard's width. */
class AlternatesGridTest {
    // The full stop's long-press row in text mode.
    private val fullStop = listOf("?", "!", ",", ";", ":", "…", "-", "'", "\"", "(", ")", "@", "#", "$", "%", "&", "*", "/")

    @Test
    fun aRowWiderThanTheKeyboardWrapsAndEveryAlternateCanBeReached() {
        // B38: 18 cells of about 41 dp on a 412 dp keyboard ran off the screen, and @ (the 12th) was out of reach.
        val grid = AlternatesGrid.fitting(fullStop.size, cellWidth = 41.2f, width = 412f)
        assertEquals(10, grid.columns)
        assertEquals(2, grid.rows)
        // The first ten stay in the row nearest the key; the rest are one row up.
        assertEquals("?", fullStop[grid.indexAt(column = 0, rowUp = 0)])
        assertEquals("@", fullStop[grid.indexAt(column = 1, rowUp = 1)])
        assertEquals("/", fullStop[grid.indexAt(column = 7, rowUp = 1)])
        // Every alternate is under some cell.
        val reachable = (0 until grid.rows).flatMap { r -> (0 until grid.columns).map { c -> grid.indexAt(c, r) } }.toSet()
        assertEquals(fullStop.indices.toSet(), reachable)
    }

    @Test
    fun theFirstIsAboveItsKeyBesideTheEdgeToo() {
        // P: its 0 is above it in the last column, and the brace to the left.
        val p = AlternatesGrid(2, 2, home = 1)
        assertEquals(listOf(1, 0), (0..1).map(p::column))
        // O, one key from the edge, with more than one row.
        val o = AlternatesGrid(10, 8, home = 6)
        assertEquals(listOf(6, 7, 5, 4, 3, 2, 1, 0, 6, 7), (0..9).map(o::column))
        for (i in 0..9) assertEquals(i, o.indexAt(o.column(i), o.rowUp(i)))
    }

    @Test
    fun aRowThatFitsStaysOneRow() {
        val grid = AlternatesGrid.fitting(5, cellWidth = 41.2f, width = 412f)
        assertEquals(5, grid.columns)
        assertEquals(1, grid.rows)
        assertEquals(3, grid.indexAt(column = 3, rowUp = 0))
    }

    @Test
    fun aFingerPastTheGridPicksTheNearestCell() {
        val grid = AlternatesGrid.fitting(fullStop.size, cellWidth = 41.2f, width = 412f)
        // Below the popup (on the key) is the nearest row; past a short top row's end, its last alternate.
        assertEquals(2, grid.indexAt(column = 2, rowUp = -1))
        assertEquals(fullStop.size - 1, grid.indexAt(column = 9, rowUp = 1))
        assertEquals(fullStop.size - 1, grid.indexAt(column = 30, rowUp = 7))
        assertEquals(0, grid.indexAt(column = -3, rowUp = 0))
    }
}
