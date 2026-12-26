package dev.shebang.devboard.ime

import dev.shebang.devboard.glide.GlideOutcomes
import dev.shebang.devboard.glide.GlideWord

/**
 * A glided word with what learning needs: the word before it, whether it began a sentence, where its stroke
 * passed each letter, and the stroke itself (for re-aligning after a correction).
 */
internal class GlidedWord(
    var text: String,
    var word: GlideWord,
    var previous: String?,
    var sentenceStart: Boolean,
    var observations: FloatArray?,
    val stroke: FloatArray?,
    /** How this word ends up if it is kept from now on: as glided, or fixed from the strip or by the next glide. */
    var fixedBy: Int = GlideOutcomes.KEPT,
    /** How long the stroke it came from took, touch-down to lift (shared by a phrase glide's words); -1 when not known. */
    val durationMs: Long = -1L,
) {
    /** The words the strip offered for it (itself first) when it was glided alone; empty otherwise. */
    var offered: List<String> = emptyList()
}

/**
 * When glided words are learned, and which never are. The last glide's words are pending (backspace can still
 * remove them, the strip can still swap its last word); then held for a few words, since a wrong glide is often
 * noticed a little later; then learned. A word changed, redone or deleted while open is dropped unlearned, so a
 * mistake does not teach its word, its pairs or its stroke. Also remembers the words glided lately, so a word
 * tapped later has its runners-up and stroke. A collaborator of [TextInputController] (R27); [field] is the
 * field now, whose rules decide what may be learned.
 */
internal class GlideLearning(
    private val learner: TextInputController.Learner,
    /** A word's dictionary index (any case), or -1: for where a replacement stood among a stroke's candidates. */
    private val wordIndex: (String) -> Int,
    private val field: () -> FieldInfo,
) {
    /** The last glide's words, not yet learned. */
    private val pending = ArrayList<GlidedWord>()

    /** Glided words that are final but not learned yet, newest last: the last [HELD_WORDS]. */
    private val held = ArrayDeque<GlidedWord>()

    /** Words glided in this field lately, newest last. */
    private val recent = ArrayDeque<GlidedWord>()

    val pendingCount: Int get() = pending.size

    /** The glided word just deleted on its own, until the next word written shows what replaced it. */
    private var deleted: GlidedWord? = null
    /** Deletions since the last word written: a glided word deleted on its own is the first and the last. */
    private var deletions = 0
    /**
     * Glided words deleted or with letters taken off since the last word written, each with how (an outcome) and
     * the deletion it went in (counted by [deletions]). Their outcome waits until then: one deletion's words were
     * misread, but a run of deletions through several glided words (holding backspace through a sentence) is a
     * rephrase, and counts as nothing.
     */
    private val takenOff = ArrayList<Triple<GlidedWord, Int, Int>>()

    /** The last glide's last word, while it is still open. */
    fun lastPending(): GlidedWord? = pending.lastOrNull()

    /** A new glide's words: open until the next thing happens, and remembered for redoing. */
    fun add(words: List<GlidedWord>) {
        for (w in words) {
            recent.addLast(w)
            if (recent.size > MAX_RECENT) recent.removeFirst()
        }
        pending.addAll(words)
    }

    /** The latest glided word written [text] (any case), for a tapped word. */
    fun findRecent(text: String): GlidedWord? = recent.lastOrNull { it.text.equals(text, ignoreCase = true) }

    /** [w] is no longer in the text as glided (it was replaced): not offered for redoing. */
    fun forgetRecent(w: GlidedWord) {
        recent.remove(w)
    }

    /** The last glide's words became something else (one joined name): none of them is learned. */
    fun dropPending() {
        pending.clear()
    }

    /** The last glide can no longer be undone or swapped: its words are held, then learned. */
    fun settle() {
        for (w in pending) {
            held.addLast(w)
            while (held.size > HELD_WORDS) retire(held.removeFirst())
        }
        pending.clear()
    }

    /** Everything open is final now (the field is left, or the language changed): learned. */
    fun finish() {
        deleted = null
        endDeleting()
        settle()
        while (held.isNotEmpty()) retire(held.removeFirst())
    }

    /** Nothing glided lately is offered for redoing any more (a new field, a new language's word indices). */
    fun forgetRecent() {
        recent.clear()
    }

    /** A glided word the user changed or replaced ([how]): never learned as it was glided. */
    fun abandon(w: GlidedWord, how: Int) {
        // Counted only while it was still open: a word redone after it was final has had its outcome.
        val open = pending.remove(w) or held.remove(w)
        recent.remove(w)
        if (!open) return
        if (how == GlideOutcomes.DELETED || how == GlideOutcomes.EDITED) takeOff(w, how) else outcome(w, how)
    }

    private fun takeOff(w: GlidedWord, how: Int) {
        takenOff += Triple(w, how, deletions)
    }

    /** A word is written or the field left: the words taken off since get their outcome, unless several deletions took them. */
    private fun endDeleting() {
        if (takenOff.map { it.third }.distinct().size == 1) for ((w, how) in takenOff) outcome(w, how)
        takenOff.clear()
        deletions = 0
    }

    /** Up to [n] of the last glide's words, newest first, were deleted: unlearned. Returns how many. */
    fun deletePending(n: Int): Int {
        val count = minOf(n, pending.size)
        repeat(count) {
            val w = pending.removeAt(pending.size - 1)
            recent.remove(w)
            takeOff(w, GlideOutcomes.DELETED)
            deleted = if (n == 1 && deletions == 0) w else null
        }
        return count
    }

    /**
     * Words were deleted ([words], newest first): the held glided words among them, the newest held first, are
     * unlearned. A word that is not the newest held one is a typed word and is passed over: deleting "big" typed
     * after a glided "hello" took "hello" out as deleted and logged the next word as its replacement (B46).
     */
    fun deleteHeld(words: List<String>) {
        for (text in words) {
            val w = held.lastOrNull() ?: return
            if (w.text != text) continue
            abandon(w, GlideOutcomes.DELETED)
            deleted = if (words.size == 1 && deletions == 0) w else null
        }
    }

    /**
     * Text was deleted, after any glided words in it were let go: a glided word deleted and then more after it
     * (backing up further, or holding backspace through a sentence) was not replaced on its own.
     */
    fun textDeleted() {
        if (++deletions > 1) deleted = null
    }

    /**
     * The next word written after a glided word was deleted on its own: the same word again (deleted to
     * rephrase, or the glide was right), one the strip offered for it, or another word. Counts only, for the
     * diagnostics: whether a wrong short word's fix was a tap away (R23).
     */
    fun replacedBy(text: String) = replaced(text, picked = false)

    /** The glided word just deleted on its own was replaced by [text], picked from the readings the strip offered after it. */
    fun pickedAfterDelete(text: String) = replaced(text, picked = true)

    private fun replaced(text: String, picked: Boolean) {
        endDeleting()
        val d = deleted ?: return
        deleted = null
        if (text.isEmpty() || d.offered.isEmpty() || field().noPersonalizedLearning) return
        val how = when {
            picked -> GlideOutcomes.REPLACED_PICKED_AFTER_DELETE
            text.equals(d.text, ignoreCase = true) -> GlideOutcomes.REPLACED_SAME
            d.offered.any { it.equals(text, ignoreCase = true) } -> GlideOutcomes.REPLACED_OFFERED
            else -> GlideOutcomes.REPLACED_OTHER
        }
        learner.glideReplaced(how, d.text.length, if (how == GlideOutcomes.REPLACED_SAME) GlideOutcomes.RANK_UNKNOWN else shapeRank(d.word, text))
    }

    /**
     * Where [text] stood among [w]'s stroke's candidates by shape alone (the decoder's gesture cost, before
     * the language model): among the best three, fourth to tenth, lower, not a candidate at all, or not a
     * dictionary word. Only the band is kept, never the word.
     */
    private fun shapeRank(w: GlideWord, text: String): Int {
        if (w.locked) return GlideOutcomes.RANK_UNKNOWN
        val idx = wordIndex(text)
        if (idx < 0) return GlideOutcomes.RANK_NOT_A_WORD
        val at = w.candidates.indexOf(idx)
        if (at < 0) return GlideOutcomes.RANK_NOT_A_CANDIDATE
        val better = w.acoustic.count { it < w.acoustic[at] }
        return when {
            better < 3 -> GlideOutcomes.RANK_TOP_3
            better < 10 -> GlideOutcomes.RANK_4_TO_10
            else -> GlideOutcomes.RANK_LOWER
        }
    }

    /** A glided word's outcome, for the diagnostics (not where the app asks keyboards not to learn). */
    private fun outcome(w: GlidedWord, how: Int) {
        if (!field().noPersonalizedLearning) learner.glideOutcome(how, w.text.length, GlideOutcomes.reach(w.stroke), w.durationMs)
    }

    /** A glided word is final: learn it, and where its stroke passed its letters. */
    private fun retire(w: GlidedWord) {
        outcome(w, w.fixedBy)
        if (!field().allowsLearning) return
        learner.learnWord(w.text, w.previous, w.sentenceStart)
        w.observations?.let { learner.learnGlide(it) }
    }

    private companion object {
        /** Glided words remembered for redoing. */
        const val MAX_RECENT = 32
        /** Glided words held back from learning, in case one turns out wrong a few words on. */
        const val HELD_WORDS = 8
    }
}
