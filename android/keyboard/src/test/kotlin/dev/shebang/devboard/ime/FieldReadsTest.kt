package dev.shebang.devboard.ime

import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.view.inputmethod.InputConnection
import dev.shebang.devboard.dict.Suggester
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.Executor

/** How much of the field the keyboard reads while a word is typed: each read waits on the app (B29). */
class FieldReadsTest {
    private val dictionary = PickThenPunctuationTest.packs
    private val lm = PickThenPunctuationTest.packsLm
    private val fake = FakeInputConnection()
    /**
     * Reads of 4,000 characters after the cursor: only the check that a word stands elsewhere in the text makes
     * them (the identifiers' read at a word's start takes 1,000 after).
     */
    private var bigReads = 0
    /** The words the strip offered a correction for. */
    private val correctionsFor = ArrayList<String>()
    private val field = object : InputConnection by fake {
        override fun getTextAfterCursor(n: Int, flags: Int): CharSequence? {
            if (n >= 4000) bigReads++
            return fake.getTextAfterCursor(n, flags)
        }
    }
    private val controller = TextInputController(
        { field },
        object : TextInputController.Ui {
            override fun showCandidates(words: List<String>) = Unit
            override fun setComposing(composing: Boolean) = Unit
            override fun showCorrection(typed: String, fix: String, other: String?) {
                correctionsFor += typed
            }
        },
        Executor { it.run() },
        Handler(Looper.getMainLooper()),
        postToMain = { it.run() },
    ).also {
        it.startInput(FieldInfo.from(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT, 0))
        it.suggester = Suggester(dictionary, null, FloatArray(dictionary.size) { i -> kotlin.math.exp(-lm.unigramCost(i).toDouble()).toFloat() }, lm)
        it.predictionModel = dictionary to lm
        it.settings = it.settings.copy(autocorrect = true)
    }

    @Test
    fun theTextAroundIsReadOnlyWhenACorrectionIsFound() {
        // R45: whether the word stands elsewhere in the text was asked at every letter, two reads of 4,000
        // characters each, though it matters only when space would correct the word.
        for (c in "everything") controller.typeText(c.toString())
        assertEquals("one read per correction found, none otherwise: $correctionsFor", correctionsFor.size, bigReads)
        assertTrue("fewer than one per letter ($bigReads)", bigReads < "everything".length)
    }

    @Test
    fun aWordThatStandsElsewhereIsStillNotOfferedAsACorrection() {
        // The check still runs where it matters: "teh" already in the text is a name the user means.
        fake.commitText("teh said hello. ", 1)
        controller.onSelectionChanged(0, 0, fake.cursor, fake.cursor, -1, -1)
        correctionsFor.clear()
        for (c in "teh") controller.typeText(c.toString())
        assertTrue(correctionsFor.toString(), "teh" !in correctionsFor)
    }
}
