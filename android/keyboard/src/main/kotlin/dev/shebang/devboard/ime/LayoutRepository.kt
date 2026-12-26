package dev.shebang.devboard.ime

import android.content.Context
import dev.shebang.devboard.layout.BarConfig
import dev.shebang.devboard.layout.BarItem
import dev.shebang.devboard.layout.KeyAction
import dev.shebang.devboard.layout.KeyDef
import dev.shebang.devboard.layout.LayoutDef
import dev.shebang.devboard.layout.LayoutParser
import dev.shebang.devboard.layout.RowDef

/** The bundled layouts and bars, each parsed once, with the keys this user has. */
class LayoutRepository(private val read: (String) -> String) {
    constructor(context: Context) : this({ path -> context.assets.open(path).bufferedReader().use { it.readText() } })

    /** There is a second alphabet, and so a key that changes to it. */
    var switches = false
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    /** The top row has the key for that already. */
    var switchAbove = false
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    /** ١٢٣ on the Arabic pages, with 123 one hold away. */
    var easternDigits = false
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    var emojiKey = true
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    /** A Ctrl key in the bottom row. */
    var ctrlKey = false
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    /** A row of arrow keys below the others. */
    var arrowKeys = false
        set(value) {
            if (field != value) made.clear()
            field = value
        }
    private val made = HashMap<String, LayoutDef>()

    fun text(lang: Lang) = get(lang.layout, lang)
    /** The pages of characters that are not letters. */
    enum class Page(val path: String) { SYMBOLS("layouts/code.json"), MORE("layouts/more.json"), PAD("layouts/pad.json") }

    fun symbols(lang: Lang, page: Page) = get(page.path, lang)
    /** Without letters, below the big talk key. */
    val voice: LayoutDef get() = get("layouts/voice.json", Lang.ENGLISH)
    val numeric: LayoutDef get() = get("layouts/numeric.json", Lang.ENGLISH)
    val tools: BarConfig by lazy { BarConfig.parse(read("bar/tools.json")) }
    /**
     * The top row, as [names] have it. A terminal has its keys in the row below, and only letters without capitals need a
     * Shift of its own. [language] is what its button says, or null without one.
     */
    fun buttons(names: List<String>, lang: Lang, terminal: Boolean, language: String? = if (switches) lang.other.short else null) = BarConfig(names.distinct().mapNotNull(BarItem.BUTTONS::get).mapNotNull {
        when {
            it.action == BarItem.ACTION_LANGUAGE -> language?.let { to -> it.copy(label = to) }
            terminal && (it.isKey || it.isModifier) -> null
            it.mod == "shift" && lang != Lang.ARABIC -> null
            else -> it
        }
    })
    private val terminalAsRead by lazy { BarConfig.parse(read("bar/terminal.json")) }
    private val terminalWithoutCtrl by lazy { BarConfig(terminalAsRead.items.filter { it.mod != "ctrl" }) }
    /** Ctrl is in it only when the keys have none. */
    val terminal: BarConfig get() = if (ctrlKey) terminalWithoutCtrl else terminalAsRead

    private fun get(path: String, lang: Lang): LayoutDef = made.getOrPut("$path ${lang.code}") {
        val def = LayoutParser.parse(read(path))
        val arabic = lang == Lang.ARABIC && def.mode == "code"
        val eastern = easternDigits && lang == Lang.ARABIC
        fun keys(all: List<KeyDef>) = all
            .filter { ((switches && !switchAbove) || it.keyAction != KeyAction.LANGUAGE) && (emojiKey || it.keyAction != KeyAction.EMOJI) && (ctrlKey || it.keyAction != KeyAction.CTRL) }
            .map { if (arabic) marks(it) else it }
            .map { if (eastern) eastern(it) else it }
        val letters = def.mode == "text"
        val more = letters || def.mode == "code"
        // The number pad has no room for Ctrl, and no wide Space.
        fun bottom(row: RowDef) = if (!more || !ctrlKey || row.keys.none { it.flex }) row else row.copy(keys = row.keys
            .flatMap { if (it.keyAction == KeyAction.MODE_CODE || it.keyAction == KeyAction.MODE_TEXT) listOf(it, CTRL) else listOf(it) })
        val rows = def.rows.map { it.copy(keys = keys(it.keys)) }
        def.copy(rows = rows.dropLast(1) + bottom(rows.last()) + if (arrowKeys && more) listOf(ARROWS) else emptyList(), numberRow = def.numberRow?.let { it.copy(keys = keys(it.keys)) })
    }

    private companion object {
        val CTRL = KeyDef(action = "ctrl", label = "Ctrl", width = 1.25f, functional = true)
        fun arrow(code: String, label: String, width: Float) = KeyDef(code = code, label = label, width = width, repeat = true, functional = true)
        val ARROWS = RowDef(listOf(
            arrow("MOVE_HOME", "Home", 1.5f), arrow("DPAD_LEFT", "←", 1.75f), arrow("DPAD_UP", "↑", 1.75f),
            arrow("DPAD_DOWN", "↓", 1.75f), arrow("DPAD_RIGHT", "→", 1.75f), arrow("MOVE_END", "End", 1.5f),
        ), height = 0.8f)
    }

    /** The Arabic comma, semicolon and question mark, with the others one hold away. */
    private fun marks(key: KeyDef): KeyDef {
        val mark = when (key.text) { "," -> "،"; ";" -> "؛"; "?" -> "؟"; else -> return key }
        return key.copy(text = mark, alternates = listOfNotNull(key.text) + key.alternates)
    }

    private fun eastern(key: KeyDef): KeyDef {
        fun digit(s: String) = if (s.length == 1 && s[0] in '0'..'9') ('٠' + (s[0] - '0')).toString() else s
        val text = key.text ?: return key
        val next = digit(text)
        return if (next != text) key.copy(text = next, alternates = listOf(text) + key.alternates) else key.copy(alternates = key.alternates.map(::digit))
    }
}
