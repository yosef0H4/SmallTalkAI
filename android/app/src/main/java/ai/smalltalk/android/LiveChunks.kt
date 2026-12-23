package ai.smalltalk.android

/**
 * Turns a long dictation into text while the user is still talking, as the desktop does
 * (src/capture/recording_chunks.rs). Where to cut and how to join are the desktop's own
 * functions. Audio stays in the recorder until its text has arrived, so nothing is lost.
 */
class LiveChunks(private val recorder: Recorder, private val send: (id: Int, pcm: ShortArray, start: Long) -> Unit,
        private val show: (number: Int, text: String) -> Unit) {
    private var id = FIRST
    private var length = 0
    private var done = 0L
    private var count = 0
    private var text = ""
    private var retryAtStop = false
    private var rest: ((ShortArray, Long) -> Unit)? = null
    private var tail = ShortArray(0)

    val started get() = done > 0 || length > 0

    fun reset() {
        id--
        length = 0
        done = 0
        count = 0
        text = ""
        retryAtStop = false
        rest = null
        tail = ShortArray(0)
    }

    /** Cuts the next slice when there is enough speech. One slice is transcribed at a time. */
    fun poll() {
        if (length > 0 || retryAtStop) return
        val pcm = recorder.peek(ENOUGH) ?: return
        length = Native.nextChunk(pcm, done)
        if (length > 0) send(id, pcm.copyOf(length), done)
    }

    /** After the recording ended: hands over what still needs to become text, and where it starts. */
    fun finish(pcm: ShortArray, last: (ShortArray, Long) -> Unit) {
        if (length == 0) return last(pcm, done)
        tail = pcm
        rest = last
    }

    /** Puts the last part behind the finished slices. */
    fun complete(last: String) = if (count == 0) last else Native.joinChunks(text, last)

    /** Returns false for answers that belong to something else. A null [answer] is a failure. */
    fun accept(session: Int, answer: String?): Boolean {
        if (session > FIRST) return false
        if (session != id || length == 0) return true
        val size = length
        length = 0
        id--
        val waiting = rest
        rest = null
        if (answer == null) retryAtStop = true
        else {
            text = Native.joinChunks(text, answer)
            done += size
            count++
            if (waiting == null) {
                recorder.drop(size)
                show(count, Native.excerpt(answer))
            } else tail = tail.copyOfRange(size, tail.size)
        }
        waiting?.invoke(tail, done)
        return true
    }

    private companion object {
        /** Far from real sessions, and from -1, which marks a model that did not load. */
        const val FIRST = -1000
        /** The shared rules never cut anything shorter (MAX_CHUNK_SECONDS). */
        const val ENOUGH = Recorder.RATE * 35
    }
}
