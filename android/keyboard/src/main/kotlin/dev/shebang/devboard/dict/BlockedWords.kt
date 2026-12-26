package dev.shebang.devboard.dict

/**
 * Slurs: never offered, glided, predicted or corrected to, whichever list they come from (the built-in words,
 * a pack, a list the user imported, or words the keyboard learned). Typed letter by letter they are left as
 * typed, and Android's personal dictionary, the user's own list, can still add one. The list
 * ([ASSET], written by tools/blocked_words.py) holds each word's [hash], not the word.
 */
class BlockedWords(private val hashes: Set<Long>) {
    /** Whether [lower], a lowercase word, is blocked. */
    fun isBlockedLower(lower: String): Boolean = hashes.isNotEmpty() && hash(lower) in hashes

    val isEmpty: Boolean get() = hashes.isEmpty()

    companion object {
        const val ASSET = "dict/blocked.txt"
        val NONE = BlockedWords(emptySet())

        /** FNV-1a, 64 bits, over the word's UTF-16 units; tools/blocked_words.py computes the same. */
        fun hash(lower: String): Long {
            var h = -0x340d631b7bdddcdbL // 0xcbf29ce484222325
            for (c in lower) {
                h = h xor c.code.toLong()
                h *= 0x100000001b3L
            }
            return h
        }

        /** One hexadecimal hash per line; "#" comments and blank lines skipped. */
        fun parse(lines: Sequence<String>): BlockedWords =
            BlockedWords(lines.map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("#") }.mapTo(HashSet()) { java.lang.Long.parseUnsignedLong(it, 16) })
    }
}
