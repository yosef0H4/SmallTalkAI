package dev.shebang.devboard.glide

import dev.shebang.devboard.dict.NgramModel
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.commonWords
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.dictionary
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.geometry
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.heldOut
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.language
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.layout
import dev.shebang.devboard.glide.GlideBenchmarkTest.Companion.pct
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Random

/** A part of [GlideBenchmarkTest] in a class of its own, so that the long ones run side by side. */
class GlideContextBenchmarkTest {
    @Test
    fun contextSentences() = GlideBenchmarkTest().run {
        val rnd = Random(2)
        val decoder = StreamingGlideDecoder(language)
        val old = GlideDecoder(dictionary)
        var n = 0
        var old1 = 0
        var noCtx1 = 0
        var ctx1 = 0
        var ctx3 = 0
        for (sentence in heldOut.take(600)) {
            var prevWord: String? = null
            for (w in sentence) {
                if (glideable(w)) {
                    val g = sim.generate(w, rnd) ?: continue
                    n++
                    if (decodeOld(old, g).firstOrNull() == w) old1++
                    if (words(decodeNew(decoder, g, GlideContext(NgramModel.UNKNOWN))).firstOrNull() == w) noCtx1++
                    val c = words(decodeNew(decoder, g, GlideContext(contextOf(prevWord))))
                    if (c.firstOrNull() == w) ctx1++
                    if (w in c.take(3)) ctx3++
                }
                prevWord = w
            }
        }
        println("GLIDE BENCH held-out sentences ($n glided words, previous word known)")
        println("GLIDE BENCH   whole-word decoder:            top-1 ${pct(old1, n)}")
        println("GLIDE BENCH   streaming, no context:         top-1 ${pct(noCtx1, n)}")
        println("GLIDE BENCH   streaming, bigram context:     top-1 ${pct(ctx1, n)}  top-3 ${pct(ctx3, n)}")
        assertTrue("context should help", ctx1 >= noCtx1)
    }
}
