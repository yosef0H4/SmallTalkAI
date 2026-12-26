package dev.shebang.devboard.layout

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File

class LayoutParserTest {
    private fun asset(path: String) = File("src/main/assets/$path").readText()

    @Test
    fun bundledLayoutsParseAndValidate() {
        for (name in listOf("text_qwerty", "text_arabic", "code", "more", "pad", "numeric", "voice")) {
            val def = LayoutParser.parse(asset("layouts/$name.json"))
            assertEquals(name, def.name)
            assertTrue(def.rows.isNotEmpty())
        }
    }

    @Test
    fun theSymbolsHaveEveryDigitAndAsciiCharacterWithoutShift() {
        val keys = listOf("code", "more").flatMap { LayoutParser.parse(asset("layouts/$it.json")).rows }.flatMap { it.keys }
        val expected = (('!'..'/') + ('0'..'9') + (':'..'@') + ('['..'`') + ('{'..'~')).map { it.toString() }.toSet()
        assertEquals(emptySet<String>(), expected - keys.mapNotNull { it.text }.toSet())
        // Those of code are on the first page, or one hold away.
        val first = LayoutParser.parse(asset("layouts/code.json")).rows.flatMap { it.keys }.flatMap { listOfNotNull(it.text) + it.alternates }
        assertEquals(emptySet<String>(), expected - first.toSet())
    }

    @Test
    fun theSymbolsKeepTheFamiliarPlaces() {
        val def = LayoutParser.parse(asset("layouts/code.json"))
        assertEquals("1234567890".map { it.toString() }, def.rows[0].keys.map { it.text })
        assertEquals("@#\$_%&-+()".map { it.toString() }, def.rows[2].keys.map { it.text })
        assertEquals("backspace", def.rows[3].keys.last().action)
        val bottom = def.rows.last().keys
        assertEquals("mode_text", bottom.first().action)
        assertEquals("enter", bottom.last().action)
        assertEquals(listOf(",", "/", "."), bottom.mapNotNull { it.text })
    }

    @Test
    fun thePagesOfSymbolsLeadToEachOtherAndBack() {
        fun actions(name: String) = LayoutParser.parse(asset("layouts/$name.json")).rows.flatMap { it.keys }.mapNotNull { it.action }
        assertTrue(actions("code").containsAll(listOf("mode_more", "mode_pad", "mode_text")))
        assertTrue(actions("more").containsAll(listOf("mode_code", "mode_pad", "mode_text")))
        assertTrue("mode_text" in actions("pad"))
        // Moving the cursor is what Space and the row of arrows are for.
        for (name in listOf("code", "more", "pad")) assertTrue(LayoutParser.parse(asset("layouts/$name.json")).rows.flatMap { it.keys }.all { it.code == null })
    }

    @Test
    fun aShiftedSharpSIsOneCapitalLetter() {
        // B53: String.uppercase() makes ß "SS", so a shifted long-press on s offered two letters as one.
        val def = LayoutParser.parse(asset("layouts/text_qwerty.json"))
        val s = def.rows.flatMap { it.keys }.first { it.text == "s" }
        val key = Key(s, 1, 0f, 0f, 10f, 10f)
        assertTrue(key.shiftedAlternates.toString(), "ẞ" in key.shiftedAlternates)
        assertTrue(key.shiftedAlternates.toString(), "SS" !in key.shiftedAlternates)
        assertEquals("S", key.shiftedLabel)
    }

    @Test
    fun textLayoutTopRowGivesDigitsOnLongPress() {
        val def = LayoutParser.parse(asset("layouts/text_qwerty.json"))
        val top = def.rows[0].keys
        assertEquals("qwertyuiop".map { it.toString() }, top.map { it.text })
        assertEquals("1234567890".map { it.toString() }, top.map { it.alternates.first() })
        assertTrue(def.composing)
        assertNotNull(def.numberRow)
    }

    @Test
    fun textBottomRowSwapsTheCommaInEmailAndWebAddressFields() {
        val def = LayoutParser.parse(asset("layouts/text_qwerty.json"))
        val bottom = def.rows.last().keys
        fun row(v: FieldVariant) = bottom.filter { it.visibleFor(v) }.map { it.text ?: it.action }
        assertEquals(listOf("mode_code", "emoji", "language", ",", "space", ".", "enter"), row(FieldVariant.PLAIN))
        // An email field has @ where the comma was; a web address also gets /.
        assertEquals(listOf("mode_code", "language", "@", "space", ".", "enter"), row(FieldVariant.EMAIL))
        assertEquals(listOf("mode_code", "language", "/", "@", "space", ".", "enter"), row(FieldVariant.URL))
    }

    @Test
    fun rejectsUnknownAction() {
        try {
            LayoutParser.parse("""{"name":"x","mode":"text","rows":[{"keys":[{"action":"explode"}]}]}""")
            fail("expected failure")
        } catch (e: IllegalArgumentException) {
            assertTrue(e.message!!.contains("explode"))
        }
    }

    @Test
    fun rejectsRowWiderThanLayout() {
        try {
            LayoutParser.parse("""{"name":"x","mode":"text","widthUnits":2,"rows":[{"keys":[{"text":"a"},{"text":"b"},{"text":"c"}]}]}""")
            fail("expected failure")
        } catch (e: IllegalArgumentException) {
            assertTrue(e.message!!.contains("wider"))
        }
    }

    @Test
    fun rejectsUnknownKeycode() {
        try {
            LayoutParser.parse("""{"name":"x","mode":"code","rows":[{"keys":[{"code":"NOPE","label":"?"}]}]}""")
            fail("expected failure")
        } catch (e: IllegalArgumentException) {
            assertTrue(e.message!!.contains("NOPE"))
        }
    }

    @Test
    fun keyCodeNamesResolve() {
        assertEquals(android.view.KeyEvent.KEYCODE_ESCAPE, KeyCodeNames.lookup("ESCAPE"))
        assertEquals(android.view.KeyEvent.KEYCODE_F12, KeyCodeNames.lookup("f12"))
        assertEquals(android.view.KeyEvent.KEYCODE_C, KeyCodeNames.lookup("C"))
        assertNull(KeyCodeNames.lookup("BOGUS"))
    }
}
