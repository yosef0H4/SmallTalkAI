package dev.shebang.devboard.ime

import android.os.Handler
import android.os.Looper
import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.concurrent.Executor

/** Swiping left from backspace deletes whole words, previewed as a selection. */
class DeleteWordsTest {
    private val ic = FakeInputConnection()
    private val controller = TextInputController(
        { ic },
        object : TextInputController.Ui {
            override fun showCandidates(words: List<String>) = Unit
            override fun setComposing(composing: Boolean) = Unit
        },
        Executor { it.run() },
        Handler(Looper.getMainLooper()),
        postToMain = { it.run() },
    ).also { it.startInput(FieldInfo.from(InputType.TYPE_CLASS_TEXT, 0)) }

    private fun at(text: String) {
        ic.commitText(text, 1)
        controller.onSelectionChanged(0, 0, ic.cursor, ic.cursor, -1, -1)
    }

    @Test
    fun swipingPreviewsThenDeletesWords() {
        at("hello big world ")
        controller.previewDeleteWords(1)
        assertEquals("world ", ic.getSelectedText(0))
        controller.previewDeleteWords(2)
        assertEquals("big world ", ic.getSelectedText(0))
        controller.previewDeleteWords(1)
        controller.deleteWords(1)
        assertEquals("hello big ", ic.toString())
    }

    @Test
    fun holdingBackspaceTakesAWordAtATime() {
        at("hello big world")
        controller.backspaceWord()
        assertEquals("hello big ", ic.toString())
        controller.backspaceWord()
        assertEquals("hello ", ic.toString())
        controller.backspaceWord()
        assertEquals("", ic.toString())
        // Nothing left: an ordinary backspace, which does nothing.
        controller.backspaceWord()
        assertEquals("", ic.toString())
    }

    @Test
    fun aNewFieldDoesNotUseTheLastFieldsCursor() {
        // B48: the cursor reported in the last field (40) drove the swipe's selection in the next one, which
        // Android describes in EditorInfo, not in a report: nothing was deleted and the cursor jumped to 40.
        at("x".repeat(40))
        ic.text.setLength(0)
        ic.text.append("a prefilled field with several words in it, longer than forty characters")
        ic.cursor = ic.text.length
        controller.startInput(FieldInfo.from(InputType.TYPE_CLASS_TEXT, 0))
        controller.previewDeleteWords(1)
        controller.deleteWords(1)
        assertEquals("a prefilled field with several words in it, longer than forty ", ic.toString())
        assertEquals(ic.text.length, ic.cursor)
    }

    @Test
    fun aWordBeingTypedGoesWhole() {
        at("hello ")
        for (c in "wor") controller.typeText(c.toString())
        controller.backspaceWord()
        assertEquals("hello ", ic.toString())
    }

    @Test
    fun aPasswordFieldStillDeletesOneCharacter() {
        controller.startInput(FieldInfo.from(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD, 0))
        at("secret words")
        controller.backspaceWord()
        assertEquals("secret word", ic.toString())
    }

    @Test
    fun swipingBackCancels() {
        at("hello world")
        controller.previewDeleteWords(1)
        controller.previewDeleteWords(0)
        controller.deleteWords(0)
        assertEquals("hello world", ic.toString())
        assertEquals(11, ic.cursor)
    }

    @Test
    fun punctuationAndLineBreaksAreStopsOfTheirOwn() {
        at("one, two\nthree")
        controller.previewDeleteWords(1)
        assertEquals("three", ic.getSelectedText(0))
        controller.previewDeleteWords(2)
        assertEquals("\nthree", ic.getSelectedText(0))
        controller.previewDeleteWords(4)
        assertEquals(", two\nthree", ic.getSelectedText(0))
        controller.deleteWords(4)
        assertEquals("one", ic.toString())
    }

    @Test
    fun withoutAKnownCursorTheWordsStillGo() {
        ic.commitText("keep these words", 1)
        controller.deleteWords(2)
        assertEquals("keep ", ic.toString())
    }
}
