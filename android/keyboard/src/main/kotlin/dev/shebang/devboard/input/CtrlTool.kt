package dev.shebang.devboard.input

import androidx.annotation.StringRes
import dev.shebang.devboard.R
import dev.shebang.devboard.layout.BarItem
import dev.shebang.devboard.view.KeyIcon

/**
 * The letters whose meaning with Ctrl everyone knows, in both alphabets by their place. The keyboard does these the
 * way the tools do, as apps differ in the keys they take, and marks their keys.
 */
enum class CtrlTool(val action: String, val icon: KeyIcon, @param:StringRes val label: Int, private val letters: String) {
    ALL(BarItem.ACTION_SELECT_ALL, KeyIcon.SELECT, R.string.bar_action_select_all, "aش"),
    UNDO(BarItem.ACTION_UNDO, KeyIcon.UNDO, R.string.bar_action_undo, "zذ"),
    CUT(BarItem.ACTION_CUT, KeyIcon.CUT, R.string.bar_action_cut, "xء"),
    COPY(BarItem.ACTION_COPY, KeyIcon.COPY, R.string.bar_action_copy, "cؤ"),
    PASTE(BarItem.ACTION_PASTE, KeyIcon.PASTE, R.string.bar_action_paste, "vر"),
    REDO(BarItem.ACTION_REDO, KeyIcon.REDO, R.string.bar_action_redo, "yغ");

    companion object {
        fun of(text: String?): CtrlTool? {
            val c = text?.singleOrNull()?.lowercaseChar() ?: return null
            return entries.firstOrNull { c in it.letters }
        }
    }
}
