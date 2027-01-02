package ai.smalltalk.android

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.inputmethodservice.InputMethodService
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.view.WindowManager

/** The longest stop delay that is only there to keep the last word, as on the desktop. */
private const val SYLLABLE_GRACE_MS = 500L

/** After a dictation ends, a press meant for Cancel must not type the last text again. */
private const val REPEAT_AFTER_MS = 600L

/**
 * Speech to text inside a keyboard: recording, the slices that become text while talking, cleanup, and the notices about all of it.
 * The full keyboard and the voice-only one share it, and only show it and put its text into the field.
 */
class Dictation(private val ime: InputMethodService, private val prefs: Prefs, private val host: Host) : InferClient.Listener {
    interface Host {
        val strings: Strings
        /** A field that must not be dictated into, such as a password. */
        val sensitive: Boolean
        /** Type in capitals. */
        val capitals: Boolean
        /** The mode changed. */
        fun render()
        fun renderStatus()
        fun renderWave(level: Float, live: Boolean)
        /** Puts [text] into the field. [session] is the dictation it ends, or null when it is typed once more. */
        fun write(text: String, session: Int?)
    }

    enum class Mode { IDLE, RECORDING, TRANSCRIBING, CLEANING }

    companion object {
        /** The last text that was typed, only in memory. It outlives the keyboards' own instances. */
        var lastTyped = ""
            private set
    }

    private val main = Handler(Looper.getMainLooper())
    private val infer = InferClient.forKeyboard(ime, this)
    private val allowsRemote get() = !host.sensitive
    private val recorder = Recorder(onEnded = { full -> main.post { recordingEnded(full) } }) { level -> main.post { pushLevel(level) } }

    var mode = Mode.IDLE
        private set
    // Results can outlive a keyboard instance, so session numbers must not repeat.
    var session = SystemClock.elapsedRealtime().toInt()
        private set
    private var transcribingSession = -1

    // One line: the current state, which a notice replaces while it lasts. Notices follow the
    // desktop overlay (OverlayContent in src/capture/overlay_model.rs): one at a time, and a
    // lower level never replaces a higher one.
    enum class Level { INFO, WARNING, ERROR }
    var notice: String? = null
        private set
    var noticeLevel = Level.INFO
        private set

    private var audioLevel = 0f
    private var levelCount = 0
    private val expireNotice = Runnable { clearNotice() }

    private val chunks by lazy {
        LiveChunks(recorder, { id, pcm, start -> infer.transcribe(id, pcm, prefs.language, allowRemote = false, start = start) }) { number, text ->
            // Stays until the next slice, so it is clear how much is already safe.
            notify(Level.INFO, host.strings.t("notice.recordingChunk", "number" to number) + if (text.isEmpty()) "" else " · \u2068${newest(text)}\u2069", null)
        }
    }
    private val slice = object : Runnable {
        override fun run() {
            if (mode != Mode.RECORDING) return
            if (!infer.busy && !infer.loading) chunks.poll()
            main.postDelayed(this, 500)
        }
    }

    // ---- The talk button --------------------------------------------------

    /** Starts, or finishes what was started. A new press always wins over a transcription that is still running. */
    fun toggle() = if (mode == Mode.RECORDING) finishRecording() else startRecording()

    /** Whether the last dictation may be typed again now. Right after one ended, the press was meant to cancel it. */
    val rested get() = SystemClock.uptimeMillis() - idleSince > REPEAT_AFTER_MS

    // ---- Recording and its text -------------------------------------------

    /** Loads the model, or says what is missing. Returns whether it is possible to talk. */
    fun prepare(): Boolean {
        infer.invalidate()
        if (!hasModel) say(host.strings.t("android.status.noModel"), error = true)
        else if (!hasMic()) say(host.strings.t("android.status.noPermission"), error = true)
        else {
            infer.prepare(allowsRemote)
            return true
        }
        return false
    }

    /** The settings may have changed. */
    fun refresh() = infer.invalidate()
    val hasModel get() = infer.canTranscribe(allowsRemote)
    val possible get() = hasModel && hasMic()

    fun useLanguage(language: String) {
        prefs.language = language
        infer.prepare(allowsRemote, language = language)
    }

    fun end() {
        if (mode == Mode.RECORDING) {
            val power = ime.getSystemService(Context.POWER_SERVICE) as PowerManager
            if (!power.isInteractive) Log.add(ime, "The screen turned off while recording, battery saver ${if (power.isPowerSaveMode) "on" else "off"}")
        }
        val lost = mode != Mode.IDLE
        session++
        recorder.cancel()
        chunks.reset()
        infer.dropPending()
        // A model that is still loading stays announced, and so does what went wrong until it was read.
        if (!infer.loading && noticeLevel == Level.INFO) clearNotice()
        setMode(Mode.IDLE)
        if (lost) say(host.strings.t("notice.cancelled"))
    }

    /** The recording cannot go on. What was said so far still becomes text. */
    private fun recordingEnded(full: Boolean) {
        if (mode != Mode.RECORDING) return
        finishRecording()
        warn(host.strings.t(if (full) "notice.recordingBufferFull" else "notice.microphoneLost"))
    }

    fun close() {
        recorder.cancel()
        main.removeCallbacksAndMessages(null)
        infer.detach(this)
    }

    fun hasMic() = ime.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    fun startRecording() {
        if (host.sensitive) return warn(host.strings.t("android.status.privateField"))
        if (!hasModel) return say(host.strings.t("android.status.noModel"), error = true)
        if (!hasMic()) return say(host.strings.t("android.status.noPermission"), error = true)
        session++
        infer.dropPending()
        infer.prepare(allowsRemote)
        if (!recorder.start(ime, prefs)) {
            setMode(Mode.IDLE)
            return say(host.strings.t("notice.noMicrophone"), error = true)
        }
        levelCount = 0
        audioLevel = 0f
        chunks.reset()
        if (!infer.loading) clearNotice()
        setMode(Mode.RECORDING)
        // A server gets the whole recording, and so does a model that is set to one shot.
        val remote = allowsRemote && prefs.route(prefs.language).online != null
        main.removeCallbacks(slice)
        main.removeCallbacks(endRecording) // left over from a recording that was cancelled
        if (!prefs.oneShot && !remote) main.postDelayed(slice, 500)
    }

    /** Nothing of this dictation is typed, whether it is still recorded, transcribed or cleaned up. */
    fun cancel() {
        end()
    }

    /** Like Repeat on the desktop: the same text, without running the model again. */
    fun typeAgain() {
        if (host.sensitive) return
        if (lastTyped.isEmpty()) return say(host.strings.t("android.status.nothingToRepeat"))
        host.write(lastTyped, null)
    }

    /** The display has two short lines, and the last words say best where the dictation is. */
    private fun newest(text: String) = if (text.length <= 34) text else "…" + text.takeLast(34).substringAfter(' ')

    /**
     * Keeps listening for the shared stop delay, so the last word is not cut. Pressing again ends it now.
     * A short delay also ends once the speaker has clearly finished, as on the desktop. Someone who
     * chose a longer one wants the time.
     */
    fun finishRecording() {
        val waiting = main.hasCallbacks(endRecording)
        main.removeCallbacks(endRecording)
        val grace = prefs.stopGraceMs
        stopAt = SystemClock.uptimeMillis() + if (waiting) 0 else grace
        stopWhenQuiet = grace <= SYLLABLE_GRACE_MS
        endRecording.run()
    }

    private var stopAt = 0L
    private var stopWhenQuiet = false
    private val endRecording = object : Runnable {
        override fun run() {
            if (mode != Mode.RECORDING) return
            val left = stopAt - SystemClock.uptimeMillis()
            if (left <= 0 || stopWhenQuiet && recorder.speechHasEnded()) endRecording()
            else main.postDelayed(this, if (stopWhenQuiet) minOf(left, 40L) else left)
        }
    }

    private fun endRecording() {
        val pcm = recorder.stop()
        if (!chunks.started && pcm.size < Recorder.RATE / 3) {
            setMode(Mode.IDLE)
            return warn(host.strings.t("notice.recordingShort"))
        }
        transcribingSession = session
        // The last slice was news while talking; now the display says what is happening.
        if (chunks.started && noticeLevel == Level.INFO && !infer.loading) clearNotice()
        setMode(Mode.TRANSCRIBING)
        val current = session
        val language = prefs.language
        chunks.finish(pcm) { rest, start ->
            setMode(Mode.TRANSCRIBING)
            if (rest.isEmpty()) onTranscript(current, "")
            else infer.transcribe(current, rest, language, allowsRemote, start)
        }
    }

    override fun onTranscript(session: Int, text: String) {
        if (chunks.accept(session, text)) return
        if (session != this.session || host.sensitive || !ime.isInputViewShown) return
        val heard = chunks.complete(text)
        if (prefs.cleanup.optBoolean("enabled") && heard.isNotBlank()) setMode(Mode.CLEANING)
        Cleanup.run(prefs, host.strings, heard) { cleaned, problem ->
            if (session != this.session || host.sensitive || !ime.isInputViewShown) return@run
            // The voice-only keyboard leaves after typing. With a problem to read, it stays.
            type(cleaned, if (problem == null) session else null)
            if (problem != null) say(problem, error = true)
        }
    }

    private fun type(text: String, session: Int?) {
        setMode(Mode.IDLE)
        var out = Native.transform(text, prefs.removePunctuation, prefs.lowercase, prefs.capitalizeI)
        if (host.capitals) out = out.uppercase()
        if (out.isBlank()) return warn(host.strings.t("notice.noSpeech"))
        // Before typing, so that a text the field refused can still be typed again.
        lastTyped = out
        host.render()
        host.write(out, session)
    }

    override fun onTranscriptFailed(session: Int, error: String) {
        if (chunks.accept(session, null)) return
        if (session != this.session) return
        setMode(Mode.IDLE)
        if (error != "stuck") say(host.strings.dictationError(error), error = true) // onStuck already explained it
    }

    override fun onRemoteStatus(fallingBack: Boolean) {
        say(host.strings.t(if (fallingBack) "android.status.localFallback" else "android.status.remote"))
    }

    override fun onGpuFallback() = say(host.strings.t("android.status.gpuFallback"))

    private fun lifecycle(state: String) =
        host.strings.t("notice.speech.$state", "language" to host.strings.languageName(prefs.language))

    private val announceLoading = Runnable {
        if (infer.loading) notify(Level.INFO, lifecycle("loading"), null)
    }

    override fun onModelLoading() {
        // Show that recording started first; a quick load goes straight to "ready".
        main.removeCallbacks(announceLoading)
        main.postDelayed(announceLoading, 1000)
    }

    /** The model is in memory: the talk key has a green dot. */
    val loaded get() = infer.loaded

    override fun onModelReady(loadMs: Long) {
        notify(Level.INFO, lifecycle("ready"), 2000)
        host.renderStatus()
    }

    override fun onModelUnloaded() {
        notify(Level.INFO, lifecycle("unloaded"), 2000)
        host.renderStatus()
    }

    override fun onModelFailed(error: String) {
        say(host.strings.dictationError(error), error = true)
        host.renderStatus()
    }

    override fun onCountdown(phase: Int, secondsLeft: Int?) {
        if (noticeLevel == Level.WARNING) clearNotice()
        if (secondsLeft != null) notify(Level.WARNING, host.strings.t(
            if (phase == 0) "notice.modelStuckCountdown" else "notice.workerStuckCountdown", "seconds" to secondsLeft), null)
    }

    override fun onStuck(phase: Int, seconds: Int) {
        if (mode == Mode.TRANSCRIBING) setMode(Mode.IDLE)
        say(host.strings.t(if (phase == 0) "notice.modelStuckStopped" else "notice.workerStuckStopped", "seconds" to seconds), error = true, ms = 9000)
    }

    // ---- What it says ------------------------------------------------------

    var idleSince = 0L
        private set

    private fun setMode(next: Mode) {
        if (next == Mode.IDLE && mode != Mode.IDLE) idleSince = SystemClock.uptimeMillis()
        mode = next
        // Talking is not touching: without this the phone locks in the middle of a dictation.
        // While recording, Recorder also renews the screen timeout.
        ime.window?.window?.run {
            if (next == Mode.IDLE) clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        host.render()
    }

    /** The user has read what it says. */
    fun dismiss() = clearNotice()

    private fun clearNotice() {
        main.removeCallbacks(expireNotice)
        notice = null
        noticeLevel = Level.INFO
        host.renderStatus()
    }

    fun notify(level: Level, text: String, ms: Long?) {
        if (notice != null && noticeLevel > level) return
        main.removeCallbacks(expireNotice)
        notice = text
        noticeLevel = level
        if (ms != null) main.postDelayed(expireNotice, ms)
        host.renderStatus()
    }

    fun say(text: String, error: Boolean = false, ms: Long = 7000) =
        notify(if (error) Level.ERROR else Level.INFO, text, if (error) ms else 2000)

    /** For what did not work but is no fault of the app. Long enough to read. */
    private fun warn(text: String) = notify(Level.WARNING, text, 5000)

    /** The state in words, or the notice that replaces it for a while. */
    val status get() = when {
        host.sensitive -> host.strings.t("android.status.privateField")
        notice != null -> notice.orEmpty()
        mode == Mode.RECORDING -> host.strings.t("android.status.recording")
        mode == Mode.TRANSCRIBING -> host.strings.t("overlay.transcribing").removePrefix("🎙").trim()
        mode == Mode.CLEANING -> host.strings.t("overlay.cleaning")
        else -> host.strings.t("android.status.idle")
    }

    private fun pushLevel(level: Float) {
        if (mode != Mode.RECORDING) return
        audioLevel = level
        levelCount++
        if (levelCount % 2 == 0) renderWave()
    }

    fun renderWave() = host.renderWave(if (mode == Mode.RECORDING) audioLevel else 0f, live = mode != Mode.IDLE)
}
