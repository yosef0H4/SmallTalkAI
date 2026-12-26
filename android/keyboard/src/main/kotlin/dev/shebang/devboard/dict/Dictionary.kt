package dev.shebang.devboard.dict

import dev.shebang.devboard.text.Letters

/**
 * An immutable word list sorted by word with a frequency tier per entry
 * (SCOWL size level: 10 = the most common thousands of words, 50 = large-dictionary rare words).
 *
 * [lower] has the form each word is looked up by ([Letters.fold]); [words] keeps its spelling ("I", "Monday", "أحمد").
 */
class Dictionary(
    /** Original-case words, sorted case-insensitively. */
    val words: Array<String>,
    /** Lowercased words, same order as [words]. */
    val lower: Array<String>,
    /** Tier per word (10, 20, 35, 40, 50, 60). */
    val tiers: IntArray,
    /** The pack each word comes from ([WordPacks]): the regular words, a built-in pack, or a list the user imported. */
    val packs: ByteArray = ByteArray(words.size),
) {
    val size: Int get() = words.size

    /**
     * Entries indexed by (first letter, last letter) of the lowercase word. Built on first use: only the tests'
     * reference decoder reads it, and building it for every dictionary at start boxed about 200,000 indices (R46).
     */
    private val byEnds: Array<IntArray?> by lazy(LazyThreadSafetyMode.PUBLICATION) {
        val counts = IntArray(26 * 26)
        val bucketOf = IntArray(lower.size) { i ->
            val w = lower[i]
            if (w.length < 2) return@IntArray -1
            val f = w[0] - 'a'
            val l = w[w.length - 1] - 'a'
            if (f !in 0..25 || l !in 0..25) -1 else (f * 26 + l).also { counts[it]++ }
        }
        val out = arrayOfNulls<IntArray>(26 * 26)
        val fill = IntArray(26 * 26)
        for (i in bucketOf.indices) {
            val b = bucketOf[i]
            if (b < 0) continue
            val a = out[b] ?: IntArray(counts[b]).also { out[b] = it }
            a[fill[b]++] = i
        }
        out
    }

    fun indicesByEnds(first: Char, last: Char): IntArray {
        val f = first.lowercaseChar() - 'a'
        val l = last.lowercaseChar() - 'a'
        if (f !in 0..25 || l !in 0..25) return EMPTY
        return byEnds[f * 26 + l] ?: EMPTY
    }

    /** Index of [word] (case-insensitive) or -1: its spelling to write, as [indexOfLower]. */
    fun indexOf(word: String): Int = indexOfLower(Letters.fold(word))

    fun contains(word: String): Boolean = indexOf(word) >= 0

    /** The commonest tier among all spellings of the word at [index] ("rich" and the name "Rich" alike). */
    fun bestTier(index: Int): Int {
        val l = lower[index]
        var i = index
        while (i > 0 && lower[i - 1] == l) i--
        var best = tiers[i]
        while (i < size && lower[i] == l) {
            if (tiers[i] < best) best = tiers[i]
            i++
        }
        return best
    }

    /** Whether [lowerWord] (lowercase) is itself one of the spellings, not only a capitalised name ("Google"). */
    fun hasLowercaseSpelling(lowerWord: String): Boolean {
        var i = indexOfLower(lowerWord)
        if (i < 0) return false
        while (i < size && lower[i] == lowerWord) {
            if (words[i] == lowerWord) return true
            i++
        }
        return false
    }

    /** Index of the first entry whose lowercase form equals [lowerWord] (already lowercase), or -1. */
    fun indexOfLower(lowerWord: String): Int {
        var lo = 0
        var hi = lower.size
        while (lo < hi) {
            val mid = (lo + hi) ushr 1
            if (lower[mid] < lowerWord) lo = mid + 1 else hi = mid
        }
        return if (lo < lower.size && lower[lo] == lowerWord) lo else -1
    }

    /** Range [start, end) of entries starting with [prefix] (lowercase compare). */
    fun prefixRange(prefix: String): IntRange {
        val p = Letters.fold(prefix)
        var lo = 0
        var hi = lower.size
        while (lo < hi) {
            val mid = (lo + hi) ushr 1
            if (lower[mid] < p) lo = mid + 1 else hi = mid
        }
        val start = lo
        hi = lower.size
        while (lo < hi) {
            val mid = (lo + hi) ushr 1
            if (lower[mid].startsWith(p)) lo = mid + 1 else hi = mid
        }
        return start until lo
    }

    /**
     * This dictionary plus [extra] words (with their tiers) that it does not already hold, in search order.
     * Used for learned and system user-dictionary words.
     */
    fun withExtraWords(extra: List<Pair<String, Int>>): Dictionary {
        val add = extra.filter { indexOfLower(Letters.fold(it.first)) < 0 }
            .distinctBy { Letters.fold(it.first) }
            .sortedWith(compareBy({ Letters.fold(it.first) }, { it.first }))
        if (add.isEmpty()) return this
        val n = size + add.size
        val w = arrayOfNulls<String>(n)
        val l = arrayOfNulls<String>(n)
        val t = IntArray(n)
        val p = ByteArray(n)
        var i = 0
        var j = 0
        for (k in 0 until n) {
            val takeBase = j >= add.size || (i < size && run {
                val a = add[j].first
                val c = lower[i].compareTo(Letters.fold(a))
                c < 0 || (c == 0 && words[i] <= a)
            })
            if (takeBase) {
                w[k] = words[i]
                l[k] = lower[i]
                t[k] = tiers[i]
                p[k] = packs[i]
                i++
            } else {
                w[k] = add[j].first
                l[k] = Letters.fold(add[j].first)
                t[k] = add[j].second
                j++
            }
        }
        @Suppress("UNCHECKED_CAST")
        return Dictionary(w as Array<String>, l as Array<String>, t, p)
    }

    /** This dictionary without [remove] (exact spellings) and the [blocked] words, in the same order. */
    fun withoutWords(remove: Set<String>, blocked: BlockedWords = BlockedWords.NONE): Dictionary {
        if (remove.isEmpty() && blocked.isEmpty) return this
        var n = 0
        val keep = IntArray(size)
        for (i in 0 until size) if (words[i] !in remove && !blocked.isBlockedLower(lower[i])) keep[n++] = i
        if (n == size) return this
        return Dictionary(
            Array(n) { words[keep[it]] }, Array(n) { lower[keep[it]] }, IntArray(n) { tiers[keep[it]] },
            ByteArray(n) { packs[keep[it]] },
        )
    }

    /** Relative frequency weight for a tier; the ratio between tiers is what matters for ranking. */
    fun weight(index: Int): Double = tierWeight(tiers[index])

    companion object {
        private val EMPTY = IntArray(0)

        fun tierWeight(tier: Int): Double = when {
            tier <= 10 -> 1.0
            tier <= 20 -> 0.45
            tier <= 35 -> 0.18
            tier <= 40 -> 0.08
            tier <= 50 -> 0.03
            tier < FLOOR_TIER -> 0.01
            else -> 0.003
        }

        /** The tier below every other word's (the slang pack's): a starting weight under the rarest regular word. */
        const val FLOOR_TIER = 70

        /**
         * Several word lists as one, in search order: the regular words first, then each pack (a spelling
         * already there is not added again). Each part must be in search order, as [parse] leaves it.
         */
        fun merge(parts: List<Dictionary>): Dictionary {
            val nonEmpty = parts.filter { it.size > 0 }
            if (nonEmpty.size == 1) return nonEmpty[0]
            if (nonEmpty.isEmpty()) return Dictionary(emptyArray(), emptyArray(), IntArray(0))
            val total = nonEmpty.sumOf { it.size }
            val w = ArrayList<String>(total)
            val l = ArrayList<String>(total)
            val t = IntArray(total)
            val p = ByteArray(total)
            val at = IntArray(nonEmpty.size)
            val seen = HashSet<String>(total * 2)
            // A pack the user turned on that writes a word with its own capitals ("OS") is how the user wants it:
            // the regular words' other capitalised spelling of it (SCOWL's symbol for osmium, "Os", which ranks
            // commoner and so was written instead) gives way. An all-lowercase spelling stays: "ram" and "RAM".
            val packCapitals = HashSet<String>()
            for (d in nonEmpty) for (i in 0 until d.size) {
                if (WordPacks.keepsTypedForm(d.packs[i].toInt()) && d.words[i] != d.lower[i]) packCapitals.add(d.lower[i])
            }
            var n = 0
            while (true) {
                // The next entry in search order among the parts' heads; ties go to the earlier part.
                var best = -1
                for (k in nonEmpty.indices) {
                    if (at[k] >= nonEmpty[k].size) continue
                    if (best < 0 || compareEntries(nonEmpty[k], at[k], nonEmpty[best], at[best]) < 0) best = k
                }
                if (best < 0) break
                val d = nonEmpty[best]
                val i = at[best]++
                if (d.packs[i].toInt() == WordPacks.REGULAR && d.words[i] != d.lower[i] && d.lower[i] in packCapitals) continue
                if (!seen.add(d.words[i])) continue
                w.add(d.words[i])
                l.add(d.lower[i])
                t[n] = d.tiers[i]
                p[n] = d.packs[i]
                n++
            }
            return Dictionary(w.toTypedArray(), l.toTypedArray(), t.copyOf(n), p.copyOf(n))
        }

        /** Search order: by lowercase form, then the commonest tier, then the all-lowercase spelling, then the spelling. */
        private fun compareEntries(a: Dictionary, i: Int, b: Dictionary, j: Int): Int {
            val c = a.lower[i].compareTo(b.lower[j])
            if (c != 0) return c
            if (a.tiers[i] != b.tiers[j]) return a.tiers[i].compareTo(b.tiers[j])
            val la = if (a.words[i] == a.lower[i]) 0 else 1
            val lb = if (b.words[j] == b.lower[j]) 0 else 1
            if (la != lb) return la.compareTo(lb)
            return a.words[i].compareTo(b.words[j])
        }

        /** Parses the `word<TAB>tier` asset format, every word from [pack]. Lines must already be sorted case-insensitively. */
        fun parse(lines: Sequence<String>, pack: Int = WordPacks.REGULAR): Dictionary {
            val words = ArrayList<String>(70_000)
            val tiers = ArrayList<Int>(70_000)
            for (line in lines) {
                if (line.isEmpty()) continue
                val tab = line.indexOf('\t')
                if (tab <= 0) continue
                words.add(line.substring(0, tab))
                tiers.add(line.substring(tab + 1).trim().toIntOrNull() ?: 60)
            }
            // Sort by lowercase so binary search on `lower` is valid whatever the input order, and within one
            // lowercase form put the spelling to write first (the commonest tier, then the all-lowercase one:
            // "wood" before the name "Wood"), so a lookup by lowercase finds it. The bundled list is written in
            // this order already, so the (slow, boxing) sort is skipped when it isn't needed. Lowercase once up
            // front; doing it inside the comparator allocates on every comparison.
            val lowered = Array(words.size) { Letters.fold(words[it]) }
            val order0 = compareBy<Int>({ lowered[it] }, { tiers[it] }, { if (words[it] == lowered[it]) 0 else 1 }, { words[it] })
            var sorted = true
            for (i in 1 until words.size) {
                if (order0.compare(i - 1, i) > 0) {
                    sorted = false
                    break
                }
            }
            val packArray = ByteArray(words.size) { pack.toByte() }
            if (sorted) {
                return Dictionary(words.toTypedArray(), lowered, tiers.toIntArray(), packArray)
            }
            val order = words.indices.sortedWith(order0)
            val w = Array(order.size) { words[order[it]] }
            val l = Array(order.size) { lowered[order[it]] }
            val t = IntArray(order.size) { tiers[order[it]] }
            return Dictionary(w, l, t, packArray)
        }
    }
}
