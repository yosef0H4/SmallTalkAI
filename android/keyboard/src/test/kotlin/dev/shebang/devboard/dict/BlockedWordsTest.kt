package dev.shebang.devboard.dict

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** The blocked words (slurs): the shipped lists hold none, and words that only look like one stay. */
class BlockedWordsTest {
    private val blocked = File("src/main/assets/${BlockedWords.ASSET}").useLines { BlockedWords.parse(it) }

    @Test
    fun theHashIsTheToolsScripts() {
        // FNV-1a 64 of "a", as tools/blocked_words.py computes it.
        assertEquals(java.lang.Long.parseUnsignedLong("af63dc4c8601ec8c", 16), BlockedWords.hash("a"))
    }

    @Test
    fun theShippedListsHoldNoBlockedWord() {
        assertFalse(blocked.isEmpty)
        val lists = File("src/main/assets/dict").listFiles { f -> f.name.endsWith(".txt") && (f.name.startsWith("en_") || f.name.startsWith("pack_")) }!!
        assertTrue(lists.size >= 5)
        for (f in lists) {
            val found = f.useLines { lines -> lines.map { it.substringBefore('\t') }.filter { blocked.isBlockedLower(it.lowercase()) }.count() }
            assertEquals("${f.name} holds blocked words", 0, found)
        }
    }

    @Test
    fun wordsThatOnlyLookLikeOneStay() {
        for (w in listOf("chin", "raccoon", "dike", "fan", "fang", "spice", "japan", "wetland", "squash", "tardy", "retardant", "regard", "negotiate", "niger")) {
            assertFalse(w, blocked.isBlockedLower(w))
        }
    }
}
