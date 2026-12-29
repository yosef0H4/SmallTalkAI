package ai.smalltalk.android

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.Closeable
import java.io.File
import java.nio.ByteOrder

/**
 * Writes speech as a small .m4a with the phone's own AAC encoder. Any app can play or share it.
 * The file has the rate of the first voice, or [least] when that is higher.
 */
class AudioFile(target: File, private val least: Int = 0) : Closeable {
    private val muxer = MediaMuxer(target.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
    private val info = MediaCodec.BufferInfo()
    private var codec: MediaCodec? = null
    private var rate = 0
    private var track = -1
    private var samples = 0L
    /** Only needed when a text switches between voices with different sample rates. */
    private var resampler: Resampler? = null
    private var resampled = 0

    fun write(from: Int, pcm: ShortArray) {
        val encoder = codec ?: open(maxOf(from, least))
        if (from != resampled) endOfRate(encoder)
        if (from == rate) return put(encoder, pcm)
        val active = resampler ?: Resampler(from, rate).also { resampler = it; resampled = from }
        put(encoder, active.add(FloatArray(pcm.size) { pcm[it] / 32768f }))
    }

    private fun endOfRate(encoder: MediaCodec) {
        val ended = resampler ?: return
        resampler = null
        resampled = 0
        ended.use { put(encoder, it.finish()) }
    }

    private fun put(encoder: MediaCodec, sound: ShortArray) {
        var at = 0
        while (at < sound.size) {
            drain(encoder, false)
            val slot = encoder.dequeueInputBuffer(WAIT)
            if (slot < 0) continue
            val buffer = encoder.getInputBuffer(slot)!!.order(ByteOrder.nativeOrder()).asShortBuffer()
            val count = minOf(buffer.remaining(), sound.size - at)
            buffer.put(sound, at, count)
            encoder.queueInputBuffer(slot, 0, count * 2, time(), 0)
            at += count
            samples += count
        }
    }

    fun finish() {
        val encoder = checkNotNull(codec) { "no speech was made" }
        endOfRate(encoder)
        while (true) {
            val slot = encoder.dequeueInputBuffer(WAIT)
            if (slot >= 0) {
                encoder.queueInputBuffer(slot, 0, 0, time(), MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                break
            }
            drain(encoder, false)
        }
        drain(encoder, true)
        muxer.stop()
    }

    private fun time() = samples * 1_000_000L / rate

    private fun open(rate: Int): MediaCodec {
        this.rate = rate
        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, 1).apply {
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
            // The default holds one 23 ms frame, which spends most of the time on handing buffers over.
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 64 * 1024)
            setInteger(MediaFormat.KEY_BIT_RATE, if (rate > 32_000) 160_000 else 96_000)
        }
        return MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC).also {
            codec = it
            it.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            it.start()
        }
    }

    private fun drain(encoder: MediaCodec, toEnd: Boolean) {
        while (true) {
            val slot = encoder.dequeueOutputBuffer(info, if (toEnd) WAIT else 0)
            if (slot == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                track = muxer.addTrack(encoder.outputFormat)
                muxer.start()
            } else if (slot >= 0) {
                if (info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0)
                    muxer.writeSampleData(track, encoder.getOutputBuffer(slot)!!, info)
                encoder.releaseOutputBuffer(slot, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
            } else if (!toEnd) return
        }
    }

    override fun close() {
        resampler?.close()
        codec?.let { runCatching { it.stop() }; it.release() }
        runCatching { muxer.release() }
    }

    private companion object {
        const val WAIT = 10_000L
    }
}
