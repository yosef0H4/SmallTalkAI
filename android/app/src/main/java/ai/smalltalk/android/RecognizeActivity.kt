package ai.smalltalk.android

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.speech.RecognizerIntent
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import java.util.Locale

/** Standard Android speech activity for callers that do not switch input methods. */
class RecognizeActivity : Activity(), InferClient.Listener {
    private lateinit var prefs: Prefs
    private lateinit var strings: Strings
    private lateinit var infer: InferClient
    private lateinit var status: TextView
    private lateinit var record: Button
    private val recorder = Recorder {}
    private var recording = false
    private var session = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (intent.action != RecognizerIntent.ACTION_RECOGNIZE_SPEECH) {
            finish()
            return
        }
        prefs = Prefs(this)
        strings = Strings(this)
        infer = InferClient(this, prefs, this, TestInferService::class.java)
        val spacing = (20 * resources.displayMetrics.density).toInt()
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            keepScreenOn = true
            setPadding(spacing, spacing * 2, spacing, spacing)
        }
        status = TextView(this).apply { text = strings.t("android.status.idle") }
        record = Button(this).apply {
            text = strings.t("android.key.talk")
            setOnClickListener { if (recording) transcribe() else requestRecording() }
        }
        content.addView(status)
        content.addView(record)
        content.addView(Button(this).apply {
            text = strings.t("android.key.cancel")
            setOnClickListener { finish() }
        })
        setContentView(content)
        if (savedInstanceState == null) requestRecording()
    }

    private fun requestedLanguage(): String =
        intent.getStringExtra(RecognizerIntent.EXTRA_LANGUAGE)
            ?.let { Locale.forLanguageTag(it).language }?.takeIf { it in Catalog.languages }
            ?: prefs.language

    private fun requestRecording() {
        if (!infer.canTranscribe(allowRemote = true, language = requestedLanguage())) {
            status.text = strings.t("android.status.noModel")
            return
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            return
        }
        if (!recorder.start(this, prefs)) {
            status.text = strings.t("android.status.noPermission")
            return
        }
        infer.prepare(allowRemote = true, language = requestedLanguage())
        recording = true
        status.text = strings.t("android.status.listening")
        record.text = strings.t("android.key.finish")
    }

    private fun transcribe() {
        recording = false
        record.isEnabled = false
        record.text = strings.t("android.key.talk")
        val pcm = recorder.stop()
        status.text = strings.t("android.status.working")
        infer.transcribe(++session, pcm, requestedLanguage(), allowRemote = true)
    }

    @Deprecated("Android permission callback")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 1 && grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) requestRecording()
    }

    override fun onTranscript(session: Int, text: String) {
        if (session != this.session || isFinishing) return
        if (prefs.cleanup.optBoolean("enabled")) status.text = strings.t("overlay.cleaning")
        Cleanup.run(prefs, strings, text) { cleaned, _ -> if (session == this.session && !isFinishing) deliver(cleaned) }
    }

    private fun deliver(text: String) {
        val output = Native.transform(text, prefs.removePunctuation, prefs.lowercase, prefs.capitalizeI)
        if (output.isBlank()) {
            status.text = strings.t("notice.noSpeech")
            record.isEnabled = true
            return
        }
        val result = Intent().putStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS, arrayListOf(output))
        @Suppress("DEPRECATION")
        val receiver = intent.getParcelableExtra<PendingIntent>(RecognizerIntent.EXTRA_RESULTS_PENDINGINTENT)
        if (receiver != null) {
            @Suppress("DEPRECATION")
            intent.getBundleExtra(RecognizerIntent.EXTRA_RESULTS_PENDINGINTENT_BUNDLE)?.let(result::putExtras)
            result.putStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS, arrayListOf(output))
            runCatching { receiver.send(this, RESULT_OK, result) }
        } else {
            setResult(RESULT_OK, result)
        }
        finish()
    }

    override fun onTranscriptFailed(session: Int, error: String) {
        if (session != this.session) return
        if (error != "stuck") status.text = strings.dictationError(error)
        record.isEnabled = true
    }

    override fun onModelFailed(error: String) = onTranscriptFailed(session, error)
    override fun onModelLoading() {}
    override fun onModelReady(loadMs: Long) {}
    override fun onModelUnloaded() {}
    override fun onCountdown(phase: Int, secondsLeft: Int?) {}
    override fun onStuck(phase: Int, seconds: Int) {
        status.text = strings.t("notice.workerStuckStopped", "seconds" to seconds)
        record.isEnabled = true
    }

    override fun onStop() {
        if (::infer.isInitialized && (recording || !record.isEnabled)) finish()
        super.onStop()
    }

    override fun onDestroy() {
        session++
        recorder.cancel()
        if (::infer.isInitialized) {
            infer.dropPending()
            infer.unload()
        }
        super.onDestroy()
    }
}
