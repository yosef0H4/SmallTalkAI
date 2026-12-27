package dev.shebang.devboard.ime

import dev.shebang.devboard.dict.PersonalWords
import dev.shebang.devboard.dict.Suggester
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/** Keyboards come and go; the words are read once and stay with none of them. */
class LanguageLoaderTest {
    private val opened = LinkedBlockingQueue<String>()
    @Volatile
    private var system = emptyList<SystemUserDictionary.Word>()
    private val loader = LanguageLoader(
        Files.createTempDirectory("devboard").toFile(), PersonalWords(null), Lang.ARABIC,
        { opened.add(it); File("src/main/assets", it).inputStream() }, { system },
    )

    private class Keyboard : LanguageLoader.Listener {
        val bundles = LinkedBlockingQueue<LanguageBundle>()
        override fun onDictionary(suggester: Suggester) = Unit
        override fun onLanguage(bundle: LanguageBundle) { bundles.add(bundle) }
        fun next(): LanguageBundle? = bundles.poll(60, TimeUnit.SECONDS)
    }

    private fun firstKeyboard() = Keyboard().also { loader.add(it); loader.ensureLoading() }

    @Test
    fun theNextKeyboardGetsTheSameWordsAtOnce() {
        val first = firstKeyboard()
        val words = first.next()!!
        loader.remove(first)
        val read = opened.size
        val second = Keyboard()
        loader.add(second)
        loader.ensureLoading()
        assertSame(words, second.bundles.poll())
        // Nothing changed, so nothing is built or read again.
        assertNull(second.bundles.poll(1, TimeUnit.SECONDS))
        assertEquals(read, opened.size)
    }

    @Test
    fun aClosedKeyboardHearsNothingAndIsLetGo() {
        var first: Keyboard? = firstKeyboard()
        first!!.next()!!
        loader.remove(first)
        val second = Keyboard()
        loader.add(second)
        second.next()!!
        loader.rebuild()
        second.next()!!
        assertTrue(first.bundles.isEmpty())
        val gone = java.lang.ref.WeakReference(first)
        first = null
        for (i in 1..50) if (gone.get() != null) { System.gc(); Thread.sleep(20) }
        assertNull(gone.get())
    }

    @Test
    fun aWordAddedWhileNoKeyboardWasThereArrives() {
        val first = firstKeyboard()
        assertTrue(first.next()!!.dictionary.indexOfLower("زقفوطي") < 0)
        loader.remove(first)
        system = listOf(SystemUserDictionary.Word("زقفوطي", 200))
        val second = Keyboard()
        loader.add(second)
        second.next()!!
        assertTrue(second.next()!!.dictionary.indexOfLower("زقفوطي") >= 0)
    }
}
