package ai.smalltalk.android

import android.content.ComponentName
import java.io.File
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.SystemClock
import org.json.JSONObject

/**
 * Keyboard-side handle on the speech worker process. It owns the stuck-worker
 * watchdog: every load and transcription gets a deadline from the shared
 * desktop formula, a countdown is reported near the end, and a worker that
 * runs out of time is killed so the next dictation starts clean.
 */
class InferClient(
    private val context: Context,
    private val prefs: Prefs,
    private var listener: Listener,
    private val serviceClass: Class<out InferService> = InferService::class.java,
    /** A model test must show that the GPU failed instead of quietly using the CPU. */
    private val cpuFallback: Boolean = true,
    /** Runs this model file whatever the settings say, for a test. */
    private val only: String? = null,
) {
    interface Listener {
        fun onModelLoading()
        fun onModelReady(loadMs: Long)
        fun onModelUnloaded()
        fun onModelFailed(error: String)
        fun onTranscript(session: Int, text: String)
        fun onProgress(percent: Int) {}
        fun onTranscriptFailed(session: Int, error: String)
        fun onRemoteStatus(fallingBack: Boolean) {}
        fun onGpuFallback() {}
        /** [phase] 0 = loading, 1 = transcribing; [secondsLeft] null clears the countdown. */
        fun onCountdown(phase: Int, secondsLeft: Int?)
        fun onStuck(phase: Int, seconds: Int)
    }

    companion object {
        private val clients = mutableSetOf<InferClient>()
        private var keyboard: InferClient? = null

        /**
         * The keyboard's client. Android destroys the keyboard whenever another one is
         * chosen, so the client outlives it and the model stays until the idle timeout.
         */
        fun forKeyboard(context: Context, listener: Listener): InferClient {
            val app = context.applicationContext
            return keyboard?.also { it.listener = listener }
                ?: InferClient(app, Prefs(app), listener).also { keyboard = it }
        }

        private object Detached : Listener {
            override fun onModelLoading() {}
            override fun onModelReady(loadMs: Long) {}
            override fun onModelUnloaded() {}
            override fun onModelFailed(error: String) {}
            override fun onTranscript(session: Int, text: String) {}
            override fun onTranscriptFailed(session: Int, error: String) {}
            override fun onCountdown(phase: Int, secondsLeft: Int?) {}
            override fun onStuck(phase: Int, seconds: Int) {}
        }

        /** Ends every speech worker now, also one that is busy. Main thread only. */
        fun unloadAll() = clients.toList().forEach { it.stopNow() }
    }

    private data class Local(val file: File, val installed: Boolean, val parakeet: Boolean, val gpu: Boolean, val language: String) {
        val key get() = "${file.path}|$gpu"
        val sizeMb get() = (file.length() / (1024 * 1024)).coerceAtLeast(1)
    }

    /** The recording itself, or a [sound] file of the same samples that its owner deletes. */
    private class Job(val session: Int, val language: String, val pcm: ShortArray, val route: Local, var remote: Online?,
        val sound: File? = null, val samples: Long = pcm.size.toLong(), val start: Long = 0, val timed: Boolean = false)

    private val main = Handler(Looper.getMainLooper())
    private var service: Messenger? = null
    private var pid = 0
    private var bound = false
    private var loadedKey: String? = null

    /** Whether the model is in memory. A server has its own. */
    val loaded get() = loadedKey != null
    private var loadingRoute: Local? = null
    private var pending: Job? = null
    private var running: Job? = null
    private var runningFile: File? = null
    private var runningAudioMs = 0L
    private var deadlineAt = 0L
    private var startedAt = 0L
    private var phase = -1
    private var lastCountdown: Int? = null
    private var watched: Local? = null
    private var logStart = 0L

    private val replies = Messenger(Handler(Looper.getMainLooper()) { message ->
        onReply(message)
        true
    })

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) {
            service = Messenger(binder)
            send(InferService.MSG_HELLO)
            loadingRoute?.let { requestLoad(force = true) }
            pump()
        }

        override fun onServiceDisconnected(name: ComponentName) {
            // The worker died (killed by us, by the system or by a crash).
            val wasBusy = phase >= 0
            val route = watched
            val ended = pid
            Log.add(context, "Worker $ended disconnected while ${listOf("idle", "loading", "transcribing", "calling the server")[phase + 1]}")
            // Android records the reason shortly after the process is gone.
            main.postDelayed({ Log.exitReason(context, ended) }, 1500)
            val remote = running?.takeIf { it.remote != null }
            val local = running ?: pending
            service = null
            pid = 0
            loadedKey = null
            stopWatch()
            loadingRoute = null
            clearRunning()
            pending = null
            disconnect()
            if (remote != null) fallback(remote)
            else if (wasBusy && route?.gpu == true) gpuFailed(route, local, "worker_crashed")
            else if (wasBusy) {
                if (local == null) listener.onModelFailed("worker_crashed")
                else listener.onTranscriptFailed(local.session, "worker_crashed")
            } else listener.onModelUnloaded()
        }
    }

    private val idle = Runnable { unload() }
    private val tick = object : Runnable {
        override fun run() = watch()
    }

    private fun route(language: String): Local {
        val route = if (only == null) prefs.route(language) else Route(Native.ask("route", JSONObject().put("language", language).put("file", only)).getJSONObject("ok"))
        return Local(File(route.path), route.installed, route.parakeet, route.gpu && !(cpuFallback && prefs.gpuBlocked(route.file)), route.language)
    }
    private fun online(language: String) = if (only == null) prefs.route(language).online else null

    /** The GPU driver crashed, hung or refused the model: transcribe the same recording on the CPU. */
    private fun gpuFailed(route: Local, job: Job?, error: String) {
        val reason = Log.reason(context, logStart).ifEmpty { error }
        prefs.gpuFailed(route.file.name, reason)
        Log.add(context, "GPU failed for ${route.file.name}: $reason")
        if (!cpuFallback) {
            if (job == null) listener.onModelFailed("gpu_failed:$reason")
            else listener.onTranscriptFailed(job.session, "gpu_failed:$reason")
            return
        }
        Log.add(context, "Using the CPU instead")
        listener.onGpuFallback()
        val cpu = route.copy(gpu = false)
        if (job != null && pending == null) pending = Job(job.session, job.language, job.pcm, cpu, null, job.sound, job.samples, job.start, job.timed)
        prepareRoute(cpu)
        pump()
    }

    fun canTranscribe(allowRemote: Boolean = true, language: String = prefs.language) =
        route(language).installed || (allowRemote && online(language) != null)

    /** The owner is gone: drop its work but keep the model until the idle timeout. */
    fun detach(owner: Listener) {
        if (listener !== owner) return
        dropPending()
        listener = Detached
        if (loadedKey != null) scheduleIdle()
    }

    val loading get() = loadingRoute != null
    val ready get() = loadedKey == route(prefs.language).key
    val busy get() = running != null || pending != null

    /** Starts the worker and loads the model in the background (prewarm). */
    fun prepare(allowRemote: Boolean, language: String = prefs.language) {
        if (!allowRemote || online(language) == null) prepareRoute(route(language))
    }

    private fun prepareRoute(route: Local) {
        main.removeCallbacks(idle)
        if (loadedKey == route.key) scheduleIdle()
        if (running != null || loadingRoute != null || loadedKey == route.key) return
        if (!route.installed) return
        loadingRoute = route
        listener.onModelLoading()
        if (!bound) connect() else requestLoad(force = false)
    }

    /** [start] is how much of the same recording was transcribed before, so the cuts stay the same. */
    fun transcribe(session: Int, pcm: ShortArray, language: String, allowRemote: Boolean = true, start: Long = 0) =
        transcribe(session, language, allowRemote, pcm, null, pcm.size.toLong(), start)

    /** 16 kHz mono samples of any length. With [timed] the text is JSON with the time of every word. */
    fun transcribeFile(session: Int, sound: File, samples: Long, language: String, timed: Boolean) =
        transcribe(session, language, only == null, ShortArray(0), sound, samples, timed = timed)

    private fun transcribe(session: Int, language: String, allowRemote: Boolean, pcm: ShortArray, sound: File?, samples: Long, start: Long = 0,
        timed: Boolean = false) {
        val remote = if (allowRemote) online(language) else null
        val route = route(language)
        if (remote == null && !route.installed) {
            listener.onTranscriptFailed(session, "no_model")
            return
        }
        pending = Job(session, language, pcm, route, remote, sound, samples, start, timed)
        if (remote == null) prepareRoute(route)
        else {
            listener.onRemoteStatus(false)
            if (!bound) connect()
        }
        pump()
    }

    /** Forget a queued job that a newer dictation replaced. */
    fun dropPending() {
        pending = null
        if (running?.remote != null) {
            stopWatch()
            clearRunning()
            recycle()
        }
    }

    private fun connect() {
        clients.add(this)
        Log.trim(context)
        bound = context.bindService(Intent(context, serviceClass), connection, Context.BIND_AUTO_CREATE or Context.BIND_IMPORTANT)
        if (!bound) {
            loadingRoute = null
            val job = pending
            pending = null
            if (job == null) listener.onModelFailed("could not start the speech worker")
            else listener.onTranscriptFailed(job.session, "worker_crashed")
        }
    }

    private fun disconnect() {
        clients.remove(this)
        if (bound) runCatching { context.unbindService(connection) }
        bound = false
        service = null
    }

    private fun requestLoad(force: Boolean) {
        val target = service ?: return
        val route = loadingRoute ?: return
        if (!force && phase == 0) return
        val data = Bundle().apply {
            putString("model", route.file.path)
            putString("language", route.language)
            putBoolean("gpu", route.gpu)
            putBoolean("parakeet", route.parakeet)
        }
        logStart = Log.size(context)
        send(InferService.MSG_LOAD, 0, data, target)
        startWatch(0, 0, route)
    }

    private fun pump() {
        if (running != null || loadingRoute != null) return
        val job = pending ?: return
        val target = service ?: return
        val remote = job.remote
        if (remote == null && loadedKey != job.route.key) {
            prepareRoute(job.route)
            return
        }
        pending = null
        val file = job.sound ?: runCatching {
            File.createTempFile("dictation-", ".pcm", context.cacheDir).also {
                runningFile = it
                InferService.writePcm(it, job.pcm)
            }
        }.getOrElse {
            clearRunning()
            listener.onTranscriptFailed(job.session, "could not save the recording")
            return
        }
        running = job
        runningAudioMs = job.samples * 1000L / Recorder.RATE
        send(if (remote == null) InferService.MSG_TRANSCRIBE else InferService.MSG_REMOTE, job.session, Bundle().apply {
            putString("pcm", file.path)
            putBoolean("keep", job.sound != null)
            putString("language", if (remote == null) job.route.language else job.language)
            putBoolean("oneShot", prefs.oneShot)
            putLong("start", job.start)
            putBoolean("timed", job.timed)
            if (remote != null) {
                putString("connection", remote.connection.toString())
                putString("key", remote.key)
            }
        }, target)
        startWatch(if (remote == null) 1 else 2, runningAudioMs, job.route)
    }

    private fun fallback(job: Job) {
        if (job.remote?.fallback == false) {
            listener.onTranscriptFailed(job.session, if (prefs.networkBlocked(job.remote!!.url)) "network_blocked" else "remote_failed")
            return
        }
        if (!job.route.installed) {
            listener.onTranscriptFailed(job.session, if (job.remote?.let { prefs.networkBlocked(it.url) } == true) "network_blocked" else "remote_failed_no_fallback")
            return
        }
        if (pending != null) return pump()
        listener.onRemoteStatus(true)
        job.remote = null
        pending = job
        prepareRoute(job.route)
        pump()
    }

    private fun send(what: Int, arg: Int = 0, data: Bundle? = null, target: Messenger? = service) {
        val message = Message.obtain(null, what, arg, 0)
        message.replyTo = replies
        if (data != null) message.data = data
        runCatching { target?.send(message) }
    }

    private fun onReply(message: Message) {
        when (message.what) {
            InferService.MSG_HELLO -> pid = message.arg1
            InferService.MSG_LOADED -> {
                stopWatch()
                loadedKey = loadingRoute?.key
                loadingRoute = null
                listener.onModelReady(message.data.getLong("ms"))
                pump()
                scheduleIdle()
            }
            InferService.MSG_PROGRESS -> listener.onProgress(message.arg1)
            InferService.MSG_RESULT -> {
                val job = running?.takeIf { it.session == message.arg1 } ?: return
                stopWatch()
                clearRunning()
                val elapsed = message.data.getLong("ms")
                // Learn this phone's speed, as the desktop watchdog does (EWMA, alpha 0.3).
                if (job.remote == null && runningAudioMs >= 2000) {
                    val speed = elapsed.toFloat() / runningAudioMs
                    val old = prefs.observedSpeed
                    prefs.observedSpeed = if (old > 0) old * 0.7f + speed * 0.3f else speed
                }
                if (job.remote == null && job.route.gpu) prefs.gpuWorked(job.route.file.name)
                val timed = message.data.getString("file")?.let(::File)
                listener.onTranscript(job.session, timed?.let { file -> file.readText().also { file.delete() } }
                    ?: message.data.getString("text").orEmpty())
                pump()
                scheduleIdle()
            }
            InferService.MSG_ERROR -> {
                if (message.arg1 != -1 && running?.session != message.arg1) return
                val error = message.data.getString("error").orEmpty()
                val route = watched
                stopWatch()
                if (route?.gpu == true && running?.remote == null) {
                    val job = running ?: pending
                    clearRunning()
                    pending = null
                    recycle()
                    gpuFailed(route, job, error)
                    return
                }
                if (message.arg1 == -1) {
                    loadingRoute = null
                    loadedKey = null
                    listener.onModelFailed(error)
                    pending?.let { listener.onTranscriptFailed(it.session, error) }
                    pending = null
                } else {
                    val job = running
                    clearRunning()
                    if (job?.remote != null) fallback(job)
                    else listener.onTranscriptFailed(message.arg1, error)
                    pump()
                }
                scheduleIdle()
            }
        }
    }

    private fun startWatch(newPhase: Int, audioMs: Long, route: Local) {
        phase = newPhase
        watched = route
        startedAt = SystemClock.elapsedRealtime()
        val hardware = if (route.gpu) 0 else 1
        deadlineAt = startedAt + if (newPhase == 2) (running?.remote?.timeoutMs ?: 60_000L) + 5_000L
            else Native.deadlineMs(newPhase, hardware, audioMs, route.sizeMb, prefs.observedSpeed.toDouble(), prefs.patience)
        lastCountdown = null
        main.removeCallbacks(tick)
        main.postDelayed(tick, 250)
    }

    private fun stopWatch() {
        if (lastCountdown != null) listener.onCountdown(phase, null)
        lastCountdown = null
        phase = -1
        main.removeCallbacks(tick)
    }

    private fun watch() {
        if (phase < 0) return
        val now = SystemClock.elapsedRealtime()
        if (phase != 2 && !prefs.watchdogEnabled) {
            main.postDelayed(tick, 1000)
            return
        }
        val left = deadlineAt - now
        if (left <= 0) {
            kill()
            return
        }
        // Count down for the last 20 s, or the second half of a short deadline.
        val window = minOf(20_000L, (deadlineAt - startedAt) / 2)
        if (phase != 2 && left <= window) {
            val seconds = ((left + 999) / 1000).toInt()
            if (seconds != lastCountdown) {
                lastCountdown = seconds
                listener.onCountdown(phase, seconds)
            }
        }
        main.postDelayed(tick, 250)
    }

    private fun kill() {
        val stuckPhase = phase
        val seconds = ((SystemClock.elapsedRealtime() - startedAt) / 1000).toInt()
        val job = running
        val route = watched
        Log.add(context, "Worker $pid stopped: no answer after $seconds s while ${if (stuckPhase == 0) "loading" else "transcribing"}")
        stopWatch()
        clearRunning()
        recycle()
        if (stuckPhase != 2 && route?.gpu == true) {
            val queued = job ?: pending
            pending = null
            gpuFailed(route, queued, "no answer after $seconds s")
            return
        }
        if (stuckPhase == 2 && job != null) {
            fallback(job)
            return
        }
        listener.onStuck(stuckPhase, seconds)
        job?.let { listener.onTranscriptFailed(it.session, "stuck") }
        pending?.let { listener.onTranscriptFailed(it.session, "stuck") }
        pending = null
    }

    private fun clearRunning() {
        running = null
        runningFile?.delete()
        runningFile = null
    }

    private fun recycle() {
        loadingRoute = null
        loadedKey = null
        if (pid > 0) Process.killProcess(pid)
        pid = 0
        disconnect()
    }

    /** Ends the worker, also in the middle of its work. */
    fun stopNow() {
        main.removeCallbacks(idle)
        val jobs = listOfNotNull(running, pending)
        pending = null
        stopWatch()
        clearRunning()
        recycle()
        listener.onModelUnloaded()
        jobs.forEach { listener.onTranscriptFailed(it.session, "cancelled") }
    }

    private fun scheduleIdle() {
        main.removeCallbacks(idle)
        main.postDelayed(idle, prefs.idleUnloadSeconds * 1000L)
    }

    /** Ends the worker process, returning all model memory. */
    fun unload() {
        main.removeCallbacks(idle)
        if (busy) return scheduleIdle()
        val wasLoaded = loadedKey != null
        loadedKey = null
        loadingRoute = null
        stopWatch()
        disconnect()
        if (wasLoaded) listener.onModelUnloaded()
    }

    /** Settings changed: reload on next use. */
    fun invalidate() {
        if (loadedKey != null && loadedKey != route(prefs.language).key && !busy) {
            loadedKey = null
            disconnect()
            listener.onModelUnloaded()
        }
    }
}
