package dev.shebang.devboard.ime

import android.os.Bundle
import android.view.KeyEvent
import android.view.inputmethod.CompletionInfo
import android.view.inputmethod.CorrectionInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputContentInfo

/**
 * The field's text as read during one event (a tap, the field's report of an edit), so the same question is
 * not asked twice. Each read waits on the app's main thread: a busy app (one filtering a list at every letter)
 * takes 10-30 ms to answer, and one tap asks around ten times, so fast typing fell behind (B29). A read again
 * before anything is written is answered from here; any write, [forget] and the end of the event forget it,
 * so nothing read is ever older than the event reading it.
 */
class ReadCache(
    /** Runs [Runnable] right after the event in hand (ahead of any queued after it). */
    private val afterThisEvent: (Runnable) -> Unit,
) {
    private var target: InputConnection? = null
    private var wrapped: Cached? = null

    /** [ic] answering repeated reads from the cache (the same wrapper while [ic] is the same connection). */
    fun wrap(ic: InputConnection?): InputConnection? {
        if (ic == null) return null
        if (ic !== target) {
            target = ic
            wrapped = Cached(ic)
        }
        return wrapped
    }

    /** Forgets what was read: the field changed. */
    fun forget() {
        wrapped?.forget()
    }

    private inner class Cached(private val ic: InputConnection) : InputConnection by ic {
        /** Text before the cursor, as read with [beforeAsked] chars asked for; null until read. */
        private var before: CharSequence? = null
        private var beforeAsked = 0
        private var after: CharSequence? = null
        private var afterAsked = 0
        private var selectionRead = false
        private var selection: CharSequence? = null
        private var forgetPosted = false
        private val forgetNow = Runnable {
            forgetPosted = false
            forget()
        }

        fun forget() {
            before = null
            after = null
            selectionRead = false
            selection = null
        }

        private fun read() {
            if (forgetPosted) return
            forgetPosted = true
            afterThisEvent(forgetNow)
        }

        override fun getTextBeforeCursor(n: Int, flags: Int): CharSequence? {
            if (flags != 0 || n < 0) return ic.getTextBeforeCursor(n, flags)
            val known = before
            // Enough was read, or all there is: fewer chars came back than were asked for.
            if (known != null && (n <= beforeAsked || known.length < beforeAsked)) return known.subSequence(maxOf(0, known.length - n), known.length)
            val text = ic.getTextBeforeCursor(n, flags) ?: return null
            before = text
            beforeAsked = n
            read()
            return text
        }

        override fun getTextAfterCursor(n: Int, flags: Int): CharSequence? {
            if (flags != 0 || n < 0) return ic.getTextAfterCursor(n, flags)
            val known = after
            if (known != null && (n <= afterAsked || known.length < afterAsked)) return known.subSequence(0, minOf(n, known.length))
            val text = ic.getTextAfterCursor(n, flags) ?: return null
            after = text
            afterAsked = n
            read()
            return text
        }

        override fun getSelectedText(flags: Int): CharSequence? {
            if (flags != 0) return ic.getSelectedText(flags)
            if (selectionRead) return selection
            selection = ic.getSelectedText(flags)
            selectionRead = true
            read()
            return selection
        }

        // Every write forgets what was read: the text is no longer what it was.

        override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean = forget().let { ic.commitText(text, newCursorPosition) }
        override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean = forget().let { ic.setComposingText(text, newCursorPosition) }
        override fun setComposingRegion(start: Int, end: Int): Boolean = forget().let { ic.setComposingRegion(start, end) }
        override fun finishComposingText(): Boolean = forget().let { ic.finishComposingText() }
        override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean = forget().let { ic.deleteSurroundingText(beforeLength, afterLength) }
        override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int): Boolean =
            forget().let { ic.deleteSurroundingTextInCodePoints(beforeLength, afterLength) }
        override fun commitCompletion(text: CompletionInfo?): Boolean = forget().let { ic.commitCompletion(text) }
        override fun commitCorrection(correctionInfo: CorrectionInfo?): Boolean = forget().let { ic.commitCorrection(correctionInfo) }
        override fun commitContent(inputContentInfo: InputContentInfo, flags: Int, opts: Bundle?): Boolean = forget().let { ic.commitContent(inputContentInfo, flags, opts) }
        override fun setSelection(start: Int, end: Int): Boolean = forget().let { ic.setSelection(start, end) }
        override fun performEditorAction(editorAction: Int): Boolean = forget().let { ic.performEditorAction(editorAction) }
        override fun performContextMenuAction(id: Int): Boolean = forget().let { ic.performContextMenuAction(id) }
        override fun performPrivateCommand(action: String?, data: Bundle?): Boolean = forget().let { ic.performPrivateCommand(action, data) }
        override fun sendKeyEvent(event: KeyEvent?): Boolean = forget().let { ic.sendKeyEvent(event) }
        override fun clearMetaKeyStates(states: Int): Boolean = forget().let { ic.clearMetaKeyStates(states) }
        override fun beginBatchEdit(): Boolean = forget().let { ic.beginBatchEdit() }
        override fun endBatchEdit(): Boolean = forget().let { ic.endBatchEdit() }
    }
}
