package dev.shebang.devboard.dict

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.math.exp

/** The odds of a word's first letter, worked out from the context's followers alone, match weighing every word. */
class LetterPriorFirstTest {
    private val dictionary get() = NgramModelTest.dictionary
    private val data: NgramData by lazy { File(System.getenv("DEVBOARD_NGRAMS") ?: "src/main/assets/dict/en_ngrams.bin").inputStream().use { NgramData.load(it) } }

    private fun idx(w: String) = dictionary.indexOfLower(w).also { assertTrue("$w missing", it >= 0) }

    /** Both ways, for the context before [words] (UNKNOWN, the sentence start, or one or two words). */
    private fun assertSame(lm: NgramModel, context2: Int, context1: Int) {
        val cw = Suggester.CONTEXT_WEIGHT
        val weight = { i: Int -> exp(-(cw * lm.cost3(i, context2, context1) + (1 - cw) * lm.unigramCost(i)).toDouble()) }
        val uni = { i: Int -> exp(-lm.unigramCost(i).toDouble()) }
        val prior = LetterPrior(dictionary, weight)
        val slow = assertNotNull(prior.next("")).let { prior.next("")!! }
        val unseen = exp(-(cw * lm.unseenCost(context2, context1)).toDouble())
        val fast = prior.first(LetterPrior.letterSums(dictionary, uni), uni, unseen, lm.followers(context2, context1))!!
        for (c in 0 until 26) assertEquals("${'a' + c} after ($context2, $context1)", slow[c], fast[c], 1e-4f + slow[c] * 1e-3f)
        assertTrue(fast[LetterPrior.END].isNaN())
    }

    private fun assertSameEverywhere(lm: NgramModel) {
        assertSame(lm, NgramModel.UNKNOWN, NgramModel.UNKNOWN)
        assertSame(lm, NgramModel.UNKNOWN, NgramModel.SENTENCE_START)
        assertSame(lm, NgramModel.SENTENCE_START, lm.contextOf(idx("thank")))
        assertSame(lm, lm.contextOf(idx("thank")), lm.contextOf(idx("you")))
        assertSame(lm, lm.contextOf(idx("in")), lm.contextOf(idx("the")))
        assertSame(lm, NgramModel.UNKNOWN, lm.contextOf(idx("take")))
        // A word the corpus has no pairs for leaves only the user's own.
        assertSame(lm, NgramModel.UNKNOWN, lm.contextOf(idx("kubectl").takeIf { it >= 0 } ?: idx("helm")))
    }

    @Test
    fun matchesWeighingEveryWord() = assertSameEverywhere(NgramModel.build(dictionary, data, null))

    @Test
    fun matchesWithTheUsersOwnPairs() {
        val personal = PersonalSnapshot(
            listOf(PersonalWord("helm", "helm", 400, true), PersonalWord("take", "take", 400, true)),
            mapOf(PersonalSnapshot.pairKey("take", "helm") to 40, PersonalSnapshot.pairKey("the", "helm") to 3),
            800,
        )
        val lm = NgramModel.build(dictionary, data, personal)
        assertSameEverywhere(lm)
        assertSame(lm, lm.contextOf(idx("in")), lm.contextOf(idx("the")))
    }
}
