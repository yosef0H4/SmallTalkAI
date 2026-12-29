package ai.smalltalk.android

import java.io.Closeable

/** Changes how many samples a second a sound has, with the same code as the computers (resample.rs). */
class Resampler(from: Int, to: Int) : Closeable {
    private var handle = Native.resampler(from, to)

    /** What is finished so far. A moment waits for what comes next. */
    fun add(sound: FloatArray): ShortArray = Native.resample(handle, sound, false)

    /** The rest. */
    fun finish(): ShortArray = Native.resample(handle, FloatArray(0), true)

    override fun close() {
        Native.freeResampler(handle)
        handle = 0
    }
}
