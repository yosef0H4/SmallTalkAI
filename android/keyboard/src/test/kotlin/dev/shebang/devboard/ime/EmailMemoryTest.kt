package dev.shebang.devboard.ime

import android.os.Handler
import android.os.Looper
import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files
import java.util.concurrent.Executor

/** Email addresses remembered from email fields and offered there again. */
class EmailMemoryTest {
    private var clock = 1000L
    private val memory = EmailMemory(null) { clock++ }

    @Test
    fun onlyAddressesAreRecorded() {
        memory.record("sue@example.com, not an address; ana@mail.example.org bob@nodot")
        assertEquals(listOf("ana@mail.example.org", "sue@example.com"), memory.list().map { it.address }.sorted())
        assertTrue(EmailMemory.isAddress("first.last+tag@sub.example.co"))
        assertFalse(EmailMemory.isAddress("bob@example"))
        assertFalse(EmailMemory.isAddress("@example.com"))
    }

    @Test
    fun matchesBeginWithWhatIsTypedMostUsedFirst() {
        memory.record("sam@example.com")
        memory.record("sue@example.com")
        memory.record("Sue@Example.com")
        assertEquals(listOf("Sue@Example.com", "sam@example.com"), memory.matching("s"))
        assertEquals(listOf("Sue@Example.com"), memory.matching("SU"))
        // Typed in full, it is not offered again.
        assertEquals(emptyList<String>(), memory.matching("sue@example.com"))
        assertEquals(listOf("Sue@Example.com", "sam@example.com"), memory.matching(""))
    }

    @Test
    fun theSameNameAtTwoProvidersShowsBothUntilTheProviderIsTyped() {
        memory.record("sue@example.com")
        memory.record("sue@work.example.com")
        assertEquals(setOf("sue@example.com", "sue@work.example.com"), memory.matching("sue").toSet())
        assertEquals(setOf("sue@example.com", "sue@work.example.com"), memory.matching("sue@").toSet())
        assertEquals(listOf("sue@work.example.com"), memory.matching("sue@w"))
    }

    @Test
    fun theLeastUsedGoWhenFull() {
        memory.record("keep@example.com")
        memory.record("keep@example.com")
        for (i in 0 until EmailMemory.MAX_ADDRESSES) memory.record("a$i@example.com")
        assertEquals(EmailMemory.MAX_ADDRESSES, memory.list().size)
        assertEquals("keep@example.com", memory.list().first().address)
    }

    @Test
    fun keptAcrossInstances() {
        val dir = Files.createTempDirectory("emails").toFile()
        EmailMemory(java.io.File(dir, EmailMemory.FILE)).record("sue@example.com")
        assertEquals(listOf("sue@example.com"), EmailMemory(java.io.File(dir, EmailMemory.FILE)).matching("su"))
        dir.deleteRecursively()
    }

    private val ic = FakeInputConnection()
    private var shown: List<String> = emptyList()
    /** The address cards on the strip now. */
    private var cards: List<String> = emptyList()

    private fun controller(inputType: Int) = TextInputController(
        { ic },
        object : TextInputController.Ui {
            override fun showCandidates(words: List<String>) {
                shown = words
            }
            override fun setComposing(composing: Boolean) = Unit
            override fun showEmails(addresses: List<String>) {
                cards = addresses
            }
        },
        Executor { it.run() },
        Handler(Looper.getMainLooper()),
        object : TextInputController.Learner {
            override fun learnWord(word: String, previous: String?, sentenceStart: Boolean) = Unit
            override fun learnGlide(observations: FloatArray) = Unit
            override fun correction(stroke: FloatArray?, word: Int, dictionary: dev.shebang.devboard.dict.Dictionary) = Unit
        },
        postToMain = { it.run() },
    ).also {
        it.startInput(FieldInfo.from(inputType, 0))
        it.emails = memory
    }

    private val emailField = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS

    private fun type(c: TextInputController, s: String) {
        for (ch in s) {
            c.typeText(ch.toString())
            c.refreshEmails()
        }
    }

    @Test
    fun anEmailFieldOffersTheAddressBeingTypedAsACard() {
        memory.record("sue@example.com")
        val c = controller(emailField)
        // Nothing offered when the field opens: its row is the password manager's.
        c.refreshEmails(edited = false)
        assertEquals(emptyList<String>(), cards)
        type(c, "su")
        assertEquals(listOf("sue@example.com"), cards)
        // Cards, not words on the strip.
        assertFalse("sue@example.com" in shown)
        c.pickEmail("sue@example.com")
        assertEquals("sue@example.com", ic.toString())
        assertEquals(emptyList<String>(), cards)
    }

    @Test
    fun everyAddressThatBeginsTheSameIsOffered() {
        memory.record("first.last@example.com")
        memory.record("first.last@work.example.com")
        memory.record("someone@else.org")
        val c = controller(emailField)
        type(c, "first.l")
        assertEquals(setOf("first.last@example.com", "first.last@work.example.com"), cards.toSet())
        type(c, "ast@w")
        assertEquals(listOf("first.last@work.example.com"), cards)
    }

    @Test
    fun noCardsWhileWhatIsTypedCouldStillBeAWord() {
        memory.record("first.last@example.com")
        val c = controller(emailField)
        c.predictionModel = dev.shebang.devboard.dict.NgramModelTest.dictionary to dev.shebang.devboard.dict.NgramModelTest.lm
        type(c, "fir")
        assertEquals(emptyList<String>(), cards)
        type(c, "st.")
        assertEquals(listOf("first.last@example.com"), cards)
    }

    @Test
    fun swipedAwayCardsStayAwayUntilTheNextAddress() {
        memory.record("first.last@example.com")
        memory.record("ana@example.org")
        val c = controller(emailField)
        type(c, "first.")
        assertEquals(listOf("first.last@example.com"), cards)
        c.dismissEmails()
        type(c, "l")
        assertEquals(emptyList<String>(), cards)
        // The next address in the field gets its cards.
        type(c, " an")
        assertEquals(listOf("ana@example.org"), cards)
    }

    @Test
    fun anAddressEnteredIsRememberedWhenTheFieldIsLeft() {
        val c = controller(emailField)
        for (ch in "ana@example.org") c.typeText(ch.toString())
        c.refreshEmails()
        // Left for a field of another kind, as an app may do before the keyboard hears the field is left.
        c.startInput(FieldInfo.from(InputType.TYPE_NULL, 0))
        assertEquals(listOf("ana@example.org"), memory.matching("an"))
    }

    @Test
    fun aPlainFieldOffersAnAddressOnceWhatIsTypedIsShapedLikeOne() {
        // The owner's report (22 Nov): typing their address into a plain field (one that starts with a capital)
        // offered nothing. Past a full stop or an @ inside what is typed, it is an address, and the cards come.
        memory.record("first.last@example.com")
        memory.record("ana@example.org")
        val c = controller(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES)
        type(c, "First")
        assertEquals(emptyList<String>(), cards)
        // A full stop alone may end a sentence ("I came first."): nothing yet.
        type(c, ".")
        assertEquals(emptyList<String>(), cards)
        type(c, "l")
        assertEquals(listOf("first.last@example.com"), cards)
        c.pickEmail("first.last@example.com")
        assertEquals("first.last@example.com", ic.toString())
        // An @ says so too.
        type(c, " ana@")
        assertEquals(listOf("ana@example.org"), cards)
        // Not remembered from a plain field.
        c.rememberEmails()
        assertEquals(listOf("ana@example.org", "first.last@example.com"), memory.list().map { it.address }.sorted())
    }

    @Test
    fun aWebTerminalIsOfferedNoAddress() {
        // A page that asked for no autocorrect mirrors every edit (B17): filling an address in would garble it.
        memory.record("first.last@example.com")
        val c = controller(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT)
        type(c, "ssh first.l")
        assertEquals(emptyList<String>(), cards)
    }

    @Test
    fun otherFieldsNeitherOfferNorRemember() {
        memory.record("sue@example.com")
        val c = controller(InputType.TYPE_CLASS_TEXT)
        type(c, "su")
        assertEquals(emptyList<String>(), cards)
        for (ch in "ana@example.org") c.typeText(ch.toString())
        c.refreshEmails()
        c.rememberEmails()
        assertEquals(emptyList<String>(), memory.matching("an"))
        // Nor a field that asks for no suggestions, even for email.
        ic.finishComposingText()
        ic.text.setLength(0)
        ic.cursor = 0
        val quiet = controller(emailField or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
        type(quiet, "su")
        assertEquals(emptyList<String>(), cards)
    }
}
