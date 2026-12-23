package ai.smalltalk.android

/** Rust bridge (android/rust). Text and watchdog logic are the desktop sources. */
object Native {
    init {
        System.loadLibrary("smalltalkai")
    }

    external fun transform(text: String, removePunctuation: Boolean, lowercase: Boolean, capitalizeI: Boolean): String
    /** The prompt to send with a remote transcription, or null for none. */
    external fun transcriptionPrompt(model: String, prompt: String): String?
    external fun waveform(level: Float, bars: Int): String
    /** Meter height for one 20 ms frame, given the previous height. */
    external fun meterLevel(rms: Float, previous: Float): Float

    /** phase 0 = loading, 1 = transcribing; hardware 0 = GPU, 1 = CPU. */
    external fun deadlineMs(phase: Int, hardware: Int, audioMs: Long, modelMb: Long, observedSpeed: Double, patience: Int): Long

    /** Returns null on success, otherwise the error. Only called in the :infer process. */
    external fun load(libraryDir: String, model: String, language: String, useGpu: Boolean, parakeet: Boolean): String?

    /** Transcribes a file of 16 kHz mono samples. Returns the transcript, or "\u0001" followed by an error. */
    external fun transcribe(pcm: String, language: String, oneShot: Boolean, start: Long): String

    /** Samples in the next slice of a running recording, or 0. [start] is what earlier slices took. */
    external fun nextChunk(pcm: ShortArray, start: Long): Int
    external fun speechHasEnded(pcm: ShortArray): Boolean
    external fun joinChunks(transcript: String, text: String): String
    external fun excerpt(text: String): String

    /** Appends everything the native engine prints to [path], including its last words before a crash. */
    external fun logTo(path: String)

    /** Prepares the loaded model for its first dictation. Returns whether the next [round] helps too. */
    external fun warmUp(round: Int): Boolean

    external fun unload()

    /** Unpacks the [required] entries, one a line, of a .tar.bz2 voice. Returns null or the error. */
    external fun unpack(archive: String, directory: String, required: String): String?
}
