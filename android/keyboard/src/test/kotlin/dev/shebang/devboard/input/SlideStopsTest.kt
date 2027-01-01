package dev.shebang.devboard.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SlideStopsTest {
    /** "not continue" and "ill i", with the widths of their letters in dp. */
    private val narrow = places(9f, 9f, 5f, 4.5f, 9f, 9f, 9f, 5f, 4f, 9f, 9f, 9f)
    private val thin = places(4f, 4f, 4f, 4.5f, 4f)

    private fun places(vararg widths: Float): FloatArray = widths.runningFold(20f) { at, width -> at + width }.toFloatArray()

    /** Every place a finger stops at on its way, which moves half a dp at a time. */
    private fun visited(places: FloatArray, from: Int, forward: Boolean): Set<Int> {
        var held = from
        var at = places[from]
        val seen = mutableSetOf(held)
        repeat(1000) {
            at = (at + (if (forward) 0.5f else -0.5f) * SlideStops.gain(places, at, 1.2f, 9f)).coerceIn(0f, 200f)
            held = SlideStops.nearest(places, at, held, 5f)
            seen += held
        }
        return seen
    }

    @Test fun `a slow finger stops at every place in both directions`() {
        for (places in listOf(narrow, thin, narrow.reversedArray())) {
            val all = places.indices.toSet()
            val rises = places.last() > places.first()
            assertEquals(all, visited(places, 0, rises))
            assertEquals(all, visited(places, places.lastIndex, !rises))
        }
    }

    @Test fun `a pointer exactly at a place always means it`() {
        for (held in narrow.indices) for (i in narrow.indices)
            assertEquals(i, SlideStops.nearest(narrow, narrow[i], held, 5f))
    }

    @Test fun `a trembling finger between two places does not flicker`() {
        val middle = (narrow[3] + narrow[4]) / 2
        for (held in 3..4) for (shake in listOf(-0.5f, 0f, 0.5f))
            assertEquals(held, SlideStops.nearest(narrow, middle + shake, held, 5f))
    }

    @Test fun `narrow letters slow the pointer and wide ones do not`() {
        assertEquals(0.5f, SlideStops.gain(narrow, narrow[3] + 1f, 1.2f, 9f), 0.01f)
        assertEquals(1f, SlideStops.gain(narrow, narrow[4] + 1f, 1.2f, 9f), 0.01f)
        assertEquals(1.2f, SlideStops.gain(places(20f), 25f, 1.2f, 9f), 0.01f)
        // Past the ends, and where two places share a point, it still moves.
        assertEquals(1.2f, SlideStops.gain(narrow, 0f, 1.2f, 9f), 0.01f)
        assertTrue(SlideStops.gain(floatArrayOf(5f, 5f, 5.01f), 5f, 1.2f, 9f) > 0.2f)
    }

    @Test fun `a line the cursor was not in takes the nearest place`() {
        assertEquals(0, SlideStops.nearest(narrow, -50f, -1, 5f))
        assertEquals(-1, SlideStops.nearest(floatArrayOf(), 3f, -1, 5f))
    }
}
