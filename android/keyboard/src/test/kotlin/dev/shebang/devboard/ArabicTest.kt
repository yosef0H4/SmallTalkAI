package dev.shebang.devboard

import dev.shebang.devboard.dict.Dictionary
import dev.shebang.devboard.dict.NgramModel
import dev.shebang.devboard.dict.SlipCost
import dev.shebang.devboard.dict.Suggester
import dev.shebang.devboard.glide.GestureSimulator
import dev.shebang.devboard.glide.GlideContext
import dev.shebang.devboard.glide.GlideLanguage
import dev.shebang.devboard.glide.KeyLayoutModel
import dev.shebang.devboard.glide.StreamingGlideDecoder
import dev.shebang.devboard.glide.TapModel
import dev.shebang.devboard.ime.Lang
import dev.shebang.devboard.layout.FieldVariant
import dev.shebang.devboard.layout.KeyboardGeometry
import dev.shebang.devboard.layout.LayoutParser
import dev.shebang.devboard.text.Letters
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.util.Random
import kotlin.math.exp

/** Arabic, with the words, the model and the keys the app ships. */
class ArabicTest {
    private companion object {
        const val ASSETS = "src/main/assets/"
        const val DENSITY = 2.625f
        val dictionary: Dictionary by lazy { File(ASSETS + Lang.ARABIC.words).useLines { Dictionary.parse(it) } }
        val lm: NgramModel by lazy { File(ASSETS + Lang.ARABIC.ngrams).inputStream().use { NgramModel.load(it, dictionary) } }
        val suggester by lazy { Suggester(dictionary, null, FloatArray(dictionary.size) { exp(-lm.unigramCost(it)) }, lm) }
        val geometry = KeyboardGeometry(
            LayoutParser.parse(File(ASSETS + Lang.ARABIC.layout).readText()),
            FieldVariant.PLAIN, 1080, (4 * 52 * DENSITY).toInt(), false, 5 * DENSITY, 8 * DENSITY, 1,
        )
        val layout = KeyLayoutModel.build(1, geometry.letterKeyWidth, geometry.rowHeightPx) { c ->
            geometry.letterKey(c)?.let { it.centerX to it.centerY }
        }
        val heldOut by lazy {
            File("src/test/resources/glide/heldout_arabic.tsv").readLines().filter { !it.startsWith("#") }.map { it.split(' ') }
        }
    }

    private fun context(word: String?): Int {
        if (word == null) return NgramModel.SENTENCE_START
        val i = dictionary.indexOf(word)
        return if (i < 0) NgramModel.UNKNOWN else lm.contextOf(i)
    }

    @Test
    fun hamzaIsPutBack() {
        for ((typed, meant) in listOf("الى" to "إلى", "انا" to "أنا", "لان" to "لأن", "احمد" to "أحمد", "انشاء" to "إنشاء", "اين" to "أين")) {
            assertEquals(meant, suggester.autocorrect(typed))
        }
    }

    @Test
    fun wordEndsAreMended() {
        assertTrue("مدرسة" in suggester.suggest("مدرسه", 3).map { it.word })
        assertEquals("الجامعة", suggester.autocorrect("الجامعه"))
    }

    @Test
    fun rightWordsStay() {
        for (word in listOf("إلى", "على", "شكرا", "مرحبا", "السلام", "كتاب", "هذا")) assertNull(word, suggester.autocorrect(word))
        // Names, dialect and vowel signs are left as they were typed.
        for (word in listOf("زززز", "كُتِبَ")) assertNull(word, suggester.autocorrect(word))
    }

    @Test
    fun completionsAreOffered() {
        assertTrue("السلام" in suggester.suggest("السلا", 3).map { it.word })
        assertTrue("شكرا" in suggester.suggest("شكر", 3).map { it.word })
    }

    @Test
    fun theNextWordIsPredicted() {
        val after = lm.predict(NgramModel.SENTENCE_START, context("السلام"), 3).map { dictionary.words[it] }
        assertTrue("$after", "عليكم" in after)
    }

    @Test
    fun everyLetterHasAKeyOrAnAlternate() {
        val typed = geometry.keys.flatMap { listOf(it.def.text) + it.def.alternates }.toSet()
        for (c in "ءآأؤإئابةتثجحخدذرزسشصضطظعغفقكلمنهوىي") assertTrue("$c", c.toString() in typed)
    }

    @Test
    fun swipesAreRead() {
        val sim = GestureSimulator(layout, DENSITY)
        val decoder = StreamingGlideDecoder(GlideLanguage.build(dictionary, lm, null, null))
        val rnd = Random(3)
        var n = 0
        var first = 0
        var three = 0
        var spelled = 0
        for (sentence in heldOut.take(250)) {
            var before: String? = null
            for (w in sentence) {
                val g = if (dictionary.contains(w)) sim.generate(w, rnd) else null
                if (g != null) {
                    n++
                    decoder.begin(layout, GlideContext(context(before)), g.t[0])
                    for (i in 0 until g.count) decoder.addPoint(g.x[i], g.y[i], g.t[i])
                    val words = decoder.finish()?.alternatives.orEmpty()
                    if (words.firstOrNull()?.let { dictionary.lower[it] } == Letters.fold(w)) first++
                    if (words.take(3).any { dictionary.lower[it] == Letters.fold(w) }) three++
                    if (words.firstOrNull()?.let { dictionary.words[it] } == w) spelled++
                }
                before = w
            }
        }
        println("ARABIC GLIDE $n words: top-1 ${100 * first / n}% top-3 ${100 * three / n}%, spelled as meant ${100 * spelled / n}%")
        assertTrue("top-1 $first of $n", first >= 0.75 * n)
        assertTrue("top-3 $three of $n", three >= 0.88 * n)
    }

    /** Taps that miss: a neighbouring key instead of one letter, in common words. */
    @Test
    fun slipsAreCorrectedAndWordsAreNotSpoiled() {
        val rnd = Random(5)
        val words = heldOut.flatten().filter { it.length in 4..9 && dictionary.contains(it) }.take(1500)
        val taps = TapModel(layout, DENSITY)
        var right = 0
        var spoiled = 0
        for (w in words) {
            val at = 1 + rnd.nextInt(w.length - 1)
            val slot = Letters.index(Letters.fold(w)[at])
            if (!layout.hasSlot(slot)) continue
            val side = if (rnd.nextBoolean()) 1 else -1
            val typed = Letters.fold(w).toCharArray()
            // The finger comes down just past the edge of the key that was meant.
            val x = layout.centerX[slot] + side * 0.62f * layout.pitchX
            typed[at] = layout.nearestLetter(x, layout.centerY[slot])
            val where = SlipCost.Taps { i, a, b ->
                val aimed = Letters.index(typed[i])
                if (i == at) taps.cost(x, layout.centerY[slot], a, b)
                else if (layout.hasSlot(aimed)) taps.cost(layout.centerX[aimed], layout.centerY[aimed], a, b) else null
            }
            if (suggester.suggest(String(typed), 3, where).any { Letters.fold(it.word) == Letters.fold(w) }) right++
            val changed = suggester.autocorrect(w)
            if (changed != null && Letters.fold(changed) != Letters.fold(w)) spoiled++
        }
        println("ARABIC TAPS ${words.size} words: slip mended in the strip ${100 * right / words.size}%, right words changed $spoiled")
        assertTrue("$right of ${words.size}", right >= 0.75 * words.size)
        assertEquals(0, spoiled)
    }

    private fun IntArray?.orEmpty() = this ?: IntArray(0)
}
