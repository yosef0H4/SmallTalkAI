package dev.shebang.devboard.dict

import dev.shebang.devboard.text.Letters

/**
 * Finds emoji by what people call them, in English and Arabic (assets/emoji/search.txt), and offers words to look
 * for, so that an emoji whose name nobody remembers is still a few taps away.
 */
class EmojiSearch private constructor(private val entries: List<Entry>, private val popular: Int) {
    private class Entry(val emoji: String, val names: List<String>, val others: List<String>) {
        /** How well a word of the search fits: 0 is its name, 3 only the beginning of something about it. */
        fun fit(q: String) = when {
            q in names -> 0
            q in others -> 1
            names.any { it.startsWith(q) } -> 2
            others.any { it.startsWith(q) } -> 3
            else -> NONE
        }
    }

    /** Every word that finds something, with how much it finds: the most used emoji count for more. */
    private val weights = HashMap<String, Int>().also { all ->
        entries.forEachIndexed { i, e ->
            for (w in e.names + e.others) if (w.length > 1 && w !in PLAIN) all.merge(w, if (i < popular) 5 else 1, Int::plus)
        }
    }

    /** The emoji for [query], the best first. With nothing to look for, the most used ones. */
    fun find(query: String, limit: Int): List<String> {
        val asked = split(query)
        if (asked.isEmpty()) return entries.take(limit).map { it.emoji }
        val found = match(asked)
        // A slip, or a word that nothing is called: the nearest one, then any of the words.
        val more = when {
            found.size >= FEW -> emptyList()
            else -> mended(asked)?.let(::match).orEmpty() + if (asked.size > 1) asked.flatMap { match(listOf(it)) } else emptyList()
        }
        return (found + more).distinct().take(limit).map { entries[it].emoji }
    }

    /** What else to look for: how the word may go on, what was likely meant, and words near to what was found. */
    fun suggest(query: String, arabic: Boolean, limit: Int): List<String> {
        val asked = split(query)
        if (asked.isEmpty()) return (if (arabic) IDEAS_AR else IDEAS_EN).take(limit)
        val last = asked.last()
        val before = asked.dropLast(1).joinToString("") { "$it " }
        val out = LinkedHashSet<String>()
        if (!query.endsWith(' ')) {
            weights.entries.filter { it.key.length > last.length && it.key.startsWith(last) }
                .sortedWith(compareByDescending<Map.Entry<String, Int>> { it.value }.thenBy { it.key.length })
                .filter { before.isEmpty() || match(split(before + it.key)).isNotEmpty() }
                .take(if (last in weights) 2 else 4).forEach { out += before + it.key }
        }
        val meant = if (match(asked).isEmpty()) mended(asked)?.also { out += it.joinToString(" ") } else asked
        val inArabic = Letters.isArabic(last[0])
        val near = HashMap<String, Int>()
        for (i in match(meant ?: asked).take(12)) for (w in entries[i].run { names + others }) {
            if (w in weights && w !in asked && Letters.isArabic(w[0]) == inArabic && asked.none { w.startsWith(it) }) near.merge(w, 1, Int::plus)
        }
        near.entries.sortedWith(compareByDescending<Map.Entry<String, Int>> { it.value }.thenByDescending { weights[it.key] ?: 0 }).forEach { out += it.key }
        return out.take(limit)
    }

    private fun split(query: String) = Letters.fold(query).split(' ').filter { it.isNotEmpty() }

    /** The places in [entries] for which every word fits. */
    private fun match(asked: List<String>): List<Int> {
        val found = ArrayList<Pair<Int, Int>>()
        for ((i, e) in entries.withIndex()) {
            val worst = asked.maxOf { e.fit(it) }
            if (worst == NONE) continue
            // Of two named so, the one with the shorter name is the plain one. The words are in the order of how much
            // they mean the emoji. Then the more used one.
            val at = if (worst == 1) asked.maxOf { e.others.indexOf(it) }.coerceIn(0, 25) else 0
            found += i to worst * 10_000 + (if (i < popular) i else popular + 200) + 15 * at + if (worst == 0) 60 * e.names.count { it.isNotEmpty() && Letters.isArabic(it[0]) == Letters.isArabic(asked[0][0]) } else 0
        }
        return found.sortedBy { it.second }.map { it.first }
    }

    /** The search with each unknown word taken for the known one nearest to it, or null when there is none. */
    private fun mended(asked: List<String>): List<String>? {
        var changed = false
        val out = asked.map { q ->
            if (q in weights || q.length < 4) return@map q
            weights.entries.filter { near(q, it.key) }.maxByOrNull { it.value }?.key?.also { changed = true } ?: q
        }
        return out.takeIf { changed }
    }

    companion object {
        const val ASSET = "emoji/search.txt"
        private const val NONE = 9
        private const val FEW = 4
        /** Words of many names that say nothing about the emoji. */
        private val PLAIN = setOf("face", "with", "and", "the", "emoji", "symbol", "button", "sign", "eyes", "smiling", "grinning", "open", "mouth", "big", "hand", "happytears", "red", "black", "white", "blue", "وجه", "على", "رمز", "زر")
        private val IDEAS_EN = listOf("love", "laugh", "sad", "happy", "angry", "party", "thanks", "embarrassed", "tired", "scared", "food", "sick")
        private val IDEAS_AR = listOf("حب", "ضحك", "حزين", "سعيد", "غاضب", "مبروك", "شكرا", "محرج", "تعبان", "خايف", "اكل", "مريض")

        /** One letter too many, missing, wrong, or two in the wrong order. */
        private fun near(a: String, b: String): Boolean {
            if (kotlin.math.abs(a.length - b.length) > 1) return false
            var i = 0
            while (i < a.length && i < b.length && a[i] == b[i]) i++
            val restA = a.substring(i)
            val restB = b.substring(i)
            return restA.drop(1) == restB || restA == restB.drop(1) || restA.drop(1) == restB.drop(1) ||
                (restA.length > 1 && restB.length > 1 && restA[0] == restB[1] && restA[1] == restB[0] && restA.drop(2) == restB.drop(2))
        }

        /** The first line says how many of the emoji are the most used ones. [shown] says which the phone can draw. */
        fun parse(lines: Sequence<String>, shown: (String) -> Boolean = { true }): EmojiSearch {
            var listed = 0
            var popular = 0
            val entries = ArrayList<Entry>(2000)
            lines.forEachIndexed { n, line ->
                if (n == 0) listed = line.toInt()
                else {
                    val (emoji, names, others) = line.split('\t')
                    if (!shown(emoji)) return@forEachIndexed
                    entries += Entry(emoji, names.split(' ').filter { it.isNotEmpty() }, others.split(' ').filter { it.isNotEmpty() })
                    if (n <= listed) popular++
                }
            }
            return EmojiSearch(entries, popular)
        }
    }
}
