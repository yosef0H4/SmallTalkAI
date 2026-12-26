package dev.shebang.devboard.text

/**
 * The letters the keyboard has keys for, as small numbers for the engine's arrays: Latin a..z at 0..25 and Arabic
 * from [ARABIC]. Slot 26 is no letter: the letter odds keep a word's end there.
 *
 * And [fold], the form words are looked up by. For Latin it is the lowercase. For Arabic, the hamza on or under a
 * carrier goes ("أحمد" is found by "احمد"), as many people leave it out when they type; the word list's own spelling
 * is what gets written. A folded word is as long as the word, so positions in one hold in the other.
 */
object Letters {
    private const val ARABIC_LETTERS = "ءؤئابةتثجحخدذرزسشصضطظعغفقكلمنهوىي"
    const val ARABIC = 27
    const val COUNT = 60

    private const val FIRST = 'ء'
    private const val LAST = 'ٱ'
    private val slots = IntArray(LAST - FIRST + 1) { ARABIC_LETTERS.indexOf(FIRST + it).let { i -> if (i < 0) -1 else ARABIC + i } }

    /** The slot of a lowercase letter, or -1. */
    fun index(c: Char): Int = when (c) {
        in 'a'..'z' -> c - 'a'
        in FIRST..LAST -> slots[c - FIRST]
        else -> -1
    }

    /** The letter of a slot; 0 for the slot that has none. */
    fun char(i: Int): Char = when {
        i in 0..25 -> 'a' + i
        i in ARABIC until COUNT -> ARABIC_LETTERS[i - ARABIC]
        else -> 0.toChar()
    }

    fun isLetter(c: Char) = index(c) >= 0

    /** How many letters the alphabet of slot [i] has. */
    fun alphabet(i: Int) = if (i < ARABIC) 26 else ARABIC_LETTERS.length

    // Learned offsets lie in one array: across then down for Latin, then the same for Arabic.
    const val OFFSETS = 52 + 2 * (COUNT - ARABIC)
    fun across(i: Int) = if (i < ARABIC) i else 52 + i - ARABIC
    fun down(i: Int) = if (i < ARABIC) 26 + i else 52 + (COUNT - ARABIC) + i - ARABIC

    fun isArabic(c: Char) = c in '\u0600'..'\u06FF' || c in '\u0750'..'\u077F'

    /** Vowel signs and the like, written over or under the letter before them. */
    fun isMark(c: Char) = c in '\u064B'..'\u065F' || c == '\u0670'

    private fun bare(c: Char): Char = when (c) {
        'أ', 'إ', 'آ', 'ٱ' -> 'ا'
        'ؤ' -> 'و'
        'ئ' -> 'ي'
        else -> c
    }

    /** The form [word] is looked up by. */
    fun fold(word: String): String {
        val lower = word.lowercase()
        var i = 0
        while (i < lower.length && bare(lower[i]) == lower[i]) i++
        if (i == lower.length) return lower
        val out = lower.toCharArray()
        while (i < out.size) {
            out[i] = bare(out[i])
            i++
        }
        return String(out)
    }
}
