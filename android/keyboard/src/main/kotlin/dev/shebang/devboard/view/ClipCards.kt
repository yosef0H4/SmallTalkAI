package dev.shebang.devboard.view

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import dev.shebang.devboard.R
import dev.shebang.devboard.ime.ClipboardHistory
import java.io.File

/**
 * What was copied, as cards in columns: each as tall as its text, the next one always in the shorter column. The cards are
 * made when they are first measured, so a history that nobody looks at costs nothing.
 */
@SuppressLint("ViewConstructor")
class ClipCards(context: Context, private val listener: () -> ClipboardPanelView.Listener?) : ScrollView(context) {
    /** Where a picture is kept. */
    var imageFile: (ClipboardHistory.Item) -> File? = { null }
    /** Said when there are none. */
    var none = R.string.clipboard_empty
    /** The last thing in the list: forgets all that is not pinned. */
    var clears = false
    private val density = resources.displayMetrics.density
    private fun dp(v: Int) = (v * density).toInt()
    private var theme = KeyboardTheme.current
    private var items: List<ClipboardHistory.Item> = emptyList()
    private val content = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
    /** The width that the cards were made for, or -1 when there is something new to show. */
    private var madeFor = -1

    init {
        isVerticalScrollBarEnabled = false
        overScrollMode = OVER_SCROLL_NEVER
        addView(content, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
    }

    fun setTheme(t: KeyboardTheme) {
        theme = t
        renew()
    }

    fun show(next: List<ClipboardHistory.Item>) {
        if (next == items) return
        items = next
        renew()
    }

    private fun renew() {
        madeFor = -1
        requestLayout()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec) - paddingLeft - paddingRight
        if (width > 0 && width != madeFor) {
            madeFor = width
            fill(width)
        }
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    private fun fill(width: Int) {
        content.removeAllViews()
        if (items.isEmpty()) {
            content.addView(TextView(context).apply {
                text = context.getString(none)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                setTextColor(theme.keyTextSecondary)
                gravity = Gravity.CENTER
                setPadding(dp(24), dp(24), dp(24), 0)
            })
            return
        }
        val row = LinearLayout(context)
        val columns = List((width / dp(COLUMN_DP)).coerceIn(1, 4)) { LinearLayout(context).apply { orientation = LinearLayout.VERTICAL } }
        for (column in columns) row.addView(column, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        content.addView(row)
        val gap = dp(2)
        val wide = MeasureSpec.makeMeasureSpec(width / columns.size - 2 * gap, MeasureSpec.EXACTLY)
        val any = MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED)
        val tall = IntArray(columns.size)
        for (item in items) {
            val card = card(item)
            card.measure(wide, any)
            val at = tall.indices.minBy { tall[it] }
            tall[at] += card.measuredHeight + 2 * gap
            columns[at].addView(card, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { setMargins(gap, gap, gap, gap) })
        }
        if (clears && items.any { !it.pinned }) content.addView(TextView(context).apply {
            text = context.getString(R.string.clipboard_clear_short)
            contentDescription = context.getString(R.string.clipboard_clear)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(theme.danger)
            gravity = Gravity.CENTER
            setOnClickListener { listener()?.onClipClear() }
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48)))
    }

    private fun card(item: ClipboardHistory.Item) = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = theme.button(theme.key)
        contentDescription = if (item.isImage) context.getString(R.string.clipboard_insert_picture) else context.getString(R.string.clipboard_paste_item, item.text.take(60))
        setOnClickListener { listener()?.onClipPaste(item) }
        val top = LinearLayout(context)
        top.addView(mark(KeyIcon.PIN, if (item.pinned) theme.hint else theme.keyTextSecondary, if (item.pinned) R.string.clipboard_unpin else R.string.clipboard_pin) {
            listener()?.onClipPinned(item.key, !item.pinned)
        })
        top.addView(View(context), LinearLayout.LayoutParams(0, 1, 1f))
        top.addView(mark(KeyIcon.CLOSE, theme.keyTextSecondary, R.string.clipboard_remove) { listener()?.onClipRemove(item.key) })
        addView(top)
        val picture = if (item.isImage) imageFile(item)?.let(::thumbnail) else null
        if (picture != null) addView(ImageView(context).apply {
            setImageBitmap(picture)
            scaleType = ImageView.ScaleType.CENTER_CROP
            setPadding(dp(10), 0, dp(10), dp(10))
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(PICTURE_DP)))
        else addView(TextView(context).apply {
            // Laying out a whole document for the few lines of it that show takes long.
            text = if (item.isImage) context.getString(R.string.clipboard_picture) else item.text.trim().take(400).replace(SPACES, " ")
            maxLines = 4
            ellipsize = TextUtils.TruncateAt.END
            textDirection = View.TEXT_DIRECTION_FIRST_STRONG
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setTextColor(theme.keyText)
            setPadding(dp(12), 0, dp(12), dp(11))
        }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
    }

    /** An icon without a key around it: a card is one key already. */
    private fun mark(icon: KeyIcon, color: Int, name: Int, onClick: () -> Unit) = View(context).apply {
        background = IconDrawable(icon, color, 17 * density)
        contentDescription = context.getString(name)
        setOnClickListener { onClick() }
        layoutParams = LinearLayout.LayoutParams(dp(42), dp(36))
    }

    /** A copy of a picture that is not much bigger than it is shown. */
    private fun thumbnail(file: File): Bitmap? = runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, bounds)
        var sample = 1
        while (minOf(bounds.outHeight, bounds.outWidth) / (sample * 2) >= dp(PICTURE_DP)) sample *= 2
        BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })
    }.getOrNull()

    private companion object {
        const val COLUMN_DP = 150
        const val PICTURE_DP = 96
        val SPACES = Regex("\\s+")
    }
}
