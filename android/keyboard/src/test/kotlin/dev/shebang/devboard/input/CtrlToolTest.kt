package dev.shebang.devboard.input

import dev.shebang.devboard.ime.Lang
import dev.shebang.devboard.ime.LayoutRepository
import dev.shebang.devboard.layout.KeyAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class CtrlToolTest {
    private fun layouts() = LayoutRepository { File("src/main/assets/$it").readText() }

    @Test
    fun theLettersOfAComputerWorkInEitherCase() {
        assertEquals(listOf(CtrlTool.ALL, CtrlTool.UNDO, CtrlTool.CUT, CtrlTool.COPY, CtrlTool.PASTE, CtrlTool.REDO), "azXCvy".map { CtrlTool.of(it.toString()) })
        for (other in listOf("b", "", "cc", null)) assertNull(CtrlTool.of(other))
    }

    /** Every tool has its key in both alphabets. */
    @Test
    fun bothAlphabetsHaveThemAll() {
        for (lang in listOf(Lang.ENGLISH, Lang.ARABIC)) {
            val found = layouts().text(lang).rows.flatMap { it.keys }.mapNotNull { CtrlTool.of(it.text) }
            assertEquals(lang.code, CtrlTool.entries.toSet(), found.toSet())
            assertEquals(lang.code, CtrlTool.entries.size, found.size)
        }
    }

    @Test
    fun ctrlIsBesideTheSymbolsKeyOnEveryPageWithRoom() {
        val l = layouts().apply { ctrlKey = true }
        val pages = listOf(l.text(Lang.ENGLISH), l.symbols(Lang.ENGLISH, LayoutRepository.Page.SYMBOLS), l.symbols(Lang.ENGLISH, LayoutRepository.Page.MORE))
        for (page in pages) assertEquals(KeyAction.CTRL, page.rows.last().keys[1].keyAction)
        assertTrue(l.symbols(Lang.ENGLISH, LayoutRepository.Page.PAD).rows.flatMap { it.keys }.none { it.keyAction == KeyAction.CTRL })
        assertTrue(l.terminal.items.none { it.mod == "ctrl" })
        assertTrue(layouts().terminal.items.any { it.mod == "ctrl" })
    }

    @Test
    fun theArabicPagesHaveArabicMarks() {
        val keys = layouts().symbols(Lang.ARABIC, LayoutRepository.Page.SYMBOLS).rows.flatMap { it.keys }
        for ((arabic, latin) in listOf("،" to ",", "؛" to ";", "؟" to "?")) assertTrue(arabic, latin in keys.first { it.text == arabic }.alternates)
    }
}
