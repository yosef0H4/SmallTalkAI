package ai.smalltalk.android

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import org.json.JSONObject
import java.io.BufferedOutputStream
import java.io.File
import java.io.OutputStream
import java.nio.ByteOrder
import java.util.concurrent.Executors
import java.util.concurrent.SynchronousQueue
import kotlin.math.sqrt

/** Turns a picked or shared file into text: text as it is, pictures and audio with the local models or servers. */
class Opener(private val context: Context, private val prefs: Prefs, private val strings: Strings) {
    class Opened(val name: String, val text: String, val extracted: String?)

    private val resolver = context.contentResolver

    /** Blocking; call it from [background]. */
    fun open(files: List<Uri>): Opened {
        val parts = files.map(::text)
        val extracted = files.map(::kind).let { kinds -> if ("image" in kinds) "image" else kinds.firstOrNull { it != null } }
        return Opened(name(files.first()).substringBeforeLast('.'), parts.filter { it.isNotBlank() }.joinToString("\n\n"), extracted)
    }

    fun name(file: Uri): String = runCatching {
        resolver.query(file, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull() ?: file.lastPathSegment?.substringAfterLast('/') ?: "SmallTalkAI"

    private fun kind(file: Uri): String? {
        val type = resolver.getType(file).orEmpty()
        val ending = name(file).substringAfterLast('.', "").lowercase()
        return when {
            type.startsWith("image/") || ending in PICTURES -> "image"
            type.startsWith("audio/") || type.startsWith("video/") || type == "application/ogg" || ending in SOUNDS -> "audio"
            else -> null
        }
    }

    private fun text(file: Uri) = when (kind(file)) {
        "image" -> recognize(file)
        "audio" -> transcribe(file)
        else -> plain(file)
    }

    private fun plain(file: Uri): String {
        val bytes = resolver.openInputStream(file)?.use { input ->
            val all = input.readNBytes(TEXT_LIMIT + 1)
            check(all.size <= TEXT_LIMIT) { strings.t("android.reader.textTooLarge") }
            all
        } ?: error(strings.t("android.reader.cannotOpen"))
        val charset = when {
            bytes.size > 1 && bytes[0] == 0xFF.toByte() && bytes[1] == 0xFE.toByte() -> Charsets.UTF_16LE
            bytes.size > 1 && bytes[0] == 0xFE.toByte() && bytes[1] == 0xFF.toByte() -> Charsets.UTF_16BE
            else -> Charsets.UTF_8
        }
        val text = bytes.toString(charset).removePrefix("﻿")
        check('\u0000' !in text) { strings.t("android.reader.unknownFile") }
        return text
    }

    // ---- Pictures ----

    fun recognize(file: Uri): String {
        val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(resolver, file)) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val pixels = info.size.width.toLong() * info.size.height
            if (pixels > PICTURE_LIMIT) sqrt(PICTURE_LIMIT.toDouble() / pixels).let {
                decoder.setTargetSize((info.size.width * it).toInt().coerceAtLeast(1), (info.size.height * it).toInt().coerceAtLeast(1))
            }
        }
        return recognize(context, prefs, picture)
    }

    // ---- Audio ----

    private fun transcribe(file: Uri): String {
        val sound = File.createTempFile("audio-", ".pcm", context.cacheDir)
        try {
            val samples = BufferedOutputStream(sound.outputStream(), 1 shl 16).use { decode(file, it) }
            check(samples > Recorder.RATE / 3) { strings.t("notice.recordingShort") }
            val answer = SynchronousQueue<Pair<String?, String>>()
            lateinit var client: InferClient
            main.post {
                client = InferClient(context, prefs, object : InferClient.Listener {
                    private fun failed(error: String) = offer(null, strings.dictationError(error))
                    private fun offer(text: String?, error: String) {
                        background.execute { answer.put(text to error) }
                    }
                    override fun onModelLoading() {}
                    override fun onModelReady(loadMs: Long) {}
                    override fun onModelUnloaded() {}
                    override fun onModelFailed(error: String) = failed(error)
                    override fun onTranscript(session: Int, text: String) = offer(text, "")
                    override fun onTranscriptFailed(session: Int, error: String) = failed(error)
                    override fun onCountdown(phase: Int, secondsLeft: Int?) {}
                    override fun onStuck(phase: Int, seconds: Int) = offer(null, strings.t(
                        if (phase == 0) "notice.modelStuckStopped" else "notice.workerStuckStopped", "seconds" to seconds))
                }, TestInferService::class.java)
                client.transcribeFile(1, sound, samples, prefs.language)
            }
            val (text, error) = answer.take()
            main.post { client.unload() }
            return text ?: error(error)
        } finally {
            sound.delete()
        }
    }

    /** Decodes any audio or video Android can play to 16 kHz mono, without holding it in memory. */
    private fun decode(file: Uri, output: OutputStream): Long {
        val source = MediaExtractor()
        source.setDataSource(context, file, null)
        val index = (0 until source.trackCount).firstOrNull {
            source.getTrackFormat(it).getString(MediaFormat.KEY_MIME).orEmpty().startsWith("audio/")
        } ?: error(strings.t("android.reader.noAudio"))
        source.selectTrack(index)
        val input = source.getTrackFormat(index)
        val codec = MediaCodec.createDecoderByType(input.getString(MediaFormat.KEY_MIME)!!)
        try {
            codec.configure(input, null, null, 0)
            codec.start()
            var resampler: Resampler? = null
            val info = MediaCodec.BufferInfo()
            var fed = false
            while (true) {
                if (!fed) codec.dequeueInputBuffer(10_000).takeIf { it >= 0 }?.let { slot ->
                    val size = source.readSampleData(codec.getInputBuffer(slot)!!, 0)
                    fed = size < 0
                    codec.queueInputBuffer(slot, 0, maxOf(size, 0), maxOf(source.sampleTime, 0), if (fed) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0)
                    if (!fed) source.advance()
                }
                val slot = codec.dequeueOutputBuffer(info, 10_000)
                if (slot < 0) continue
                if (info.size > 0) {
                    val format = codec.getOutputFormat(slot)
                    val float = format.getInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT) == AudioFormat.ENCODING_PCM_FLOAT
                    val buffer = codec.getOutputBuffer(slot)!!.order(ByteOrder.nativeOrder())
                    buffer.position(info.offset).limit(info.offset + info.size)
                    val active = resampler ?: Resampler(format.getInteger(MediaFormat.KEY_SAMPLE_RATE),
                        format.getInteger(MediaFormat.KEY_CHANNEL_COUNT), output).also { resampler = it }
                    if (float) buffer.asFloatBuffer().let { while (it.hasRemaining()) active.add(it.get()) }
                    else buffer.asShortBuffer().let { while (it.hasRemaining()) active.add(it.get() / 32768f) }
                }
                codec.releaseOutputBuffer(slot, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
            }
            return resampler?.written ?: 0
        } finally {
            runCatching { codec.stop() }
            codec.release()
            source.release()
        }
    }

    /** Averages the samples each output sample covers, which also filters what 16 kHz cannot hold. */
    private class Resampler(private val rate: Int, private val channels: Int, private val output: OutputStream) {
        var written = 0L
            private set
        private var channel = 0
        private var mixed = 0f
        private var previous = 0f
        private var position = 0L
        private var sum = 0f
        private var count = 0

        fun add(sample: Float) {
            mixed += sample
            if (++channel < channels) return
            val value = mixed / channels
            channel = 0
            mixed = 0f
            if (rate > Recorder.RATE) {
                sum += value
                count++
                if (++position * Recorder.RATE >= (written + 1) * rate) {
                    write(sum / count)
                    sum = 0f
                    count = 0
                }
            } else {
                while (written * rate <= position * Recorder.RATE) {
                    val part = 1f - (position * Recorder.RATE - written * rate).toFloat() / Recorder.RATE
                    write(if (position == 0L) value else previous + (value - previous) * part.coerceIn(0f, 1f))
                }
                position++
            }
            previous = value
        }

        private fun write(value: Float) {
            written++
            val sample = (value.coerceIn(-1f, 1f) * 32767).toInt()
            output.write(sample)
            output.write(sample shr 8)
        }
    }

    companion object {
        private const val TEXT_LIMIT = 4 * 1024 * 1024
        private const val PICTURE_LIMIT = 12_000_000L
        private val PICTURES = setOf("png", "jpg", "jpeg", "webp", "heic", "heif", "avif", "bmp", "gif")
        private val SOUNDS = setOf("wav", "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "amr", "3gp", "mp4", "webm", "mkv")
        private val main = Handler(Looper.getMainLooper())
        val background = Executors.newCachedThreadPool()!!

        private var reader: ReaderWorker? = null
        private val idle = IdleTimer(::unload)

        /** The text in a picture, which is used up. Blocking. */
        fun recognize(context: Context, prefs: Prefs, picture: Bitmap): String {
            // Screenshots stay exact. Camera photos would make needlessly large PNGs.
            val exact = picture.width.toLong() * picture.height <= 4_000_000
            val copy = File.createTempFile("picture-", if (exact) ".png" else ".jpg", ReaderWorker.scratch(context))
            try {
                copy.outputStream().use {
                    picture.compress(if (exact) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 95, it)
                }
                picture.recycle()
                return ocr(context, prefs, copy)
            } finally {
                copy.delete()
            }
        }

        /** Loads the model while the user still chooses what to recognize. */
        fun warm(context: Context, prefs: Prefs) {
            if (!prefs.canRecognize) return
            background.execute {
                synchronized(Opener) {
                    if (reader?.alive == true) return@synchronized
                    idle.cancel()
                    var seconds = 0
                    // The recognition itself reports what is wrong.
                    runCatching {
                        val plan = ReaderWorker.plan(context, prefs.reader, null)
                        seconds = plan.getInt("keep_warm_seconds")
                        ReaderWorker.start(context, prefs, "smalltalkai-ocr", plan.getJSONArray("routes").getJSONObject(0), reader) { reader = it }.prepare()
                    }.onFailure {
                        Log.add(context, "Preparing text recognition failed: ${it.message}")
                        closeReader()
                    }
                    idle.start(seconds)
                }
            }
        }

        private fun ocr(context: Context, prefs: Prefs, picture: File): String = synchronized(Opener) {
            idle.cancel()
            val plan = ReaderWorker.plan(context, prefs.reader, null)
            try {
                return try {
                    recognize(context, prefs, plan, picture)
                } catch (failure: Exception) {
                    // A plain failure, such as a picture without text, leaves the worker running.
                    val worker = reader?.takeIf { it.gpu && !(it.alive && NO_TEXT in failure.message.orEmpty()) } ?: throw failure
                    worker.gpuFailed(context, failure.message ?: failure.javaClass.simpleName)
                    recognize(context, prefs, plan, picture)
                }
            } catch (failure: Exception) {
                closeReader()
                throw failure
            } finally {
                idle.start(plan.getInt("keep_warm_seconds"))
            }
        }

        private const val NO_TEXT = "no readable text"

        private fun recognize(context: Context, prefs: Prefs, plan: JSONObject, picture: File): String {
            val worker = ReaderWorker.start(context, prefs, "smalltalkai-ocr", plan.getJSONArray("routes").getJSONObject(0), reader) { reader = it }
            worker.send(JSONObject().put("type", "recognize").put("job_id", "android").put("generation", 1)
                .put("image_path", picture.path).put("language", "auto"))
            val text = worker.await("text").getString("text")
            worker.await("finished")
            worker.gpuWorked()
            return text
        }

        @Synchronized
        private fun closeReader() {
            reader?.close()
            reader = null
        }

        /** Ends an idle OCR worker now. */
        fun unload() {
            idle.cancel()
            background.execute(::closeReader)
        }
    }
}
