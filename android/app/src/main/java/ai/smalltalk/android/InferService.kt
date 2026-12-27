package ai.smalltalk.android

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.SystemClock
import java.io.File
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicInteger

/**
 * The speech worker. It runs in the ":infer" process (see the manifest) and is
 * the only place the model is loaded, so the keyboard can end a hung model by
 * killing this process, exactly like the desktop worker.
 */
open class InferService : Service() {
    companion object {
        const val MSG_HELLO = 1
        const val MSG_LOAD = 2
        const val MSG_LOADED = 3
        const val MSG_TRANSCRIBE = 4
        const val MSG_RESULT = 5
        const val MSG_ERROR = 6
        const val MSG_REMOTE = 7
        const val MSG_PROGRESS = 8

        fun writePcm(file: File, pcm: ShortArray) {
            val bytes = ByteBuffer.allocate(pcm.size * 2).order(ByteOrder.LITTLE_ENDIAN)
            bytes.asShortBuffer().put(pcm)
            file.writeBytes(bytes.array())
        }

    }

    private lateinit var worker: Handler
    private var loadedKey: String? = null
    private val waiting = AtomicInteger()

    private val messenger by lazy {
        Messenger(Handler(Looper.getMainLooper()) { message ->
            val reply = message.replyTo
            val data = Bundle(message.data)
            val what = message.what
            val arg = message.arg1
            if (what == MSG_HELLO) {
                send(reply, MSG_HELLO, Process.myPid())
            } else {
                waiting.incrementAndGet()
                worker.post {
                    waiting.decrementAndGet()
                    work(what, arg, data, reply)
                }
            }
            true
        })
    }

    override fun onCreate() {
        super.onCreate()
        Log.add(this, "Worker started")
        Native.logTo(Log.file(this).path)
        val thread = HandlerThread("smalltalkai-infer", Process.THREAD_PRIORITY_URGENT_AUDIO)
        thread.start()
        worker = Handler(thread.looper)
    }

    override fun onBind(intent: Intent): IBinder = messenger.binder

    override fun onUnbind(intent: Intent): Boolean {
        stopSelf()
        return false
    }

    override fun onDestroy() {
        // Exit the process so the model's memory goes back to the system now.
        Process.killProcess(Process.myPid())
    }

    private fun send(to: Messenger?, what: Int, arg: Int = 0, data: Bundle? = null) {
        val message = Message.obtain(null, what, arg, 0)
        if (data != null) message.data = data
        runCatching { to?.send(message) }
    }

    private fun work(what: Int, session: Int, data: Bundle, reply: Messenger?) {
        when (what) {
            MSG_LOAD -> {
                val model = data.getString("model").orEmpty()
                val gpu = data.getBoolean("gpu")
                val key = "$model|$gpu"
                if (loadedKey == key) {
                    send(reply, MSG_LOADED, 0, Bundle().apply { putLong("ms", 0) })
                    return
                }
                loadedKey = null
                val started = SystemClock.elapsedRealtime()
                Log.add(this, "Loading ${File(model).name} on ${if (gpu) "GPU" else "CPU"} (${File(model).length() shr 20} MB)")
                val error = Native.load(applicationInfo.nativeLibraryDir, model, data.getString("language") ?: "en", gpu,
                    data.getBoolean("parakeet"), 0)
                Log.add(this, if (error == null) "Loaded in ${SystemClock.elapsedRealtime() - started} ms" else "Load failed: $error")
                if (error == null) {
                    loadedKey = key
                    val loaded = SystemClock.elapsedRealtime()
                    send(reply, MSG_LOADED, 0, Bundle().apply { putLong("ms", loaded - started) })
                    // Usually the user is still talking. Real audio goes first, but a started round
                    // cannot be stopped. Only a GPU has programs to prepare, so a processor skips it.
                    var round = 0
                    while (gpu && waiting.get() == 0 && Native.warmUp(round++)) Unit
                    if (round > 0) Log.add(this, "Warmed up in ${SystemClock.elapsedRealtime() - loaded} ms, $round rounds")
                } else {
                    send(reply, MSG_ERROR, -1, Bundle().apply { putString("error", error) })
                }
            }
            MSG_TRANSCRIBE, MSG_REMOTE -> {
                val file = File(data.getString("pcm").orEmpty())
                val started = SystemClock.elapsedRealtime()
                val samples = file.length() / 2
                val language = data.getString("language") ?: "en"
                Log.add(this, "Transcribing ${samples / 16} ms of audio, language $language, " +
                    if (what == MSG_REMOTE) "remote" else loadedKey.orEmpty().substringAfterLast('/').replace("|true", " on GPU").replace("|false", " on CPU"))
                val timed = data.getBoolean("timed")
                val clock = Handler(Looper.getMainLooper())
                if (timed && what == MSG_TRANSCRIBE) object : Runnable {
                    override fun run() {
                        send(reply, MSG_PROGRESS, Native.done())
                        clock.postDelayed(this, 1000)
                    }
                }.let { clock.postDelayed(it, 1000) }
                val text = when {
                    what == MSG_REMOTE -> runCatching {
                        Native.ask("transcribe-online", JSONObject().put("connection", JSONObject(data.getString("connection").orEmpty()))
                            .put("key", data.getString("key")).put("pcm", file.path).put("language", language).put("timed", timed)).getJSONObject("ok")
                            .let { if (timed) it.toString() else it.getString("text") }
                    }.getOrElse {
                        Log.add(this, "The online service failed: ${it.message}")
                        "\u0001remote_failed"
                    }
                    else -> Native.transcribe(file.path, language, data.getBoolean("oneShot"), data.getLong("start"), timed)
                }
                clock.removeCallbacksAndMessages(null)
                if (!data.getBoolean("keep")) file.delete()
                val took = SystemClock.elapsedRealtime() - started
                Log.add(this, if (text.startsWith("\u0001")) "Transcription failed after $took ms: ${text.substring(1)}"
                    else "Transcribed ${text.length} characters in $took ms")
                if (text.startsWith("\u0001")) {
                    send(reply, MSG_ERROR, session, Bundle().apply { putString("error", text.substring(1)) })
                } else {
                    send(reply, MSG_RESULT, session, Bundle().apply {
                        // The times of an hour of speech are too much for a message.
                        if (timed) putString("file", File("${file.path}.json").apply { writeText(text) }.path)
                        else putString("text", text)
                        putLong("ms", SystemClock.elapsedRealtime() - started)
                    })
                }
            }
        }
    }
}

class TestInferService : InferService()
