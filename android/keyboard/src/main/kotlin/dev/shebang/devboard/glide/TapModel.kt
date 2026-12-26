package dev.shebang.devboard.glide

import dev.shebang.devboard.text.Letters
import dev.shebang.devboard.dict.LetterPrior
import kotlin.math.ln
import kotlin.math.sqrt

/**
 * Where fingers land when they tap a letter key: around its centre, nudged by this user's learned offsets,
 * with a spread the same across and down. Fitted on the TSI tap dataset (CC BY 4.0; 37,022 letter taps by
 * 16 people on a Pixel 6 Pro): taps fall a little left of and above the centre (about 2 dp each way) and
 * scatter with a standard deviation of about 10 dp; 94.2% land nearest the key meant.
 *
 * [cost] says how much less likely a tap was meant for one letter than for another, which lets autocorrect
 * weigh a slip by where the finger actually came down rather than by whether the keys are neighbours.
 */
class TapModel(
    private val layout: KeyLayoutModel,
    density: Float,
    /** This user's learned offsets (placed as [Letters.across] and [Letters.down] say, in key pitches), or null. */
    private val offsets: FloatArray? = null,
) {
    private val sigma = SIGMA_DP * density
    private val leanX = LEAN_X_DP * density
    private val leanY = LEAN_Y_DP * density
    private val spaceLeanY = SPACE_LEAN_Y_DP * density
    private val spaceSigmaY = SPACE_SIGMA_Y_DP * density
    val pitchX: Float
    val pitchY: Float
    /** This user's overall vertical lean (the mean of the letters' learned offsets down), in pixels. */
    private val userLeanY: Float

    init {
        pitchX = layout.pitchX
        pitchY = layout.pitchY
        // Only a lean down counts: it moves the space taps' expected place down, away from the letters.
        userLeanY = maxOf(0f, offsets?.let { o -> (26 until minOf(52, o.size)).map { o[it] }.average().toFloat() * pitchY } ?: 0f)
    }

    /** Where this user's taps on [c] centre, in pixels; null when the layout has no key for it. */
    fun aimX(c: Char): Float? {
        val i = Letters.index(c)
        if (!layout.hasLetter(c)) return null
        return layout.centerX[i] + leanX + (offsets?.getOrNull(Letters.across(i)) ?: 0f) * pitchX
    }

    fun aimY(c: Char): Float? {
        val i = Letters.index(c)
        if (!layout.hasLetter(c)) return null
        return layout.centerY[i] + leanY + (offsets?.getOrNull(Letters.down(i)) ?: 0f) * pitchY
    }

    /** -ln of how likely a tap at x,y is for [c], up to a constant; null without a key for [c]. */
    fun nats(x: Float, y: Float, c: Char): Double? {
        val ax = aimX(c) ?: return null
        val ay = aimY(c) ?: return null
        val dx = (x - ax) / sigma
        val dy = (y - ay) / sigma
        return 0.5 * (dx * dx + dy * dy)
    }

    /**
     * How much less likely (in nats, at least 0) a tap at x,y was meant for [meant] than for [typed], the key
     * it landed on; null when either has no key.
     */
    fun cost(x: Float, y: Float, typed: Char, meant: Char): Double? {
        val a = nats(x, y, typed) ?: return null
        val b = nats(x, y, meant) ?: return null
        return maxOf(0.0, b - a)
    }

    /**
     * The letter a tap at x,y most likely meant, among [letters]: the one whose aim (its centre, nudged by the
     * lean and this user's offsets) is nearest, weighed with [prior], how likely each letter is next
     * ([dev.shebang.devboard.dict.LetterPrior]), at [priorWeight]; null when none has a key.
     */
    fun nearestLetter(x: Float, y: Float, letters: Iterable<Char> = layout.letters, prior: FloatArray? = null, priorWeight: Double = PRIOR_WEIGHT): Char? {
        var best: Char? = null
        var bestCost = Double.MAX_VALUE
        for (c in letters) {
            val n = (nats(x, y, c) ?: continue) + priorWeight * dev.shebang.devboard.dict.LetterPrior.cost(prior, c)
            if (n < bestCost) {
                bestCost = n
                best = c
            }
        }
        return best
    }

    /** The space bar's edges and middle, in the same pixels as the letter keys. */
    class Bar(val left: Float, val right: Float, val centerY: Float)

    /**
     * Whether a tap at x,y that landed on letter [c] was more likely meant for the space bar [bar] below it.
     * Thumbs reaching for space land high (TSI: 10.7% of space taps hit the letters above it, while letters
     * almost never land on it), so the bar is modelled as where its taps fall: across, anywhere on it; down,
     * a spread around a point above its middle. [prior] is [LetterPrior.next] for the word so far: its share
     * for the word ending is the space's odds, and the rest goes to the letters; without one the space gets
     * [SPACE_BASE]. A tap above the letter's middle stays the letter, however finished the word looks (TSI:
     * 99% of space taps land below it).
     */
    fun meansSpace(x: Float, y: Float, c: Char, bar: Bar, prior: FloatArray?): Boolean {
        val i = Letters.index(c)
        if (!layout.hasLetter(c)) return false
        // Above the letter's middle, or above where this user aims at it when they aim lower, the tap stays
        // the letter: the check only grows stricter for someone who taps low, never looser.
        val below = if (SPACE_FOLLOWS_AIM) maxOf(layout.centerY[i], aimY(c) ?: layout.centerY[i]) else layout.centerY[i]
        if (y <= below + SPACE_MARGIN * pitchY) return false
        val n = nats(x, y, c) ?: return false
        val end = prior?.getOrNull(LetterPrior.END)?.takeIf { !it.isNaN() }
        val pSpace = (end?.toDouble() ?: SPACE_BASE).coerceIn(SPACE_FLOOR, 1 - SPACE_FLOOR)
        // -ln of each density, with its constants, so the bar and a key compare.
        // A letter the word's odds call unlikely (often just a word the dictionary lacks: "tool" + "chains")
        // costs at most what [LETTER_FLOOR] does, so where the tap landed still decides.
        val letter = n + ln(2 * Math.PI * sigma * sigma) - ln(1 - pSpace) +
            if (prior != null) PRIOR_WEIGHT * minOf(LetterPrior.cost(prior, c), -ln(LETTER_FLOOR)) else ln(26.0)
        // Someone who taps low on the letters taps low on the bar too.
        val dy = (y - bar.centerY - spaceLeanY - (if (SPACE_FOLLOWS_AIM) userLeanY else 0f)) / spaceSigmaY
        val off = (if (x < bar.left) bar.left - x else if (x > bar.right) x - bar.right else 0f) / sigma
        val space = 0.5 * (dy * dy + off * off) + ln(sqrt(2 * Math.PI) * spaceSigmaY) + ln(maxOf(1f, bar.right - bar.left).toDouble()) - ln(pSpace)
        return space < letter
    }

    /**
     * Where a tap meant for [c] landed relative to where this model aims, as an observation triple for the
     * adaptation (letter, du, dv in key pitches); null without a key.
     */
    fun observation(x: Float, y: Float, c: Char): FloatArray? {
        val ax = aimX(c) ?: return null
        val ay = aimY(c) ?: return null
        return floatArrayOf(Letters.index(c).toFloat(), (x - ax) / pitchX, (y - ay) / pitchY)
    }

    companion object {
        /** Spread of taps around where they aim, in dp (TSI: 0.265 of a 135 px key at 3.5 px per dp). */
        const val SIGMA_DP = 10.2f
        /** Where taps land on average relative to the key centre, in dp (TSI: -0.056 and -0.053 of a key). */
        const val LEAN_X_DP = -2.2f
        const val LEAN_Y_DP = -2.0f
        /** How much the next letter's likelihood counts against where the tap landed. */
        var PRIOR_WEIGHT = 1.0
        /** Where taps meant for space land relative to the bar's middle, and their spread down, in dp (TSI: -43 and 48 px at 3.5 px per dp). */
        var SPACE_LEAN_Y_DP = -12.3f
        var SPACE_SIGMA_Y_DP = 13.8f
        /** The space's odds against a letter when nothing is known about the word (TSI: 18% of characters typed). */
        var SPACE_BASE = 0.18
        /** The space's odds are kept between this and 1 minus it, whatever the word says. */
        var SPACE_FLOOR = 0.02
        /** The least likely a letter counts as, against a space, whatever the word's odds say. */
        var LETTER_FLOOR = 0.15
        /** How far below that (in key heights) a tap must land before it can be a space. */
        var SPACE_MARGIN = 0f
        /** The space check follows where this user aims and how low they tap (false: the drawn middles, for benchmarks). */
        var SPACE_FOLLOWS_AIM = true
    }
}
