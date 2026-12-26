package dev.shebang.devboard.layout

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import dev.shebang.devboard.R

/** One item on the terminal bar. Flat shape so the editor and import/export stay simple. */
@Serializable
data class BarItem(
    /** "key", "modifier", "snippet", a panel ("emoji" or "clipboard"), or an "action". */
    val type: String,
    val label: String,
    /** key: keycode name from [KeyCodeNames]. */
    val code: String? = null,
    /** key: modifier names always applied ("ctrl" for ^C). */
    val mods: List<String> = emptyList(),
    /** modifier: which sticky modifier ("ctrl", "alt", "shift", "meta"). */
    val mod: String? = null,
    /** snippet: literal text to insert. */
    val text: String? = null,
    /** key: repeats while held (arrows, Del). */
    val repeat: Boolean = false,
    /** action: one of [ACTIONS] (undo, copy, settings...). */
    val action: String? = null,
) {
    /** The app's talk key. */
    val isTalk: Boolean get() = type == TYPE_TALK
    val isKey: Boolean get() = type == TYPE_KEY
    val isModifier: Boolean get() = type == TYPE_MODIFIER
    val isSnippet: Boolean get() = type == TYPE_SNIPPET
    /** Opens a panel in place of the keys (the emoji or the clipboard history). */
    val isPanel: Boolean get() = type == TYPE_EMOJI || type == TYPE_CLIPBOARD
    /** Something the keyboard does: an edit on the app's text (undo, cut, paste...), settings, one-handed mode. */
    val isAction: Boolean get() = type == TYPE_ACTION
    /** Drawn as an icon rather than its label. */
    val hasGlyph: Boolean get() = isPanel || (isAction && action != ACTION_LANGUAGE)

    fun validate() {
        when (type) {
            TYPE_KEY -> {
                requireNotNull(code) { "key '$label' needs a code" }
                requireNotNull(KeyCodeNames.lookup(code)) { "key '$label' has unknown code $code" }
            }
            TYPE_MODIFIER -> requireNotNull(mod) { "modifier '$label' needs a mod" }
            TYPE_SNIPPET -> requireNotNull(text) { "snippet '$label' needs text" }
            TYPE_EMOJI, TYPE_CLIPBOARD, TYPE_TALK -> Unit
            TYPE_ACTION -> require(action in ACTIONS) { "action '$label' has unknown action $action" }
            else -> throw IllegalArgumentException("unknown bar item type '$type'")
        }
        require(label.isNotBlank()) { "bar item has an empty label" }
    }

    companion object {
        const val TYPE_KEY = "key"
        const val TYPE_MODIFIER = "modifier"
        const val TYPE_SNIPPET = "snippet"
        const val TYPE_EMOJI = "emoji"
        const val TYPE_CLIPBOARD = "clipboard"
        const val TYPE_ACTION = "action"
        const val TYPE_TALK = "talk"

        const val ACTION_UNDO = "undo"
        const val ACTION_REDO = "redo"
        const val ACTION_SELECT_ALL = "select_all"
        const val ACTION_CUT = "cut"
        const val ACTION_COPY = "copy"
        const val ACTION_PASTE = "paste"
        const val ACTION_SETTINGS = "settings"
        /** The keys at one side for one hand, or over the whole width again. */
        const val ACTION_HAND_LEFT = "hand_left"
        const val ACTION_HAND_RIGHT = "hand_right"
        /** Types the last dictation again, and cancels the one that is going on. */
        const val ACTION_REPEAT = "repeat"
        /** Its label is the language that a press changes to. */
        const val ACTION_LANGUAGE = "language"

        /**
         * An action: its default [label] (the English one, for an item made without resources; the same text as
         * [labelRes], which a test checks) and the label as a string resource.
         */
        class Action(val label: String, @androidx.annotation.StringRes val labelRes: Int)

        /** Every action, in the editor's order. */
        val ACTIONS: Map<String, Action> = linkedMapOf(
            ACTION_UNDO to Action("Undo", R.string.bar_action_undo),
            ACTION_REDO to Action("Redo", R.string.bar_action_redo),
            ACTION_SELECT_ALL to Action("All", R.string.bar_action_select_all),
            ACTION_CUT to Action("Cut", R.string.bar_action_cut),
            ACTION_COPY to Action("Copy", R.string.bar_action_copy),
            ACTION_PASTE to Action("Paste", R.string.bar_action_paste),
            ACTION_SETTINGS to Action("Settings", R.string.bar_action_settings),
            ACTION_HAND_LEFT to Action("Move the keys to the left", R.string.one_handed_move_left),
            ACTION_HAND_RIGHT to Action("Move the keys to the right", R.string.one_handed_move_right),
            ACTION_REPEAT to Action("Repeat", R.string.bar_action_repeat),
            ACTION_LANGUAGE to Action("Language", R.string.bar_action_language),
        )

        /** Everything that can stand in the top row, by its name in the settings. */
        val BUTTONS: Map<String, BarItem> by lazy {
            fun arrow(label: String, code: String) = key(label, code, repeat = true)
            mapOf(
                "talk" to BarItem(TYPE_TALK, "Talk"),
                "repeat" to action(ACTION_REPEAT),
                "emoji" to emoji(),
                "clipboard" to clipboard(),
                "language" to action(ACTION_LANGUAGE),
                "hand_left" to action(ACTION_HAND_LEFT),
                "hand_right" to action(ACTION_HAND_RIGHT),
                "settings" to action(ACTION_SETTINGS),
                "undo" to action(ACTION_UNDO), "redo" to action(ACTION_REDO), "select_all" to action(ACTION_SELECT_ALL),
                "cut" to action(ACTION_CUT), "copy" to action(ACTION_COPY), "paste" to action(ACTION_PASTE),
                "escape" to key("Esc", "ESCAPE"), "tab" to key("Tab", "TAB"),
                "ctrl" to modifier("Ctrl", "ctrl"), "alt" to modifier("Alt", "alt"), "shift" to modifier("Shift", "shift"),
                "left" to arrow("←", "DPAD_LEFT"), "right" to arrow("→", "DPAD_RIGHT"), "up" to arrow("↑", "DPAD_UP"), "down" to arrow("↓", "DPAD_DOWN"),
                "home" to key("Home", "MOVE_HOME"), "end" to key("End", "MOVE_END"),
            )
        }

        fun key(label: String, code: String, vararg mods: String, repeat: Boolean = false) =
            BarItem(TYPE_KEY, label, code = code, mods = mods.toList(), repeat = repeat)

        fun modifier(label: String, mod: String) = BarItem(TYPE_MODIFIER, label, mod = mod)
        fun snippet(label: String, text: String) = BarItem(TYPE_SNIPPET, label, text = text)
        fun emoji(label: String = "😀") = BarItem(TYPE_EMOJI, label)
        fun clipboard(label: String = "📋") = BarItem(TYPE_CLIPBOARD, label)
        fun action(action: String, label: String = ACTIONS[action]?.label ?: action) = BarItem(TYPE_ACTION, label, action = action)
    }
}

@Serializable
data class BarConfig(val items: List<BarItem>) {
    fun validate() {
        require(items.isNotEmpty()) { "bar has no items" }
        items.forEach { it.validate() }
    }

    fun toJson(): String = json.encodeToString(serializer(), this)

    companion object {
        private val json = Json {
            ignoreUnknownKeys = true
            prettyPrint = true
            encodeDefaults = false
        }

        fun parse(text: String): BarConfig = json.decodeFromString(serializer(), text).also { it.validate() }
    }
}
