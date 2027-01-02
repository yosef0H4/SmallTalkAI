package ai.smalltalk.android

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.speech.RecognizerIntent
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import java.util.Locale

/** Standard Android speech activity for callers that do not switch input methods: a small window over their app. */
class RecognizeActivity : Activity(), InferClient.Listener {
    private lateinit var prefs: Prefs
    private lateinit var strings: Strings
    private lateinit var infer: InferClient
    private lateinit var voice: VoiceBox
    private lateinit var record: PushButton
    private val recorder = Recorder { level -> runOnUiThread { if (recording) voice.wave.show(level, live = true) } }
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
        val ui = Ui(this, Palette.of(this, prefs), strings)
        voice = VoiceBox(ui)
        voice.setOnClickListener { if (!recording && !ready) startActivity(Intent(this, SetupActivity::class.java).setAction(SetupActivity.MODELS)) }
        say("android.status.idle")
        record = ui.button(strings.t("android.key.talk"), R.drawable.key_record, main = true) { if (recording) transcribe() else requestRecording() }
        val cancel = ui.button(strings.t("android.key.cancel")) { finish() }
        val frame = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            keepScreenOn = true
            layoutDirection = if (strings.arabic) View.LAYOUT_DIRECTION_RTL else View.LAYOUT_DIRECTION_LTR
            background = Bevel(context, ui.palette)
            val edge = context.line * 3
            setPadding(edge, edge, edge, edge)
            addView(TitleBar(ui, "SmallTalkAI").apply {
                icon(getDrawable(R.drawable.smalltalkai)!!)
                button(R.drawable.key_close, strings.t("android.key.cancel")) { finish() }
            }, LinearLayout.LayoutParams(-1, -2))
            addView(voice, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(14), dp(14), dp(14), dp(14)) })
            addView(LinearLayout(context).apply {
                gravity = Gravity.END
                addView(record, LinearLayout.LayoutParams(0, -2, 1f))
                addView(cancel, LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(8) })
            }, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(14), 0, dp(14), dp(12)) })
        }
        setContentView(FrameLayout(this).apply {
            val wide = minOf(dp(420), resources.displayMetrics.widthPixels * 92 / 100)
            addView(frame, FrameLayout.LayoutParams(wide, -2, Gravity.CENTER))
        })
        if (savedInstanceState == null) requestRecording()
    }

    /** The bars stay beside the text: moving while recording, flat and blue while working, gray otherwise. */
    private fun say(key: String, vararg args: Pair<String, Any>, working: Boolean = false) = show(strings.t(key, *args), working)

    private fun show(text: String, working: Boolean = false) {
        voice.status.text = text
        if (!recording) voice.wave.show(0f, live = working)
    }

    private fun requestedLanguage(): String =
        intent.getStringExtra(RecognizerIntent.EXTRA_LANGUAGE)
            ?.let { Locale.forLanguageTag(it).language }?.takeIf { it in Prefs.known }
            ?: prefs.language

    private val ready get() = infer.canTranscribe(allowRemote = true, language = requestedLanguage())

    private fun requestRecording() {
        if (!ready) {
            say("android.status.noModel")
            return
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            return
        }
        if (!recorder.start(this, prefs)) {
            say("notice.noMicrophone")
            return
        }
        infer.prepare(allowRemote = true, language = requestedLanguage())
        recording = true
        say("android.status.listening")
        record.text = strings.t("android.key.finish")
    }

    private fun transcribe() {
        recording = false
        record.isEnabled = false
        record.text = strings.t("android.key.talk")
        val pcm = recorder.stop()
        say("android.status.working", working = true)
        infer.transcribe(++session, pcm, requestedLanguage(), allowRemote = true)
    }

    @Deprecated("Android permission callback")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != 1) return
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) requestRecording()
        else say("android.status.noPermission")
    }

    override fun onTranscript(session: Int, text: String) {
        if (session != this.session || isFinishing) return
        if (prefs.cleanup.optBoolean("enabled")) say("overlay.cleaning", working = true)
        Cleanup.run(prefs, strings, text) { cleaned, _ -> if (session == this.session && !isFinishing) deliver(cleaned) }
    }

    private fun deliver(text: String) {
        val output = Native.transform(text, prefs.removePunctuation, prefs.lowercase, prefs.capitalizeI)
        if (output.isBlank()) {
            say("notice.noSpeech")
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
        if (error != "stuck") show(strings.dictationError(error))
        record.isEnabled = true
    }

    override fun onModelFailed(error: String) = onTranscriptFailed(session, error)
    override fun onModelLoading() {}
    override fun onModelReady(loadMs: Long) {}
    override fun onModelUnloaded() {}
    override fun onCountdown(phase: Int, secondsLeft: Int?) {}
    override fun onStuck(phase: Int, seconds: Int) {
        say("notice.workerStuckStopped", "seconds" to seconds)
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
