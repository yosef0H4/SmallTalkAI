package ai.smalltalk.android

import org.json.JSONObject

/** The Rust half of the app (android/rust): the engines, the settings and the Settings window, shared with the computers. */
object Native {
    init {
        System.loadLibrary("smalltalkai_android")
    }

    /** Once, before anything else. [host] answers what only Android can do. */
    external fun attach(home: String, native: String, log: String, host: SettingsHost)
    private external fun ask(operation: String, body: String): String
    /** Hands the Settings window something: "show", "opening", "text", "problem" or "changed". */
    external fun bring(what: String, name: String, text: String, aloud: Int)

    /** Asks the shared code (src/phone.rs). Its answer is under "ok". */
    fun ask(operation: String, body: JSONObject = JSONObject()): JSONObject =
        JSONObject(ask(operation, body.toString())).also { if (it.has("error")) error(it.getString("error")) }

    external fun transform(text: String, removePunctuation: Boolean, lowercase: Boolean, capitalizeI: Boolean): String
    external fun waveform(level: Float, bars: Int): String
    /** Meter height for one 20 ms frame, given the previous height. */
    external fun meterLevel(rms: Float, previous: Float): Float

    /** phase 0 = loading, 1 = transcribing; hardware 0 = GPU, 1 = CPU. */
    external fun deadlineMs(phase: Int, hardware: Int, audioMs: Long, modelMb: Long, observedSpeed: Double, patience: Int): Long

    /** Returns null on success, otherwise the error. Only called in a speech process. [threads] 0 lets the engine choose. */
    external fun load(libraryDir: String, model: String, language: String, useGpu: Boolean, parakeet: Boolean, threads: Int): String?

    /** Transcribes a file of 16 kHz mono samples. Returns the text, or with [timed] JSON with the time of every word, or "\u0001" followed by an error. */
    external fun transcribe(pcm: String, language: String, oneShot: Boolean, start: Long, timed: Boolean): String

    /** How much of a file [transcribe] has done with [timed], in percent. */
    external fun done(): Int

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

    /** Only for [Resampler], which gives it back with [freeResampler]. */
    external fun resampler(from: Int, to: Int): Long
    external fun resample(resampler: Long, sound: FloatArray, last: Boolean): ShortArray
    external fun freeResampler(resampler: Long)

    /** Gives the subtitles [count] samples. Returns whether anybody talks. Only called in the :subtitles process. */
    external fun subtitlesHear(pcm: ShortArray, count: Int): Boolean
    /** New text as settled words, "\u0001" and words that may still change; "\u0002" and an error; or null. */
    external fun subtitlesText(): String?
    external fun subtitlesBehind(): Boolean
    /** Measures a text for [subtitlesLines]. */
    fun interface Letters { fun wide(text: String): Int }
    /** The words in lines: by how many the text goes up, the settled words and the others, with "\u0001" between them. */
    external fun subtitlesLines(settled: String, unsure: String, room: Int, most: Int, letters: Letters): String
}

/** The text at [key], or nothing when it is missing or null. */
fun JSONObject.text(key: String): String = if (isNull(key)) "" else optString(key)
