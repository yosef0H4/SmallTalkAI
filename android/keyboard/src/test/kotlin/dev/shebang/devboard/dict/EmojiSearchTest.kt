package dev.shebang.devboard.dict

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class EmojiSearchTest {
    private val search = File("src/main/assets/${EmojiSearch.ASSET}").useLines { EmojiSearch.parse(it) }

    @Test
    fun namesFindEmojiInBothLanguages() {
        for ((query, emoji) in listOf("fire" to "🔥", "pizza" to "🍕", "cat" to "🐈", "thumbs up" to "👍", "قلب" to "❤️", "نار" to "🔥", "بيتزا" to "🍕")) {
            assertTrue("$query: ${search.find(query, 12)}", emoji in search.find(query, 12))
        }
    }

    @Test
    fun aWordHalfTypedIsEnough() = assertTrue("🍕" in search.find("piz", 12))

    @Test
    fun capitalsDoNotMatter() = assertEquals(search.find("dog", 5), search.find("Dog", 5))

    @Test
    fun nothingIsFoundForNothing() {
        assertTrue(search.find("qqqq", 5).isEmpty())
    }

    @Test
    fun withoutWordsTheMostUsedOnesShow() = assertEquals("😂", search.find(" ", 5).first())

    @Test
    fun aFeelingFindsItsEmoji() {
        for ((query, emoji) in listOf(
            "happy" to "😊", "embarrassed" to "😳", "idk" to "🤷", "lol" to "😂", "lazy" to "🦥", "broke" to "💸", "jealous" to "😒",
            "good job" to "👏", "lawyer" to "🧑‍⚖️", "cringe" to "😬", "awkward" to "😬", "congratulations" to "🎉",
            "محرج" to "😳", "تعبان" to "😴", "زعلان" to "😢", "مبروك" to "🎉", "جوعان" to "😋", "رمضان" to "🌙", "ملل" to "🥱",
        )) assertTrue("$query: ${search.find(query, 16)}", emoji in search.find(query, 16))
    }

    @Test
    fun theOneMeantMostComesFirst() {
        assertTrue("😊" in search.find("happy", 4))
        assertTrue("😢" in search.find("sad", 6))
    }

    @Test
    fun aSlipIsForgiven() {
        assertTrue("🎉" in search.find("congradulations", 10))
        assertTrue("😳" in search.find("embarassed", 10))
        assertTrue("🍕" in search.find("pizaz", 10))
    }

    @Test
    fun wordsAreOfferedToGoOnWith() {
        assertTrue("sad" in search.suggest("", false, 10))
        assertTrue("حزين" in search.suggest("", true, 10))
        assertTrue(search.suggest("birt", false, 6).toString(), "birthday" in search.suggest("birt", false, 6))
        // Near in meaning, and in the language that was typed.
        val near = search.suggest("sad", false, 10)
        assertTrue(near.toString(), near.any { it in setOf("cry", "crying", "upset", "tears", "sorry", "hurt") })
        assertTrue(near.toString(), near.all { w -> w.all { it.code < 128 } })
        // Every offered word finds something.
        for (q in listOf("", "sad", "bir", "foo", "party h")) for (w in search.suggest(q, false, 10)) assertTrue(w, search.find(w, 1).isNotEmpty())
    }
}
