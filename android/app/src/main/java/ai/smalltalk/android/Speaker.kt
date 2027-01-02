package ai.smalltalk.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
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

    private class Session(val text: String, val binding: JSONObject?, val say: Boolean, val done: ((String?) -> Unit)?) {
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
    /** Something is said for Type to talk, or about to be. */
    val busyTalking get() = session?.say == true
    /** Told on the main thread whenever [state] or the sentence changes. */
    val observers = mutableSetOf<() -> Unit>()

    val sentence: String
        get() = session?.let { active -> active.plan?.getJSONArray("units")?.optJSONObject(active.unit)?.optString("text") }.orEmpty()

    /** "3 / 20" while something with several parts is read. */
    val place: String
        get() = session?.let { active -> active.plan?.getJSONArray("units")?.length()?.takeIf { it > 1 }?.let { "${active.unit + 1} / $it" } }.orEmpty()

    /**
     * [binding] is a voice to try instead of the chosen one. [say] is for Type to talk, which has its own voice and the
     * phone's own speaker. [done] gets null after the last sentence, or what went wrong ("cancelled" when stopped).
     */
    fun read(context: Context, text: String, binding: JSONObject? = null, say: Boolean = false, done: ((String?) -> Unit)? = null) {
        stop()
        val app = context.applicationContext
        val prefs = Prefs(app)
        val next = Session(text, binding, say, done)
        session = next
        error = ""
        paused = false
        change(State.PREPARING)
        if (done == null) {
            ReaderService.start(app)
            val audio = app.getSystemService(Context.AUDIO_SERVICE) as AudioManager
            if (audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0) tell(app, Strings(app).t("android.talk.silent"))
        }
        play(app, prefs, next, 0)
    }

    /** A window that talks is open. Its voice stays loaded, so that nobody waits for it again in a conversation. */
    var needed = false
        set(on) {
            field = on
            if (on) idle.cancel() else if (session == null) idle.start(resting)
        }
    private var resting = 0

    /** Loads the voice that read last, or that of Type to talk, before there is text for it. */
    fun warm(context: Context, say: Boolean = false) {
        val app = context.applicationContext
        val prefs = Prefs(app)
        if (!prefs.canRead(say)) return
        producer.execute {
            if (session != null || !say && worker?.alive == true) return@execute
            idle.cancel()
            var seconds = 0
            // The reading itself reports what is wrong.
            runCatching {
                val plan = ReaderWorker.plan(app, JSONObject().put("warm_voice", true).put("language", language).put("say", say))
                seconds = plan.getInt("keep_warm_seconds")
                ReaderWorker.start(app, prefs, "smalltalkai-tts", plan.getJSONArray("routes").getJSONObject(0), worker) { worker = it }.prepare(plan.getString("voice"))
            }.onFailure {
                Log.add(app, "Preparing the voice failed: ${it.message}")
                closeWorker()
            }
            main.post { if (session == null) rest(seconds) }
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
        rest(active.plan?.optInt("keep_warm_seconds") ?: 0)
    }

    private fun rest(seconds: Int) {
        resting = seconds
        if (!needed) idle.start(seconds)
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
        val make = make@{
            if (!live()) return@make
            val failure = runCatching { produce(context, prefs, active, first, turn, live, ::offer) }.exceptionOrNull()
            if (failure != null && live()) {
                Log.add(context, "Reading failed: ${failure.message}")
                closeWorker()
                main.post { if (live()) finish(context, active, failure.message ?: failure.toString()) }
            } else offer(Chunk(0, 0, ShortArray(0), last = true))
        }
        // A sentence whose sound is kept does not wait for a voice that is still loading.
        if (active.say) thread(name = "smalltalkai-kept") { if (sounds(context, active)) make() else producer.execute(make) }
        else producer.execute(make)
        thread(name = "smalltalkai-speaker", priority = Thread.MAX_PRIORITY) { consume(context, active, live, queue) }
    }

    private fun plan(context: Context, active: Session) = active.plan ?: ReaderWorker.plan(context,
        JSONObject().put("text", active.text).put("binding", active.binding).put("say", active.say)).also { active.plan = it }

    /** Whether every part has its sound already. What goes wrong here is told when it is really made. */
    private fun sounds(context: Context, active: Session) = runCatching {
        val units = plan(context, active).getJSONArray("units")
        (0 until units.length()).all { index -> units.getJSONObject(index).text("kept").let { it.isNotEmpty() && File(it).isFile } }
    }.getOrDefault(false)

    private fun produce(context: Context, prefs: Prefs, active: Session, first: Int, turn: Int, live: () -> Boolean, offer: (Chunk) -> Unit) {
        val plan = plan(context, active)
        language = plan.getJSONArray("units").getJSONObject(0).getString("language")
        synthesize(context, plan, first, turn, live, { worker }, { route ->
            ReaderWorker.start(context, prefs, "smalltalkai-tts", route, worker) { worker = it }
        }) { index, rate, pcm -> offer(Chunk(index, rate, pcm)) }
        if (first == 0) kept(plan, active.text, live)
    }

    /** Every part of a quick sentence was made and saved, so the next time it needs no voice. */
    private fun kept(plan: JSONObject, text: String, live: () -> Boolean) {
        if (live() && !plan.getJSONArray("units").getJSONObject(0).isNull("kept")) Native.ask("say-kept", JSONObject().put("text", text))
    }

    /**
     * Makes the sound of quick sentences that have none, one after the other, with the voice that is loaded. Something
     * that is said meanwhile comes right after the sentence that is being made. [told] is called on the main thread
     * with how many are done, and what went wrong. With [free], an online voice is left alone.
     */
    fun keep(context: Context, texts: List<String>, free: Boolean, wanted: () -> Boolean, ended: () -> Unit, told: (Int, String?) -> Unit) {
        val app = context.applicationContext
        fun make(at: Int): Unit = producer.execute {
            if (!wanted()) return@execute ended()
            val failure = runCatching {
                val text = texts[at]
                val plan = ReaderWorker.plan(app, JSONObject().put("text", text).put("say", true))
                val routes = plan.getJSONArray("routes")
                if (free && (0 until routes.length()).any { routes.getJSONObject(it).getString("base_url").isNotEmpty() }) return@execute ended()
                synthesize(app, plan, 0, 0, { true }, { worker }, { route ->
                    ReaderWorker.start(app, Prefs(app), "smalltalkai-tts", route, worker) { worker = it }
                }) { _, _, _ -> }
                kept(plan, text) { true }
                main.post { if (session == null) rest(plan.getInt("keep_warm_seconds")) }
            }.exceptionOrNull()
            if (failure != null) {
                Log.add(app, "Making a sentence failed: ${failure.message}")
                closeWorker()
            }
            main.post { told(if (failure == null) at + 1 else at, failure?.let { it.message ?: it.toString() }) }
            if (failure == null && at + 1 < texts.size) make(at + 1) else ended()
        }
        make(0)
    }

    /**
     * Makes an audio file with its own worker, so listening goes on meanwhile. Blocking.
     * [progress] gets the finished and total parts; [live] turning false cancels.
     */
    fun record(context: Context, text: String, target: File, live: () -> Boolean, progress: (Int, Int) -> Unit) {
        val prefs = Prefs(context)
        var own: ReaderWorker? = null
        try {
            val plan = ReaderWorker.plan(context, JSONObject().put("text", text))
            // The first of several voices may have a lower rate than the ones after it.
            AudioFile(target, if (plan.getJSONArray("routes").length() > 1) 44_100 else 0).use { file ->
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
            val file = unit.text("kept").takeIf(String::isNotEmpty)?.let(::File)
            val sound = file?.let(KeptSound::load)
            var rate = 0
            var heard = 0
            val made = ArrayList<ShortArray>()
            fun give(hertz: Int, pcm: ShortArray) {
                if (file != null) made += pcm
                offer(index, hertz, pcm)
            }
            // After a failure of the graphics processor, the same sentence goes on where its sound ended.
            if (sound != null) {
                rate = sound.first
                offer(index, rate, sound.second)
            } else try {
                rate = speak(start(route), unit, turn, live) { hertz, pcm -> heard += pcm.size; give(hertz, pcm) }
            } catch (failure: Exception) {
                val broken = active()?.takeIf { it.gpu && live() } ?: throw failure
                broken.gpuFailed(context, failure.message ?: failure.javaClass.simpleName)
                var skip = heard
                rate = speak(start(route), unit, turn, live) { hertz, pcm ->
                    val from = minOf(skip, pcm.size)
                    skip -= from
                    if (from < pcm.size) give(hertz, pcm.copyOfRange(from, pcm.size))
                }
            }
            if (sound == null && file != null && rate > 0 && live()) KeptSound.store(file, rate, made)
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

    private fun consume(context: Context, active: Session, live: () -> Boolean, queue: ArrayBlockingQueue<Chunk>) {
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
                    if (active.say) output.preferredDevice = phoneSpeaker(context)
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
            main.post { if (live()) finish(context, active, null) }
        } catch (failure: Exception) {
            Log.add(context, "Playing the voice failed: ${failure.message}")
            main.post { if (live()) finish(context, active, failure.message ?: failure.toString()) }
        } finally {
            level = 0f
            output?.let {
                if (track === it) track = null
                it.release()
            }
        }
    }

    private fun finish(context: Context, active: Session, failure: String?) {
        session = null
        active.turn++
        error = failure.orEmpty()
        change(State.IDLE)
        rest(active)
        // Who gave [done] has a place of their own to say it.
        if (failure != null && active.done == null) tell(context, Strings(context).readingError(failure))
        active.done?.invoke(failure)
    }

    private fun open(rate: Int) = AudioTrack.Builder()
        .setAudioAttributes(ATTRIBUTES)
        .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
        .setBufferSizeInBytes(maxOf(rate / 2, AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)))
        .build()

    /** People in front of you do not hear your headphones. */
    private fun phoneSpeaker(context: Context) = (context.getSystemService(Context.AUDIO_SERVICE) as AudioManager)
        .getDevices(AudioManager.GET_DEVICES_OUTPUTS).firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }

    private fun loudness(pcm: ShortArray): Float {
        if (pcm.isEmpty()) return 0f
        var sum = 0.0
        for (sample in pcm) sum += sample.toDouble() * sample
        return Native.meterLevel((sqrt(sum / pcm.size) / Short.MAX_VALUE).toFloat(), level)
    }

    val ATTRIBUTES: AudioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
}
