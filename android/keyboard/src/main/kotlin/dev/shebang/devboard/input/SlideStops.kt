package dev.shebang.devboard.input

import kotlin.math.abs

/** Which place in a line of text a slide on Space means. Every place can be reached, however narrow its letter is. */
object SlideStops {
    /**
     * The index in [places] of the one nearest to [to]. The one at [held] holds on a little so that nothing
     * flickers between two: by [slack], but never by so much that a narrow neighbour, such as the one
     * after a space, could not win at its own place. [held] is -1 when it is not in this line.
     */
    fun nearest(places: FloatArray, to: Float, held: Int, slack: Float): Int {
        var best = -1
        for (i in places.indices) if (best < 0 || abs(places[i] - to) < abs(places[best] - to)) best = i
        if (held !in places.indices || best == held) return best
        val holds = minOf(slack, abs(places[best] - places[held]) * 0.4f)
        return if (abs(places[best] - to) < abs(places[held] - to) - holds) best else held
    }

    /**
     * How far the pointer goes for each step of a slow finger at [to]. Usually [usual], and less between two
     * places that are close together, so that the finger has at least [travel] to go from one to the other.
     */
    fun gain(places: FloatArray, to: Float, usual: Float, travel: Float): Float {
        val left = places.filter { it <= to }.maxOrNull() ?: return usual
        val right = places.filter { it > to }.minOrNull() ?: return usual
        // Places can share a point, as where Arabic meets English.
        return minOf(usual, (right - left) / travel).coerceAtLeast(usual * 0.25f)
    }
}
