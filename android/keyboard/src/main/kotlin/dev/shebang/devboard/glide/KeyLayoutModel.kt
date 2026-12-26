package dev.shebang.devboard.glide

import dev.shebang.devboard.text.Letters
import kotlin.math.abs

/**
 * The letter geometry glide decoding needs, decoupled from Android views so the decoder is unit-testable.
 * Coordinates are in pixels (or any consistent unit); [keyWidth] is the width of one letter key in that unit.
 */
class KeyLayoutModel(
    /** Key centres by [Letters] slot; NaN (or past the end) when the letter has no key. */
    val centerX: FloatArray,
    val centerY: FloatArray,
    val keyWidth: Float,
    val keyHeight: Float,
    /** Changes whenever positions change; the ideal-path cache is keyed on it. */
    val version: Int,
) {
    fun hasSlot(i: Int): Boolean = i in centerX.indices && !centerX[i].isNaN()
    fun hasLetter(c: Char): Boolean = hasSlot(Letters.index(c))

    fun x(c: Char): Float = centerX[Letters.index(c)]
    fun y(c: Char): Float = centerY[Letters.index(c)]

    /** The letters that have a key. */
    val letters: List<Char> = centerX.indices.filter { hasSlot(it) }.map { Letters.char(it) }

    /** From one key to the next, and from one row to the next. */
    val pitchX: Float
    val pitchY: Float

    init {
        // Two neighbours in the top row and the first key of the next one, in the alphabet that is shown.
        val (first, second, below) = if (hasLetter('ض')) Triple('ض', 'ص', 'ش') else Triple('q', 'w', 'a')
        val across = if (hasLetter(first) && hasLetter(second)) abs(x(second) - x(first)) else 0f
        val down = if (hasLetter(first) && hasLetter(below)) abs(y(below) - y(first)) else 0f
        pitchX = if (across > 0f) across else keyWidth
        pitchY = if (down > 0f) down else keyHeight
    }

    /** The letter whose key centre is nearest to the point (letters only). */
    fun nearestLetter(px: Float, py: Float): Char {
        var best = 'a'
        var bestD = Float.MAX_VALUE
        for (i in centerX.indices) {
            val x = centerX[i]
            if (x.isNaN()) continue
            val dx = x - px
            val dy = centerY[i] - py
            val d = dx * dx + dy * dy
            if (d < bestD) {
                bestD = d
                best = Letters.char(i)
            }
        }
        return best
    }

    companion object {
        fun build(version: Int, keyWidth: Float, keyHeight: Float, place: (Char) -> Pair<Float, Float>?): KeyLayoutModel {
            val xs = FloatArray(Letters.COUNT) { Float.NaN }
            val ys = FloatArray(Letters.COUNT) { Float.NaN }
            for (i in 0 until Letters.COUNT) {
                val p = place(Letters.char(i)) ?: continue
                xs[i] = p.first
                ys[i] = p.second
            }
            return KeyLayoutModel(xs, ys, keyWidth, keyHeight, version)
        }
    }
}
