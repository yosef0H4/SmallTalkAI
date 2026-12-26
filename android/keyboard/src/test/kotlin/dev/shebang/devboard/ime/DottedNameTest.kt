package dev.shebang.devboard.ime

import android.os.Handler
import android.os.Looper
import android.text.InputType
import dev.shebang.devboard.dict.NgramModelTest
import dev.shebang.devboard.dict.Suggester
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.Executor

/**
 * A full stop typed after a space moves onto the word before ("the ." becomes "the."), but one that starts a dotted
 * name the word lists know (".net", ".env", ".gitignore") stays with it: "I use .net".
 */
class DottedNameTest {
    companion object {
        /** The word lists with every pack, as the keyboard has them by default, and the word model over them. */
        val packs by lazy { dev.shebang.devboard.dict.BuiltInWords.all() }
        val packsLm by lazy { java.io.File("src/main/assets/dict/en_ngrams.bin").inputStream().use { dev.shebang.devboard.dict.NgramModel.load(it, packs) } }
    }
    private val dictionary = packs
    private val lm = packsLm
    /** Names the user kept joined at a full stop. */
    private val kept = mutableSetOf<String>()
    private val ic = FakeInputConnection()
    private var strip: List<String> = emptyList()
    private val controller = TextInputController(
        { ic },
        object : TextInputController.Ui {
            override fun showCandidates(words: List<String>) { strip = words }
            override fun setComposing(composing: Boolean) = Unit
        },
        Executor { it.run() },
        Handler(Looper.getMainLooper()),
        object : TextInputController.Learner {
            override fun learnWord(word: String, previous: String?, sentenceStart: Boolean) = Unit
            override fun learnGlide(observations: FloatArray) = Unit
            override fun correction(stroke: FloatArray?, word: Int, dictionary: dev.shebang.devboard.dict.Dictionary) = Unit
            override fun keepJoined(word: String) { kept += word.lowercase() }
        },
        postToMain = { it.run() },
    ).also {
        it.knowsPersonalWord = { w -> w in kept }
        it.startInput(FieldInfo.from(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT, 0))
        it.suggester = Suggester(dictionary, null, FloatArray(dictionary.size) { i -> kotlin.math.exp(-lm.unigramCost(i).toDouble()).toFloat() }, lm)
        it.predictionModel = dictionary to lm
        it.settings = it.settings.copy(autocorrect = true, nextWord = true)
    }

    private fun type(s: String) {
        for (c in s) {
            if (c == ' ') controller.space() else controller.typeText(c.toString())
            report()
        }
    }

    /** Reports the cursor to the controller, as the app does after each edit. */
    private fun report() = controller.onSelectionChanged(ic.cursor, ic.cursor, ic.cursor, ic.cursor, -1, -1)

    @Test
    fun aDottedNameAfterASpaceKeepsItsFullStop() {
        type("I use .net every day ")
        assertEquals("I use .net every day ", ic.toString())
    }

    @Test
    fun aDotfileKeepsItsFullStop() {
        type("add it to .gitignore ")
        assertEquals("add it to .gitignore ", ic.toString())
    }

    @Test
    fun aDottedNameInCapitalsStaysAsTyped() {
        type("I like .NET ")
        assertEquals("I like .NET ", ic.toString())
    }

    @Test
    fun aDottedNameBeforePunctuation() {
        type("edit the .env.")
        assertEquals("edit the .env.", ic.toString())
    }

    @Test
    fun aFullStopThenAnOrdinaryWordStillEndsTheSentence() {
        type("I went home .then")
        controller.space()
        assertTrue(ic.toString(), ic.toString().startsWith("I went home. "))
    }

    @Test
    fun aFullStopStandingAloneIsLeftAlone() {
        type(". net ")
        assertTrue(ic.toString(), !ic.toString().contains(".net"))
    }

    @Test
    fun aCapitalTheSentenceEndGaveIsNotTheName() {
        // In a field that capitalises sentences, shift comes on after "use." and the word is typed "Net".
        type("I use .")
        controller.typeText("N")
        report()
        type("et ")
        assertEquals("I use .net ", ic.toString())
    }
}
