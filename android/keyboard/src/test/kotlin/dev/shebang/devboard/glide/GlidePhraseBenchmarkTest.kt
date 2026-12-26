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
class GlidePhraseBenchmarkTest {
    @Test
    fun phraseStrokes() = GlideBenchmarkTest().run {
        fun run(params: GlideParams): Triple<Int, Int, Int> {
            val rnd = Random(4)
            val decoder = StreamingGlideDecoder(language, params)
            var n = 0
            var joint = 0
            var separate = 0
            for (sentence in heldOut.drop(1200).take(600)) {
                // Runs of 2-4 glide-able words become one stroke.
                var i = 0
                var prevWord: String? = null
                while (i < sentence.size) {
                    if (!glideable(sentence[i])) {
                        prevWord = sentence[i]
                        i++
                        continue
                    }
                    var j = i
                    while (j < sentence.size && j - i < 4 && glideable(sentence[j])) j++
                    val run = sentence.subList(i, j)
                    if (run.size >= 2) {
                        val gestures = run.map { sim.generate(it, rnd) }
                        if (gestures.all { it != null }) {
                            val r = strokePhrase(decoder, gestures.map { it!! }, GlideContext(contextOf(prevWord)), rnd)
                            val got = r?.words?.map { dictionary.lower[it] } ?: emptyList()
                            var ctxWord = prevWord
                            for ((k, w) in run.withIndex()) {
                                n++
                                if (got.getOrNull(k) == w) joint++
                                val single = words(decodeNew(decoder, gestures[k]!!, GlideContext(contextOf(ctxWord))))
                                if (single.firstOrNull() == w) separate++
                                ctxWord = w
                            }
                        }
                    }
                    prevWord = sentence[j - 1]
                    i = j
                }
            }
            return Triple(n, joint, separate)
        }
        val (n, joint, separate) = run(GlideParams())
        val (_, naive, _) = run(GlideParams(leadInCost = 1e6f, leadOutCost = 1e6f))
        println("GLIDE BENCH phrase strokes (2-4 words per stroke with the travel to and from the space bar, $n words)")
        println("GLIDE BENCH   one stroke: ${pct(joint, n)}   same, travel treated as letters: ${pct(naive, n)}   " +
            "one stroke per word: ${pct(separate, n)}")
        assertTrue("approach handling should help", joint > naive)
    }
}
