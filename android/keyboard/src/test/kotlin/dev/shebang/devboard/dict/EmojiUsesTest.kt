package dev.shebang.devboard.dict

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class EmojiUsesTest {
    private fun List<String>.use(from: EmojiUses = EmojiUses.parse("")) = fold(from) { uses, e -> uses.used(e) }

    @Test
    fun whatIsUsedMostComesFirstAndNotWhatWasUsedLast() {
        assertEquals(listOf("🐱", "🚗", "🍕"), listOf("🐱", "🐱", "🐱", "🍕", "🚗").use().order)
    }

    @Test
    fun aNewFavouritePassesAnOldOne() {
        val old = List(60) { "🐱" }.use()
        assertEquals("🚗", List(40) { "🚗" }.use(old).order.first())
    }

    @Test
    fun popularOnesFillUpWithoutRepeats() {
        val shown = listOf("😭", "🐱").use().most(20) { it != "👍" }
        assertEquals(20, shown.size)
        assertEquals(setOf("🐱", "😭"), shown.take(2).toSet())
        assertEquals(shown.distinct(), shown)
        assertTrue("👍" !in shown)
    }

    @Test
    fun itIsReadBackAndTheOlderListKeepsItsOrder() {
        val uses = listOf("🐱", "🚗", "🐱").use()
        assertEquals(uses.toString(), EmojiUses.parse(uses.toString()).toString())
        assertEquals(listOf("🍕", "🐱", "🚗"), EmojiUses.parse("🍕\n🐱\n🚗").order)
        assertEquals(emptyList<String>(), EmojiUses.parse("").order)
    }

    /** Each popular one is in the list that the page shows, or it would silently be left out. */
    @Test
    fun thePopularOnesExist() {
        val all = File("src/main/assets/emoji/emoji.txt").readLines().map { it.substringBefore('\t') }.toSet()
        assertEquals(emptyList<String>(), EmojiUses.parse("").most(99) { it !in all })
    }
}
