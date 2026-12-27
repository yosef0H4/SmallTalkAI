package ai.smalltalk.android

import android.annotation.SuppressLint
import android.text.InputFilter
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView

/**
 * What can be done with a quick sentence that was held. Some hands press slowly without wanting this, so Speak comes
 * first, nothing is deleted without another press, and that can be undone. Nothing here goes away by itself.
 */
@SuppressLint("ViewConstructor")
class SentenceMenu(
    private val ui: Ui,
    private val say: (String) -> Unit,
    private val change: (old: String, new: String, at: Int?) -> Int?,
    private val covers: (Boolean) -> Unit,
) : ScrollView(ui.context) {
    private val body = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }

    init {
        visibility = GONE
        isFillViewport = true
        setBackgroundColor(ui.palette.face)
        // A press beside the buttons must not reach the window below.
        isClickable = true
        body.gravity = Gravity.CENTER_VERTICAL
        addView(body, LayoutParams(-1, -2))
    }

    fun offer(sentence: String) = show(sentence, listOf(
        ui.button(ui.t("say.speak"), R.drawable.key_say, main = true) { close(); say(sentence) },
        ui.button(ui.t("win.sentence_change")) { edit(sentence) },
        ui.button(ui.t("win.remove"), R.drawable.key_delete) { remove(sentence) },
        ui.button(ui.t("android.key.cancel")) { close() }))

    fun close() {
        if (visibility == GONE) return
        visibility = GONE
        covers(false)
    }

    private fun remove(sentence: String) {
        val place = change(sentence, "", null) ?: return close()
        show(ui.t("android.talk.deleted") + ": " + sentence, listOf(
            ui.button(ui.t("android.talk.undo"), R.drawable.key_undo) { change("", sentence, place); close() },
            ui.button(ui.t("android.setup.close"), main = true) { close() }))
    }

    private fun edit(sentence: String) {
        val field = EditText(context).apply {
            background = Bevel(context, ui.palette, ui.palette.field, Bevel.Look.SUNKEN)
            setTextColor(ui.palette.ink)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            minimumHeight = context.dp(TOUCH + 4)
            setPadding(context.dp(12), context.dp(8), context.dp(12), context.dp(8))
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
            imeOptions = EditorInfo.IME_ACTION_DONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            setHorizontallyScrolling(false)
            maxLines = 6
            filters = arrayOf(InputFilter.LengthFilter(LONGEST))
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            textAlignment = View.TEXT_ALIGNMENT_VIEW_START
            contentDescription = ui.t("win.sentence_change")
            append(sentence)
        }
        fun save() {
            val new = field.text.toString().trim()
            if (new.isEmpty()) return
            if (new != sentence) change(sentence, new, null)
            close()
        }
        field.setOnEditorActionListener { _, _, _ -> save(); true }
        show(null, listOf(field,
            ui.button(ui.t("android.talk.save"), R.drawable.key_done, main = true) { save() },
            ui.button(ui.t("android.key.cancel")) { close() }))
        field.requestFocus()
        field.post { context.getSystemService(InputMethodManager::class.java).showSoftInput(field, 0) }
    }

    private fun show(title: String?, rows: List<View>) {
        body.removeAllViews()
        if (title != null) body.addView(ui.text(title, 22f, bold = true).apply {
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = context.dp(12) })
        for (row in rows) body.addView(row, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = context.dp(10) })
        if (visibility == VISIBLE) return
        visibility = VISIBLE
        covers(true)
    }

    private companion object {
        /** As `SaySettings::PHRASE_LENGTH`. */
        const val LONGEST = 300
    }
}
