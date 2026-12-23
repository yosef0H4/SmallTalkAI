package ai.smalltalk.android

import android.content.Context
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * One desktop speech or OCR worker process. The app installs the same programs as the
 * desktop and speaks their framed protocol (reader-core/src/wire.rs) over pipes, so a
 * model's memory returns to Android the moment its process ends.
 */
class ReaderWorker private constructor(private val process: Process, val route: String, private val prefs: Prefs, private val gpuJob: String?) {
    class Event(val control: JSONObject?, val header: JSONObject?, val pcm: ShortArray)

    private val input = DataInputStream(BufferedInputStream(process.inputStream, 64 * 1024))
    private val output = BufferedOutputStream(process.outputStream)
    val alive get() = process.isAlive
    /** Runs on the graphics processor. */
    val gpu get() = gpuJob != null

    /** Remembers that the graphics processor failed, so [start] uses the processor from now on. */
    fun gpuFailed(context: Context, reason: String) {
        Log.add(context, "GPU failed for $gpuJob: $reason")
        failed += gpuJob!!
        prefs.gpuFailed(gpuJob, reason)
        close()
    }

    fun gpuWorked() {
        gpuJob?.let(prefs::gpuWorked)
    }

    fun send(message: JSONObject) {
        val body = message.toString().toByteArray()
        synchronized(output) {
            output.write(little(body.size + 1))
            output.write(0)
            output.write(body)
            output.flush()
        }
    }

    /** A graphics driver can hang without an error. Ending the process turns that into one. */
    fun read(): Event {
        if (!gpu) return receive()
        val limit = watch.schedule({ process.destroyForcibly() }, GPU_SECONDS, TimeUnit.SECONDS)
        try {
            return receive()
        } finally {
            limit.cancel(false)
        }
    }

    private fun receive(): Event {
        val size = Integer.reverseBytes(input.readInt())
        check(size in 2..FRAME_LIMIT) { "invalid worker frame" }
        val frame = ByteArray(size).also(input::readFully)
        if (frame[0].toInt() == 0) return Event(JSONObject(String(frame, 1, size - 1)), null, NO_AUDIO)
        val buffer = ByteBuffer.wrap(frame).order(ByteOrder.LITTLE_ENDIAN)
        val header = buffer.getInt(1)
        check(header in 1..size - 5) { "invalid worker audio" }
        buffer.position(5 + header)
        return Event(null, JSONObject(String(frame, 5, header)), ShortArray(buffer.remaining() / 2).also { buffer.asShortBuffer().get(it) })
    }

    /** Waits for the answer to a message that has exactly one. */
    fun await(type: String): JSONObject {
        while (true) {
            val event = read().control ?: continue
            if (event.getString("type") == "error") error(event.getString("message"))
            if (event.getString("type") == type) return event
        }
    }

    /** Loads the model before there is something to do with it. */
    fun prepare() {
        val device = Regex("--device, (\\w+)").find(route)?.groupValues?.get(1)
        send(JSONObject().put("type", "prepare").put("device", if (gpu && device != null) device else "cpu"))
        await("ready")
    }

    fun close() {
        runCatching { process.destroy() }
    }

    /** A failure whose message is meant for the user. */
    class Explained(message: String) : Exception(message)

    companion object {
        private const val FRAME_LIMIT = 64 * 1024
        private val NO_AUDIO = ShortArray(0)
        /** The first sentence or picture also prepares the driver, which takes a while. */
        private const val GPU_SECONDS = 60L
        private val watch = Executors.newSingleThreadScheduledExecutor { Thread(it, "smalltalkai-gpu-watch").apply { isDaemon = true } }
        private val failed: MutableSet<String> = ConcurrentHashMap.newKeySet()

        /** Choosing a device again gives the graphics processor another chance. */
        fun forgetFailures() = failed.clear()

        private fun onProcessor(args: List<String>) = (args - "--webgpu").toMutableList().also {
            val device = it.indexOf("--device")
            if (device >= 0) it[device + 1] = "cpu"
        }

        private fun little(value: Int) = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array()

        private fun command(context: Context, name: String, args: List<String>): ProcessBuilder {
            val folder = context.applicationInfo.nativeLibraryDir
            // Language detection's model is an asset; the worker needs it as a file.
            val languages = File(context.noBackupFilesDir, "lid.176.ftz")
            if (!languages.isFile) context.assets.open("lid.176.ftz").use { from ->
                val part = File(languages.path + ".part")
                part.outputStream().use(from::copyTo)
                part.renameTo(languages)
            }
            return ProcessBuilder(listOf("$folder/lib$name.so") + args).apply {
                environment().putAll(mapOf(
                    "SMALLTALKAI_READER_DATA" to File(context.filesDir, "reader").path,
                    "SMALLTALKAI_READER_CAPTURE_DIR" to scratch(context).path,
                    "SMALLTALKAI_LANGUAGE_MODEL" to languages.path,
                    "TMPDIR" to context.cacheDir.path,
                    "HOME" to context.filesDir.path,
                ))
                redirectError(ProcessBuilder.Redirect.appendTo(Log.file(context)))
            }
        }

        /** Pictures waiting for recognition. The OCR worker refuses files from anywhere else. */
        fun scratch(context: Context) = File(context.cacheDir, "capture").apply { mkdirs() }

        /** What to run and say, decided by the same code as on the desktop. */
        fun plan(context: Context, config: JSONObject, text: String?, warmVoice: String? = null): JSONObject {
            val process = command(context, "smalltalkai-tts", listOf("--plan")).start()
            val request = JSONObject().put("config", config)
            if (text != null) request.put("text", text)
            if (warmVoice != null) request.put("warm_voice", true).put("language", warmVoice)
            process.outputStream.use { it.write(request.toString().toByteArray()) }
            val answer = process.inputStream.use { it.readBytes() }.decodeToString()
            process.waitFor()
            val plan = JSONObject(answer.ifBlank { error("the reading plan failed") })
            if (plan.has("error")) {
                val reason = plan.getString("error")
                val language = Regex("TTS model does not support (\\w+)").find(reason)?.groupValues?.get(1) ?: error(reason)
                val strings = Strings(context)
                val name = Locale.forLanguageTag(language).getDisplayLanguage(Locale.forLanguageTag(if (strings.arabic) "ar" else "en"))
                throw Explained(strings.t("android.reader.voiceLanguage", "language" to name))
            }
            return plan
        }

        /** Keeps [current] when it already serves this route. */
        fun start(context: Context, prefs: Prefs, name: String, route: JSONObject, current: ReaderWorker?, use: (ReaderWorker) -> Unit): ReaderWorker {
            var args = route.getJSONArray("args").let { list -> (0 until list.length()).map(list::getString) }.toMutableList()
            var job: String? = null
            if ("--webgpu" in args) {
                val model = File(args[args.indexOf("--model-dir") + 1]).name
                if (model in failed || prefs.gpuBlocked(model)) args = onProcessor(args) else job = model
            }
            val key = "$args$route"
            if (current?.route == key && current.alive) return current
            current?.close()
            if (prefs.networkBlocked(route.getString("base_url"))) throw Explained(Strings(context).t("android.network.blocked"))
            val builder = command(context, name, args)
            val speech = name == "smalltalkai-tts"
            val slot = if (route.isNull("key_slot")) null else route.getString("key_slot")
            builder.environment()[if (speech) "SMALLTALKAI_SPEECH_API_KEY" else "SMALLTALKAI_OCR_API_KEY"] =
                slot?.let { prefs.keyFor(it, route.getString("base_url")) }.orEmpty()
            builder.environment()[if (speech) "SMALLTALKAI_READER_REMOTE_SPEECH_INSTRUCTIONS" else "SMALLTALKAI_READER_REMOTE_OCR_PROMPT"] = route.getString("prompt")
            Log.add(context, "Starting $name" + if (job != null) " on the GPU" else "")
            val worker = ReaderWorker(builder.start(), key, prefs, job)
            use(worker)
            try {
                worker.send(JSONObject().put("type", "hello").put("protocol", 1).put("incarnation", "android"))
                worker.await("ready")
            } catch (error: Exception) {
                worker.close()
                throw error
            }
            return worker
        }
    }
}
