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
class GlideRevisionBenchmarkTest {
    @Test
    fun revisionSequences() = GlideBenchmarkTest().run {
        val s = runRevisions(GlideParams(), heldOut.drop(600).take(600), 3)
        println("GLIDE BENCH revision (sentences glided word by word; each glide may rewrite up to " +
            "${StreamingGlideDecoder.MAX_HISTORY} earlier glided words)")
        println("GLIDE BENCH   words right when glided: ${pct(s.rightWhenGlided, s.words)}   " +
            "at the end of the sentence: ${pct(s.rightAtEnd, s.words)}")
        println("GLIDE BENCH   rewrites that fixed a word: ${s.fixed}   that broke a right word: ${s.broken}")
        assertTrue("revision should fix more words than it breaks", s.fixed > s.broken)
        assertTrue("revision should not lower accuracy", s.rightAtEnd >= s.rightWhenGlided)
    }
}
