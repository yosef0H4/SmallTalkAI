package ai.smalltalk.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.math.sqrt

/**
 * Reads text aloud. Sentences are made ahead by the shared speech worker and played as
 * soon as the first one is ready. Public functions belong to the main thread.
 */
object Speaker {
    enum class State { IDLE, PREPARING, READING, PAUSED }

    private class Chunk(val unit: Int, val rate: Int, val pcm: ShortArray, val last: Boolean = false)

    private class Session(val text: String, val binding: JSONObject?, val done: ((String?) -> Unit)?) {
        @Volatile var plan: JSONObject? = null
        /** Raised by every stop and skip. Work for an older turn is thrown away. */
        @Volatile var turn = 0
        @Volatile var unit = 0
    }

    private val main = Handler(Looper.getMainLooper())
    // One thread, so a cancelled sentence has left the worker before the next request.
    private val producer = Executors.newSingleThreadExecutor()
    @Volatile private var session: Session? = null
    @Volatile private var worker: ReaderWorker? = null
    @Volatile private var track: AudioTrack? = null
    @Volatile private var paused = false
    @Volatile var level = 0f
        private set
    @Volatile var state = State.IDLE
        private set
    var error = ""
        private set
    /** Told on the main thread whenever [state] or the sentence changes. */
    val observers = mutableSetOf<() -> Unit>()

    val sentence: String
        get() = session?.let { active -> active.plan?.getJSONArray("units")?.optJSONObject(active.unit)?.optString("text") }.orEmpty()

    /** "3 / 20" while something with several parts is read. */
    val place: String
        get() = session?.let { active -> active.plan?.getJSONArray("units")?.length()?.takeIf { it > 1 }?.let { "${active.unit + 1} / $it" } }.orEmpty()

    /** [binding] is a voice to try instead of the chosen one. [done] gets null after the last sentence, or what went wrong ("cancelled" when stopped). */
    fun read(context: Context, text: String, binding: JSONObject? = null, done: ((String?) -> Unit)? = null) {
        stop()
        val app = context.applicationContext
        val prefs = Prefs(app)
        val next = Session(text, binding, done)
        session = next
        error = ""
        paused = false
        change(State.PREPARING)
        if (done == null) ReaderService.start(app)
        play(app, prefs, next, 0)
    }

    /** Loads the voice that read last, before there is text for it. */
    fun warm(context: Context) {
        val app = context.applicationContext
        val prefs = Prefs(app)
        if (!prefs.canRead) return
        producer.execute {
            if (session != null || worker?.alive == true) return@execute
            idle.cancel()
            var seconds = 0
            // The reading itself reports what is wrong.
            runCatching {
                val plan = ReaderWorker.plan(app, JSONObject().put("warm_voice", true).put("language", language))
                seconds = plan.getInt("keep_warm_seconds")
                ReaderWorker.start(app, prefs, "smalltalkai-tts", plan.getJSONArray("routes").getJSONObject(0), worker) { worker = it }.prepare()
            }.onFailure {
                Log.add(app, "Preparing the voice failed: ${it.message}")
                closeWorker()
            }
            main.post { if (session == null) idle.start(seconds) }
        }
    }
    @Volatile private var language = "en"

    fun pause() {
        if (state != State.READING && state != State.PREPARING) return
        paused = true
        track?.let { runCatching { it.pause() } }
        change(State.PAUSED)
    }

    fun resume() {
        if (state != State.PAUSED) return
        paused = false
        track?.let { runCatching { it.play() } }
        change(if (track == null) State.PREPARING else State.READING)
    }

    fun stop() {
        val active = session ?: return
        session = null
        silence(active)
        change(State.IDLE)
        rest(active)
        active.done?.invoke("cancelled")
    }

    /** Moves by whole sentences, keeping the paused state off so the new one is heard. */
    fun skip(context: Context, step: Int) {
        val active = session ?: return
        val units = active.plan?.getJSONArray("units") ?: return
        val sentences = (0 until units.length()).map { units.getJSONObject(it).getInt("sentence") }
        val here = sentences.getOrNull(active.unit) ?: return
        val target = if (step > 0) sentences.indexOfFirst { it > here }
            else sentences.indexOfFirst { it == (sentences.filter { other -> other < here }.maxOrNull() ?: here) }
        if (target < 0) return stop()
        silence(active)
        paused = false
        active.unit = target
        change(State.PREPARING)
        val app = context.applicationContext
        play(app, Prefs(app), active, target)
    }

    /** Ends an idle speech worker now, for "Unload models". */
    fun unload() {
        idle.cancel()
        if (session == null) producer.execute(::closeWorker)
    }

    /** The voice stays loaded for a while, as on the desktop, then its process ends. */
    private fun rest(active: Session) {
        idle.start(active.plan?.optInt("keep_warm_seconds") ?: 0)
    }

    private fun closeWorker() {
        worker?.close()
        worker = null
    }

    private val idle = IdleTimer(::unload)

    private fun silence(active: Session) {
        active.turn++
        runCatching { worker?.send(JSONObject().put("type", "cancel").put("job_id", "android").put("generation", active.turn - 1L)) }
        level = 0f
        // The player thread owns the track; pausing and flushing is what ends its blocked write.
        track?.let { runCatching { it.pause(); it.flush() } }
    }

    private fun change(next: State) {
        state = next
        observers.toList().forEach { it() }
    }

    private fun play(context: Context, prefs: Prefs, active: Session, first: Int) {
        idle.cancel()
        val turn = active.turn
        val live = { session === active && active.turn == turn }
        // About 25 seconds ahead: enough to hide a slow sentence, small enough to forget.
        val queue = ArrayBlockingQueue<Chunk>(40)
        fun offer(chunk: Chunk) {
            while (live()) if (queue.offer(chunk, 100, TimeUnit.MILLISECONDS)) return
        }
        producer.execute {
            if (!live()) return@execute
            val failure = runCatching { produce(context, prefs, active, first, turn, live, ::offer) }.exceptionOrNull()
            if (failure != null && live()) {
                Log.add(context, "Reading failed: ${failure.message}")
                closeWorker()
                main.post { if (live()) finish(active, failure.message ?: failure.toString()) }
            } else offer(Chunk(0, 0, ShortArray(0), last = true))
        }
        thread(name = "smalltalkai-speaker", priority = Thread.MAX_PRIORITY) { consume(active, live, queue) }
    }

    private fun produce(context: Context, prefs: Prefs, active: Session, first: Int, turn: Int, live: () -> Boolean, offer: (Chunk) -> Unit) {
        val plan = active.plan ?: ReaderWorker.plan(context, JSONObject().put("text", active.text).put("binding", active.binding)).also { active.plan = it }
        language = plan.getJSONArray("units").getJSONObject(0).getString("language")
        synthesize(context, plan, first, turn, live, { worker }, { route ->
            ReaderWorker.start(context, prefs, "smalltalkai-tts", route, worker) { worker = it }
        }) { index, rate, pcm -> offer(Chunk(index, rate, pcm)) }
    }

    /**
     * Makes an audio file with its own worker, so listening goes on meanwhile. Blocking.
     * [progress] gets the finished and total parts; [live] turning false cancels.
     */
    fun record(context: Context, text: String, target: File, live: () -> Boolean, progress: (Int, Int) -> Unit) {
        val prefs = Prefs(context)
        var own: ReaderWorker? = null
        try {
            AudioFile(target).use { file ->
                val plan = ReaderWorker.plan(context, JSONObject().put("text", text))
                val total = plan.getJSONArray("units").length()
                var part = -1
                synthesize(context, plan, 0, 0, live, { own }, { route ->
                    ReaderWorker.start(context, prefs, "smalltalkai-tts", route, own) { own = it }
                }) { index, rate, pcm ->
                    if (index != part) {
                        part = index
                        progress(index, total)
                    }
                    file.write(rate, pcm)
                }
                check(live()) { "cancelled" }
                file.finish()
            }
        } finally {
            own?.close()
        }
    }

    private fun synthesize(context: Context, plan: JSONObject, first: Int, turn: Int, live: () -> Boolean, active: () -> ReaderWorker?,
            start: (JSONObject) -> ReaderWorker, offer: (Int, Int, ShortArray) -> Unit) {
        val units = plan.getJSONArray("units")
        val gap = plan.getInt("sentence_gap_ms")
        for (index in first until units.length()) {
            if (!live()) return
            val unit = units.getJSONObject(index)
            val route = plan.getJSONArray("routes").getJSONObject(unit.getInt("route"))
            var rate = 0
            var heard = 0
            // After a failure of the graphics processor, the same sentence goes on where its sound ended.
            try {
                rate = speak(start(route), unit, turn, live) { hertz, pcm -> heard += pcm.size; offer(index, hertz, pcm) }
            } catch (failure: Exception) {
                val broken = active()?.takeIf { it.gpu && live() } ?: throw failure
                broken.gpuFailed(context, failure.message ?: failure.javaClass.simpleName)
                var skip = heard
                rate = speak(start(route), unit, turn, live) { hertz, pcm ->
                    val from = minOf(skip, pcm.size)
                    skip -= from
                    if (from < pcm.size) offer(index, hertz, pcm.copyOfRange(from, pcm.size))
                }
            }
            val next = units.optJSONObject(index + 1)
            if (rate > 0 && gap > 0 && next != null && next.getInt("sentence") != unit.getInt("sentence"))
                offer(index, rate, ShortArray(rate * gap / 1000))
        }
    }

    /** One sentence. Returns the sample rate, or 0 when there was no sound. */
    private fun speak(current: ReaderWorker, unit: JSONObject, turn: Int, live: () -> Boolean, offer: (Int, ShortArray) -> Unit): Int {
        current.send(JSONObject().put("type", "synthesize").put("job_id", "android").put("generation", turn.toLong())
            .put("sentence", unit.getInt("sentence")).put("unit", unit.getInt("unit")).put("text", unit.getString("spoken"))
            .put("voice", unit.getString("voice")).put("steps", unit.opt("steps")).put("language", unit.getString("language"))
            .put("speed", unit.getDouble("speed")).put("device", if (current.gpu) unit.getString("device") else "cpu"))
        var rate = 0
        while (true) {
            val event = current.read()
            if (event.header != null) {
                rate = event.header.getInt("sample_rate")
                if (event.pcm.isNotEmpty()) offer(rate, event.pcm)
                continue
            }
            val control = event.control!!
            when (control.getString("type")) {
                "finished", "cancelled" -> break
                "error" -> if (live()) error(control.getString("message")) else break
            }
        }
        if (live()) current.gpuWorked()
        return rate
    }

    private fun consume(active: Session, live: () -> Boolean, queue: ArrayBlockingQueue<Chunk>) {
        var output: AudioTrack? = null
        var rate = 0
        var frames = 0
        fun drain(current: AudioTrack) {
            // Silence follows the last word until it has been heard. Stopping instead would set the position
            // to 0, so nothing could tell when the sound is over. The extra time covers Bluetooth's delay.
            val end = frames + rate * 2 / 5
            val silence = ShortArray(rate / 10)
            var last = -1
            var still = 0
            while (live() && current.playbackHeadPosition < end && still < 50) {
                if (current.write(silence, 0, silence.size, AudioTrack.WRITE_NON_BLOCKING) < 0) break
                val now = current.playbackHeadPosition
                still = if (paused || now != last) 0 else still + 1
                last = now
                Thread.sleep(40)
            }
            if (track === current) track = null
            current.release()
        }
        try {
            while (live()) {
                val chunk = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
                if (chunk.last) break
                if (output == null || rate != chunk.rate) {
                    output?.let(::drain)
                    rate = chunk.rate
                    frames = 0
                    output = open(rate)
                    track = output
                    if (!paused) output.play()
                }
                if (active.unit != chunk.unit || state == State.PREPARING) main.post {
                    if (!live()) return@post
                    active.unit = chunk.unit
                    change(if (paused) State.PAUSED else State.READING)
                }
                level = loudness(chunk.pcm)
                var at = 0
                while (live() && at < chunk.pcm.size) {
                    // Small steps keep pause and stop immediate.
                    val wrote = output.write(chunk.pcm, at, minOf(rate / 10, chunk.pcm.size - at), AudioTrack.WRITE_NON_BLOCKING)
                    if (wrote < 0) error("audio output failed ($wrote)")
                    at += wrote
                    frames += wrote
                    if (wrote == 0) Thread.sleep(20)
                }
            }
            output?.let(::drain)
            output = null
            main.post { if (live()) finish(active, null) }
        } catch (failure: Exception) {
            main.post { if (live()) finish(active, failure.message ?: failure.toString()) }
        } finally {
            level = 0f
            output?.let {
                if (track === it) track = null
                it.release()
            }
        }
    }

    private fun finish(active: Session, failure: String?) {
        session = null
        active.turn++
        error = failure.orEmpty()
        change(State.IDLE)
        rest(active)
        active.done?.invoke(failure)
    }

    private fun open(rate: Int) = AudioTrack.Builder()
        .setAudioAttributes(ATTRIBUTES)
        .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
        .setBufferSizeInBytes(maxOf(rate / 2, AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)))
        .build()

    private fun loudness(pcm: ShortArray): Float {
        if (pcm.isEmpty()) return 0f
        var sum = 0.0
        for (sample in pcm) sum += sample.toDouble() * sample
        return Native.meterLevel((sqrt(sum / pcm.size) / Short.MAX_VALUE).toFloat(), level)
    }

    val ATTRIBUTES: AudioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
}
