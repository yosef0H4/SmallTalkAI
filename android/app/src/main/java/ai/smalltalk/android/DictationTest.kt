package ai.smalltalk.android

import android.content.Context
import java.io.File
import java.util.concurrent.SynchronousQueue
import java.util.concurrent.TimeUnit

/** One recording or file that Settings wants as text, away from the keyboard. Called from Settings' own threads. */
class DictationTest(private val context: Context, only: String? = null, private val onProgress: (Int) -> Unit = {}) {
    private val prefs = Prefs(context)
    private val strings = Strings(context)
    private val answer = SynchronousQueue<Pair<String?, String>>()
    @Volatile var level = 0f
        private set
    private val recorder = Recorder { level = it }
    private fun offer(text: String?, error: String = "") = Opener.background.execute { answer.offer(text to error, 5, TimeUnit.SECONDS) }
    private val client = onMain {
        InferClient(context, prefs, object : InferClient.Listener {
            override fun onProgress(percent: Int) = this@DictationTest.onProgress(percent)
            override fun onModelLoading() {}
            override fun onModelReady(loadMs: Long) {
                loaded = System.nanoTime()
            }
            override fun onModelUnloaded() {}
            override fun onModelFailed(error: String) = offer(null, strings.dictationError(error))
            override fun onTranscript(session: Int, text: String) = offer(text)
            override fun onTranscriptFailed(session: Int, error: String) = offer(null, strings.dictationError(error))
            override fun onCountdown(phase: Int, secondsLeft: Int?) {}
            override fun onStuck(phase: Int, seconds: Int) = offer(null, strings.t(
                if (phase == 0) "notice.modelStuckStopped" else "notice.workerStuckStopped", "seconds" to seconds))
        }, TestInferService::class.java, cpuFallback = only == null, only = only)
    }
    @Volatile private var loaded = 0L

    fun record() {
        check(recorder.start(context, prefs)) { strings.t("notice.noMicrophone") }
        onMain { client.prepare(allowRemote = true) }
    }

    fun finish(): String {
        val pcm = recorder.stop()
        check(pcm.size >= Recorder.RATE / 3) { strings.t("notice.recordingShort") }
        onMain { client.transcribe(1, pcm, prefs.language) }
        return result()
    }

    /** The text of 16 kHz mono samples, with [timed] as JSON with times, and the seconds it took without loading the model. */
    fun transcribe(sound: File, language: String = prefs.language, timed: Boolean = false): Pair<String, Double> {
        val asked = System.nanoTime()
        onMain { client.transcribeFile(1, sound, sound.length() / 2, language, timed) }
        val text = result()
        return text to (System.nanoTime() - maxOf(asked, loaded)) / 1e9
    }

    private fun result(): String {
        val (text, error) = answer.take()
        close()
        return text ?: error(error)
    }

    /** Ends [transcribe] with an empty error, which nobody has to read. */
    fun cancel() = offer(null)

    fun close() {
        recorder.cancel()
        onMain { client.stopNow() }
    }
}
