package ai.smalltalk.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.speech.RecognitionService
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import java.util.Locale

/**
 * Dictation for apps that use SpeechRecognizer. A pause after speech ends the recording.
 * Android only gives a recognizer the microphone while it is the phone's default one;
 * otherwise the framework reports ERROR_INSUFFICIENT_PERMISSIONS to the app.
 */
class DictationRecognitionService : RecognitionService(), InferClient.Listener {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var prefs: Prefs
    private lateinit var infer: InferClient
    private val strings by lazy { Strings(this) }
    private val recorder = Recorder { level -> main.post { onLevel(level) } }
    private var client: Callback? = null
    private var recording = false
    private var session = 0
    private var language = "en"
    private var startedAt = 0L
    private var lastSpeechAt = 0L
    private var loudFrames = 0
    private var heardSpeech = false
    private var floor = 1f
    private var pauseMs = 1500L

    override fun onCreate() {
        super.onCreate()
        prefs = Prefs(this)
        infer = InferClient(this, prefs, this, TestInferService::class.java)
    }

    override fun onStartListening(intent: Intent, listener: Callback) {
        reset()
        language = intent.getStringExtra(RecognizerIntent.EXTRA_LANGUAGE)
            ?.let { Locale.forLanguageTag(it.replace('_', '-')).language }?.takeIf { it in Catalog.languages } ?: prefs.language
        client = listener
        if (!infer.canTranscribe(allowRemote = true, language = language)) return fail(SpeechRecognizer.ERROR_CLIENT)
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED)
            return fail(SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS)
        if (!recorder.start(this, prefs)) return fail(SpeechRecognizer.ERROR_AUDIO)
        pauseMs = intent.getLongExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS, 1500L)
            .coerceIn(500L, 10_000L)
        recording = true
        startedAt = SystemClock.elapsedRealtime()
        infer.prepare(allowRemote = true, language = language)
        runCatching { listener.readyForSpeech(Bundle()) }
    }

    override fun onStopListening(listener: Callback) {
        if (recording) finish()
    }

    override fun onCancel(listener: Callback) = reset()

    private fun onLevel(level: Float) {
        if (!recording) return
        val now = SystemClock.elapsedRealtime()
        runCatching { client?.rmsChanged(level * 12 - 2) }
        // Follow the room's noise floor: drop to it at once, rise slowly.
        floor = minOf(level, floor + 0.0005f)
        if (level > maxOf(0.2f, floor + 0.15f)) {
            if (++loudFrames >= 4) {
                lastSpeechAt = now
                if (!heardSpeech) {
                    heardSpeech = true
                    runCatching { client?.beginningOfSpeech() }
                }
            }
        } else loudFrames = 0
        when {
            heardSpeech && now - lastSpeechAt > pauseMs -> finish()
            !heardSpeech && now - startedAt > 8_000 -> fail(SpeechRecognizer.ERROR_SPEECH_TIMEOUT)
            now - startedAt > 120_000 -> finish()
        }
    }

    private fun finish() {
        recording = false
        val pcm = recorder.stop()
        runCatching { client?.endOfSpeech() }
        if (pcm.size < Recorder.RATE / 3) return fail(SpeechRecognizer.ERROR_NO_MATCH)
        infer.transcribe(session, pcm, language, allowRemote = true)
    }

    private fun fail(code: Int) {
        val listener = client
        reset()
        runCatching { listener?.error(code) }
    }

    private fun reset() {
        session++
        recording = false
        recorder.cancel()
        infer.dropPending()
        client = null
        heardSpeech = false
        loudFrames = 0
        floor = 1f
    }

    override fun onTranscript(session: Int, text: String) {
        if (session != this.session) return
        Cleanup.run(prefs, strings, text) { cleaned, _ -> if (session == this.session) deliver(cleaned) }
    }

    private fun deliver(text: String) {
        val output = Native.transform(text, prefs.removePunctuation, prefs.lowercase, prefs.capitalizeI)
        if (output.isBlank()) return fail(SpeechRecognizer.ERROR_NO_MATCH)
        val listener = client
        reset()
        runCatching {
            listener?.results(Bundle().apply {
                putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(output))
                putFloatArray(SpeechRecognizer.CONFIDENCE_SCORES, floatArrayOf(1f))
            })
        }
    }

    override fun onTranscriptFailed(session: Int, error: String) {
        if (session == this.session) fail(SpeechRecognizer.ERROR_CLIENT)
    }

    override fun onModelFailed(error: String) {
        if (client != null) fail(SpeechRecognizer.ERROR_CLIENT)
    }

    override fun onModelLoading() {}
    override fun onModelReady(loadMs: Long) {}
    override fun onModelUnloaded() {}
    override fun onCountdown(phase: Int, secondsLeft: Int?) {}
    override fun onStuck(phase: Int, seconds: Int) {}

    override fun onDestroy() {
        reset()
        infer.unload()
        super.onDestroy()
    }
}
