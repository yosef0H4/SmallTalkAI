package dev.shebang.devboard.ime

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.SystemClock
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.Gravity
import android.widget.TextView
import dev.shebang.devboard.view.KeyboardTheme
import kotlin.math.abs
import dev.shebang.devboard.R

/**
 * What the clipboard chip offers: text copied in the last few minutes that has not been pasted from the chip
 * or swiped away. Typing a word sets it aside, but a bracket or quote pair put down offers it again ([offer]). Only the start of it is shown, and nothing of it when the copying app marked it sensitive
 * (a password manager's copy) or the field is a password field. Read only while the keyboard is up.
 */
class ClipboardChip(private val context: Context) {
    private val clipboard = context.getSystemService(ClipboardManager::class.java)
    /** The clip last pasted from the chip or swiped away, by its timestamp. */
    private var handled = Long.MIN_VALUE
    /** The clip whose chip typing a word put away, by its timestamp: offered again only inside a new pair. */
    private var setAside = Long.MIN_VALUE
    /** When this process saw the clipboard change, for clips whose own timestamp is not usable. */
    private var seenChangeAt = Long.MIN_VALUE
    private var seenStamp = Long.MIN_VALUE

    class Offer(val text: String, val preview: String, val stamp: Long)

    private var listener: ClipboardManager.OnPrimaryClipChangedListener? = null

    fun listen(onChange: () -> Unit) {
        val l = ClipboardManager.OnPrimaryClipChangedListener {
            seenChangeAt = SystemClock.elapsedRealtime()
            seenStamp = clipboard?.primaryClipDescription?.timestamp ?: Long.MIN_VALUE
            onChange()
        }
        listener = l
        clipboard?.addPrimaryClipChangedListener(l)
    }

    /** No more copies are followed: the keyboard is stopping, and the system keeps listeners it is not told to drop. */
    fun stop() {
        listener?.let { clipboard?.removePrimaryClipChangedListener(it) }
        listener = null
    }

    /**
     * Whether the copying app marked the clip sensitive (a password manager's copy). Apps set the flag on every
     * release, not only on Android 13, where it got its constant, and a clip's extras exist since Android 7: it
     * is read on all of them (B42).
     */
    private fun isSensitive(desc: ClipDescription): Boolean = desc.extras?.getBoolean(EXTRA_IS_SENSITIVE) == true

    /** The text on the clipboard now, for the history; null when it is not text or the copying app marked it sensitive. */
    fun textToKeep(): String? {
        val cm = clipboard ?: return null
        val desc = cm.primaryClipDescription ?: return null
        if (!desc.hasMimeType("text/*")) return null
        if (isSensitive(desc)) return null
        return cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()?.takeIf { it.isNotBlank() }
    }

    /** A picture on the clipboard now, for the history: its content address and type; null when there is none or it is sensitive. */
    fun imageToKeep(): Pair<android.net.Uri, String>? {
        val cm = clipboard ?: return null
        val desc = cm.primaryClipDescription ?: return null
        if (isSensitive(desc)) return null
        val mime = (0 until desc.mimeTypeCount).map { desc.getMimeType(it) }.firstOrNull { it.startsWith("image/") }
        val uri = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.uri ?: return null
        // Only an app's content address: the keyboard opens it as itself, and a file:// address could name one of
        // the keyboard's own files, which a paste would then hand to another app (B61).
        if (uri.scheme != android.content.ContentResolver.SCHEME_CONTENT) return null
        // The item's own type when the description only says image/*.
        val type = context.contentResolver.getType(uri)?.takeIf { it.startsWith("image/") } ?: mime ?: return null
        return uri to type
    }

    /**
     * The clip to offer now, or null. [masked] hides its text (password fields). [inPair]: a bracket or quote
     * pair was just put down, where a paste is likely, so a clip that typing set aside is offered again.
     */
    fun offer(masked: Boolean, inPair: Boolean = false): Offer? {
        val cm = clipboard ?: return null
        val desc = cm.primaryClipDescription ?: return null
        if (!desc.hasMimeType("text/*")) return null
        val stamp = desc.timestamp
        if (stamp == handled || (stamp == setAside && !inPair) || !isFresh(stamp)) return null
        val text = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()
        if (text.isNullOrBlank()) return null
        val sensitive = isSensitive(desc)
        // Only the start is shown: a long copy is not rewritten whole for it (R45).
        // From the first character that shows: a code block's leading blank lines and indentation are not all of it.
        val start = text.indexOfFirst { !it.isWhitespace() }
        val end = minOf(text.length, start + PREVIEW_CHARS * 4)
        val oneLine = text.substring(start, end).replace(Regex("\\s+"), " ").trim()
        val preview = when {
            sensitive || masked -> "•".repeat(6)
            oneLine.length > PREVIEW_CHARS || text.indexOfLast { !it.isWhitespace() } >= end -> oneLine.take(PREVIEW_CHARS - 1) + "…"
            else -> oneLine
        }
        return Offer(text, preview, stamp)
    }

    /** Copied within [FRESH_MS]: by when this process saw the change, else by the clip's own timestamp. */
    private fun isFresh(stamp: Long): Boolean {
        if (stamp == seenStamp && seenChangeAt != Long.MIN_VALUE) return SystemClock.elapsedRealtime() - seenChangeAt <= FRESH_MS
        // The timestamp's clock differs between releases: accept it on either.
        return abs(SystemClock.elapsedRealtime() - stamp) <= FRESH_MS || abs(System.currentTimeMillis() - stamp) <= FRESH_MS
    }

    /** The chip was used or swiped away: this clip is not offered again. */
    fun markHandled(stamp: Long) {
        handled = stamp
    }

    /** A word was typed or glided while the chip was up: it goes, coming back only inside a new pair. */
    fun setAside(stamp: Long) {
        setAside = stamp
    }

    /** The chip: "Paste" and the start of the clip, styled like the bar's chips. */
    fun chipView(offer: Offer, theme: KeyboardTheme, height: Int, onPaste: () -> Unit): TextView {
        val density = context.resources.displayMetrics.density
        return TextView(context).apply {
            val label = SpannableStringBuilder(context.getString(R.string.clipboard_paste_short))
            label.setSpan(ForegroundColorSpan(theme.keyTextSecondary), 0, label.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            label.append("  ")
            label.append(offer.preview)
            text = label
            setTextColor(theme.stripText)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            gravity = Gravity.CENTER
            maxLines = 1
            val pad = (12 * density).toInt()
            setPadding(pad, 0, pad, 0)
            minHeight = height
            layoutParams = android.view.ViewGroup.LayoutParams(android.view.ViewGroup.LayoutParams.WRAP_CONTENT, height)
            background = theme.button()
            contentDescription = context.getString(R.string.clipboard_paste)
            setOnClickListener { onPaste() }
        }
    }

    companion object {
        /** ClipDescription.EXTRA_IS_SENSITIVE's value, which apps set before Android 13 gave it a name. */
        private const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"
        /** How long after a copy the chip offers it. */
        const val FRESH_MS = 3 * 60_000L
        const val PREVIEW_CHARS = 28
    }
}
