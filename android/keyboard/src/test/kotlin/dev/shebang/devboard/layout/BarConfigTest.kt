package dev.shebang.devboard.layout

import dev.shebang.devboard.ime.Lang
import dev.shebang.devboard.ime.LayoutRepository
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File

class BarConfigTest {
    @Test
    fun theToolsAreTheUsualOnesAndAllHaveIcons() {
        val bar = BarConfig.parse(File("src/main/assets/bar/tools.json").readText())
        assertEquals(
            listOf("undo", "redo", "paste", "copy", "cut", "select_all"),
            bar.items.filter { it.isAction }.map { it.action },
        )
        assertEquals(1, bar.items.count { it.type == BarItem.TYPE_CLIPBOARD })
        assertTrue(bar.items.all { it.hasGlyph })
    }

    @Test
    fun aTerminalGetsItsKeys() {
        val bar = BarConfig.parse(File("src/main/assets/bar/terminal.json").readText())
        val ctrlC = bar.items.first { it.label == "^C" }
        assertEquals("C", ctrlC.code)
        assertEquals(listOf("ctrl"), ctrlC.mods)
        assertTrue(listOf("Esc", "Tab", "Ctrl", "Alt").all { l -> bar.items.any { it.label == l } })
        assertTrue(bar.items.first { it.label == "→" }.repeat)
    }

    @Test
    fun theTopRowIsWhatTheUserChose() {
        val layouts = LayoutRepository { File("src/main/assets/$it").readText() }
        val names = listOf("hand_left", "emoji", "language", "talk", "escape", "talk", "gone", "shift")
        fun shown(lang: Lang, terminal: Boolean) = layouts.buttons(names, lang, terminal).items.map { if (it.hasGlyph) it.action ?: it.type else it.label }
        // Each once, nothing unknown, no language without a second one, and Shift only where the letters have none.
        assertEquals(listOf("hand_left", "emoji", "Talk", "Esc"), shown(Lang.ENGLISH, false))
        layouts.switches = true
        assertEquals(listOf("hand_left", "emoji", "ع", "Talk", "Esc"), shown(Lang.ENGLISH, false))
        assertEquals(listOf("hand_left", "emoji", "EN", "Talk", "Esc", "Shift"), shown(Lang.ARABIC, false))
        assertEquals(listOf("hand_left", "emoji", "ع", "Talk"), shown(Lang.ENGLISH, true))
        assertTrue(layouts.buttons(emptyList(), Lang.ENGLISH, false).items.isEmpty())
        // The bottom row has the language only when the top one does not.
        fun below() = Lang.entries.map { l -> layouts.text(l).rows.last().keys.count { it.keyAction == KeyAction.LANGUAGE } }
        assertEquals(listOf(1, 1), below())
        layouts.switchAbove = true
        assertEquals(listOf(0, 0), below())
        BarItem.BUTTONS.values.forEach { it.validate() }
    }

    @Test
    fun roundTripsThroughJson() {
        val bar = BarConfig(
            listOf(
                BarItem.key("Esc", "ESCAPE"), BarItem.modifier("Ctrl", "ctrl"), BarItem.snippet("sudo", "sudo "),
                BarItem.action(BarItem.ACTION_PASTE), BarItem.action(BarItem.ACTION_HAND_LEFT),
            ),
        )
        assertEquals(bar, BarConfig.parse(bar.toJson()))
    }

    @Test
    fun actionsDefaultLabelsAreTheirEnglishText() {
        for ((key, action) in BarItem.ACTIONS) {
            assertEquals(key, dev.shebang.devboard.EnglishStrings.of(action.labelRes), action.label)
        }
    }

    @Test
    fun rejectsBadItems() {
        for (json in listOf(
            """{"items":[{"type":"key","label":"x"}]}""",
            """{"items":[{"type":"key","label":"x","code":"NOPE"}]}""",
            """{"items":[{"type":"snippet","label":"x"}]}""",
            """{"items":[{"type":"laser","label":"x"}]}""",
            """{"items":[{"type":"action","label":"x"}]}""",
            """{"items":[{"type":"action","label":"x","action":"teleport"}]}""",
            """{"items":[]}""",
        )) {
            try {
                BarConfig.parse(json)
                fail("expected $json to fail")
            } catch (e: IllegalArgumentException) {
                // expected
            }
        }
    }

    @Test
    fun withoutLettersTheKeysAreThoseThatEditAndTheLanguageIsTheSpokenOne() {
        val layouts = LayoutRepository { File("src/main/assets/$it").readText() }
        fun actions() = layouts.voice.rows.flatMap { it.keys }.map { it.action }
        layouts.ctrlKey = true
        assertEquals(listOf("previous", "ctrl", "shift", "space", "backspace", "enter"), actions())
        layouts.ctrlKey = false
        assertFalse("ctrl" in actions())
        // One alphabet, but more languages to talk in.
        assertEquals(listOf("DE"), layouts.buttons(listOf("language"), Lang.ENGLISH, false, "DE").items.map { it.label })
        assertTrue(layouts.buttons(listOf("language"), Lang.ENGLISH, false, null).items.isEmpty())
    }
}
