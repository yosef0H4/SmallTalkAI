package dev.shebang.devboard.dict

import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** Completions of a word being typed, over the real word lists with every pack on, as the keyboard has them. */
class CompletionsTest {
    private val all by lazy { BuiltInWords.all() }
    private val suggester by lazy {
        val lm = File("src/main/assets/dict/en_ngrams.bin").inputStream().use { NgramModel.build(all, NgramData.load(it), null) }
        Suggester(all, null, FloatArray(all.size) { kotlin.math.exp(-lm.unigramCost(it).toDouble()).toFloat() }, lm)
    }

    private fun offered(typed: String) = suggester.suggest(typed, 3).map { it.word.lowercase() }

    @Test
    fun theCommonestWordsAreOfferedAfterTheirFirstLetters() {
        // B33: only the first 400 words of a prefix's alphabetical range were scored, so after "t" the strip
        // offered take, talk and T, never the or to; after "co" cold, never could or come.
        assertTrue(offered("t").toString(), "the" in offered("t"))
        assertTrue(offered("w").toString(), offered("w").any { it in setOf("with", "would", "what", "will") })
        assertTrue(offered("co").toString(), offered("co").any { it in setOf("could", "come") })
        assertTrue(offered("mo").toString(), offered("mo").any { it in setOf("more", "most") })
        assertTrue(offered("con").toString(), offered("con").any { it.startsWith("con") })
    }

    @Test
    fun scoringAWholeFirstLettersRangeStaysQuick() {
        suggester.suggest("s", 3)
        val t0 = System.nanoTime()
        repeat(20) { suggester.suggest("s", 3) }
        val ms = (System.nanoTime() - t0) / 20 / 1_000_000.0
        println("COMPLETIONS 's' (the largest range): %.2f ms a call".format(ms))
        assertTrue("$ms ms", ms < 50)
    }
}
