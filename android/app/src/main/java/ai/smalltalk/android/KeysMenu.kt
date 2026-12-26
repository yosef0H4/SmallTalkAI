package ai.smalltalk.android

import android.content.Context
import android.os.SystemClock
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.widget.CheckBox
import android.widget.LinearLayout
import android.widget.PopupWindow
import android.widget.TextView

/** What is shown above the letters, below Settings when that is held. A tick leaves it open for the next one. */
class KeysMenu(private val context: Context) {
    class Row(val label: String, val on: Boolean, val change: (Boolean) -> Unit)

    private var open: PopupWindow? = null
    private var closedAt = 0L

    fun close() { open?.dismiss() }

    fun toggle(anchor: View, palette: Palette, strings: Strings, rows: List<Row>) {
        // The press that closed the menu was on its own key.
        if (open != null || SystemClock.uptimeMillis() - closedAt < 300) return close()
        fun item(label: String, icon: android.graphics.drawable.Drawable) = TextView(context).apply {
            text = strings.t(label)
            setTextColor(palette.ink)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            gravity = Gravity.CENTER_VERTICAL
            minHeight = dp(48)
            compoundDrawablePadding = dp(10)
            setPaddingRelative(dp(12), 0, dp(16), 0)
            icon.setBounds(0, 0, icon.intrinsicWidth, icon.intrinsicHeight)
            setCompoundDrawablesRelative(icon, null, null, null)
        }
        val list = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutDirection = if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
            background = Bevel(context, palette)
            val edge = context.line * 2
            setPadding(edge, edge, edge, edge)
            for (row in rows) addView(item(row.label, Tick(context, palette, maxOf(1, context.dp(1.2f)))).apply {
                isSelected = row.on
                accessibilityDelegate = named(CheckBox::class.java)
                setOnClickListener {
                    isSelected = !isSelected
                    row.change(isSelected)
                }
            }, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        }
        list.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED)
        val menu = PopupWindow(list, list.measuredWidth, list.measuredHeight)
        // Not focusable: that would take the focus from the field and close the keyboard.
        menu.isOutsideTouchable = true
        fun place(): Pair<Int, Int> {
            val at = IntArray(2).also(anchor::getLocationInWindow)
            // Its key may stand near the right edge.
            return at[0].coerceAtMost(anchor.rootView.width - list.measuredWidth).coerceAtLeast(0) to at[1] + anchor.height
        }
        var at = place()
        // A row that comes or goes moves the keys in their window, and the menu stays with its key.
        val follow = ViewTreeObserver.OnGlobalLayoutListener {
            val now = place()
            if (now != at) {
                at = now
                menu.update(now.first, now.second, -1, -1)
            }
        }
        anchor.viewTreeObserver.addOnGlobalLayoutListener(follow)
        menu.setOnDismissListener {
            anchor.viewTreeObserver.removeOnGlobalLayoutListener(follow)
            open = null
            closedAt = SystemClock.uptimeMillis()
        }
        open = menu
        menu.showAtLocation(anchor, Gravity.TOP or Gravity.LEFT, at.first, at.second)
    }
}
