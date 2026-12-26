package dev.shebang.devboard.dict

import dev.shebang.devboard.text.Letters

/**
 * How likely each letter is to come next in the word being typed: the dictionary's words that start with
 * what has been typed so far, each weighted by how likely it is (with the words before, when given), summed
 * by their next letter. Lets a tap between two keys go to the letter that makes a word, and a tap between a
 * letter and the space bar go to the space when what has been typed is likely the whole word ([END]).
 */
class LetterPrior(
    private val dict: Dictionary,
    /** How likely dictionary word i is here (any scale; only ratios matter). */
    private val weight: (Int) -> Double,
) {
    /**
     * P(next letter) by [Letters] slot after [prefix] (folded letters), and at [END] how likely [prefix] is the whole
     * word (NaN for an empty prefix); null when no word starts with it.
     */
    fun next(prefix: String): FloatArray? {
        val range = dict.prefixRange(prefix)
        if (range.isEmpty()) return null
        val sums = DoubleArray(Letters.COUNT)
        var total = 0.0
        var whole = 0.0
        val n = prefix.length
        for (i in range) {
            val w = dict.lower[i]
            if (w.length <= n) {
                if (w.length == n) whole += weight(i)
                continue
            }
            val c = Letters.index(w[n])
            if (c < 0) continue
            val p = weight(i)
            sums[c] += p
            total += p
        }
        if (total + whole <= 0.0) return null
        val out = FloatArray(Letters.COUNT) { if (total > 0.0) (sums[it] / total).toFloat() else 0f }
        out[END] = if (n == 0) Float.NaN else (whole / (total + whole)).toFloat()
        return out
    }

    /**
     * [next] for an empty prefix, the first letter of a word, without weighing every word: all but [followers]
     * weigh [unseen] times their [baseWeight], so [base] (from [letterSums] of [baseWeight]) holds their sums by
     * first letter, and only the followers are weighed one by one.
     */
    fun first(base: DoubleArray, baseWeight: (Int) -> Double, unseen: Double, followers: IntArray): FloatArray? {
        val sums = DoubleArray(Letters.COUNT) { unseen * base[it] }
        for (i in followers) {
            val w = dict.lower[i]
            if (w.isEmpty()) continue
            val c = Letters.index(w[0])
            if (c < 0) continue
            sums[c] += weight(i) - unseen * baseWeight(i)
        }
        for (c in 0 until Letters.COUNT) if (sums[c] < 0.0) sums[c] = 0.0
        val total = sums.sum()
        if (total <= 0.0) return null
        val out = FloatArray(Letters.COUNT) { (sums[it] / total).toFloat() }
        out[END] = Float.NaN
        return out
    }

    companion object {
        /** The sums of [weight] over the dictionary's words by first letter, a..z, for [first]. */
        fun letterSums(dict: Dictionary, weight: (Int) -> Double): DoubleArray {
            val sums = DoubleArray(Letters.COUNT)
            for (i in 0 until dict.size) {
                val w = dict.lower[i]
                if (w.isEmpty()) continue
                val c = Letters.index(w[0])
                if (c >= 0) sums[c] += weight(i)
            }
            return sums
        }

        /** Index of the word's end in what [next] returns. */
        const val END = 26

        /** A share of the odds spread evenly, so names and words the dictionary lacks can still be typed. */
        var FLOOR = 0.1f

        /** -ln of how likely letter [c] is next under [prior] (null: no opinion, 0). */
        fun cost(prior: FloatArray?, c: Char): Double {
            if (prior == null) return 0.0
            val i = Letters.index(c)
            if (i !in prior.indices) return 0.0
            return -kotlin.math.ln(((1 - FLOOR) * prior[i] + FLOOR / Letters.alphabet(i)).toDouble())
        }
    }
}
