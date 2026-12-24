package ai.smalltalk.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.SystemClock
import android.provider.Settings
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.Toast
import org.json.JSONObject

/**
 * Turns the subtitles on and off from the app's own process. They run in a process of their own
 * (see the manifest), which tells this one when they change.
 */
object Subtitles {
    const val OFF = "off"
    const val ON = "on"

    /** Told to stop, though the process may need a moment to go. */
    private var ended = false

    /** The process may have ended on its own, and this one may have started after it. */
    fun state(context: Context) = if (alive(context) && !ended) ON else OFF

    private fun alive(context: Context) =
        (context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).runningAppProcesses.orEmpty()
            .any { it.processName.endsWith(":subtitles") }

    /** A start sent to a process that is about to go would be lost with it. */
    fun start(context: Context, consent: Intent?) {
        if (ended && alive(context)) {
            Handler(Looper.getMainLooper()).postDelayed({ start(context, consent) }, 100)
            return
        }
        ended = false
        context.startForegroundService(intent(context, "start").putExtra("consent", consent))
    }

    /** Hears from the service: the new state, or that the subtitles were moved. */
    private val news = Messenger(Handler(Looper.getMainLooper()) {
        if (it.data.getString("state") == OFF) ended = true
        Native.bring("changed", "", "", 2)
        true
    })

    fun intent(context: Context, action: String) = Intent(context, SubtitlesService::class.java).setAction(action).putExtra("news", news)

    /** Settings asks this: {"on"} or nothing, to only hear the state. */
    fun ask(context: Context, screen: Activity?, body: JSONObject): JSONObject {
        var state = state(context)
        if (body.has("on")) {
            if (!body.getBoolean("on")) {
                tell(context, "stop")
                ended = true
                state = OFF
            } else if (state == OFF) (screen ?: context).startActivity(SubtitlesActivity.intent(context))
        }
        return JSONObject().put("state", state)
    }

    fun changed(context: Context) = tell(context, "configure")

    fun tell(context: Context, action: String) {
        if (state(context) != OFF) runCatching { context.startService(intent(context, action)) }
    }
}

/** Asks for what is still missing, then starts the subtitles. Has no window of its own. */
class SubtitlesActivity : Activity() {
    private val strings by lazy { Strings(this) }
    private var microphone = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState != null) return
        val plan = runCatching { Native.ask("subtitles").getJSONObject("ok") }
        plan.onFailure {
            say(it.message.orEmpty())
            startActivity(Intent(this, SetupActivity::class.java))
            return finish()
        }
        microphone = plan.getOrThrow().getBoolean("microphone")
        if (!Settings.canDrawOverlays(this)) {
            say(strings.t("android.subtitles.allowScreen"))
            startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.fromParts("package", packageName, null)))
            return finish()
        }
        val missing = listOfNotNull(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS.takeIf { Build.VERSION.SDK_INT >= 33 })
            .filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) askForSound() else requestPermissions(missing.toTypedArray(), 1)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        // The notification is only a convenience; the sound is not.
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) return askForSound()
        say(strings.t("android.subtitles.allowSound"))
        finish()
    }

    @Suppress("DEPRECATION")
    private fun askForSound() {
        if (microphone) return start(null)
        val projections = getSystemService(MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        // The whole phone, so Android does not ask which app. Only the sound is taken.
        startActivityForResult(if (Build.VERSION.SDK_INT >= 34) projections.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
            else projections.createScreenCaptureIntent(), 2)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode == RESULT_OK && data != null) start(data) else finish()
    }

    private fun start(consent: Intent?) {
        Subtitles.start(applicationContext, consent)
        finish()
    }

    private fun say(text: String) = Toast.makeText(applicationContext, text, Toast.LENGTH_LONG).show()

    companion object {
        fun intent(context: Context): Intent = Intent(context, SubtitlesActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
}

/** The switch in the quick settings. */
class SubtitlesTile : TileService() {
    override fun onStartListening() = show(Subtitles.state(this) != Subtitles.OFF)

    private fun show(on: Boolean) {
        qsTile?.apply {
            state = if (on) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            updateTile()
        }
    }

    @Suppress("DEPRECATION")
    @SuppressLint("StartActivityAndCollapseDeprecated")
    override fun onClick() {
        if (Subtitles.state(this) != Subtitles.OFF) {
            Subtitles.tell(this, "stop")
            return show(false)
        }
        val open = SubtitlesActivity.intent(this)
        if (Build.VERSION.SDK_INT >= 34) startActivityAndCollapse(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE))
        else startActivityAndCollapse(open)
    }
}

/**
 * Listens, runs the model and shows the text. What to transcribe and which words are settled is
 * the shared engine's work (src/subtitles/live.rs); this only brings it the sound.
 */
class SubtitlesService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private val strings by lazy { Strings(this) }
    private var news: Messenger? = null
    private var window: SubtitlesWindow? = null
    private var projection: MediaProjection? = null
    @Volatile private var plan = JSONObject()
    @Volatile private var running = false

    override fun onBind(intent: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        Native.logTo(Log.file(this).path)
        (getSystemService(NOTIFICATION_SERVICE) as NotificationManager).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.subtitles), NotificationManager.IMPORTANCE_LOW))
    }

    @Suppress("DEPRECATION")
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        intent?.getParcelableExtra<Messenger>("news")?.let { news = it }
        when (intent?.action) {
            "start" -> if (!running) begin(intent.getParcelableExtra("consent"))
            "stop" -> stop()
            "configure" -> if (running) runCatching { read() }.onFailure { fail(it.message.orEmpty()) }
        }
        // Stopped before it began, for example from an old notification.
        if (!running) stop()
        return START_NOT_STICKY
    }

    private fun read() {
        val next = Native.ask("subtitles").getJSONObject("ok")
        // Hearing other apps needs Android's question, so another source is a new start.
        if (plan.length() > 0 && next.getBoolean("microphone") != plan.getBoolean("microphone")) {
            stop()
            return startActivity(SubtitlesActivity.intent(this))
        }
        plan = next
        window?.look(next)
    }

    private fun begin(consent: Intent?) {
        val type = if (consent == null) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        if (Build.VERSION.SDK_INT >= 30 || consent != null) startForeground(NOTICE, notification(), type) else startForeground(NOTICE, notification())
        try {
            read()
            val record = record(consent)
            window = SubtitlesWindow(this, strings, ::moved, ::lock).also {
                it.look(plan)
                it.status(strings.t("subtitles.loading"))
            }
            running = true
            kotlin.concurrent.thread(name = "subtitles") {
                Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
                runCatching { listen(record) }.onFailure { problem -> main.post { fail(problem.message.orEmpty()) } }
            }
            tell(Subtitles.ON)
        } catch (problem: Exception) {
            Log.add(this, "Subtitles did not start: ${problem.javaClass.simpleName}")
            fail(if (problem is IllegalStateException) problem.message.orEmpty() else strings.t("android.subtitles.noSound"))
        }
    }

    @SuppressLint("MissingPermission") // SubtitlesActivity asked for it.
    private fun record(consent: Intent?): AudioRecord {
        val format = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(Recorder.RATE)
            .setChannelMask(AudioFormat.CHANNEL_IN_MONO).build()
        // Holds what plays while the model works.
        val builder = AudioRecord.Builder().setAudioFormat(format).setBufferSizeInBytes(Recorder.RATE * 2 * BUFFER_SECONDS)
        if (consent == null) builder.setAudioSource(MediaRecorder.AudioSource.VOICE_RECOGNITION)
        else {
            val allowed = (getSystemService(MEDIA_PROJECTION_SERVICE) as MediaProjectionManager).getMediaProjection(Activity.RESULT_OK, consent)!!
            projection = allowed
            allowed.registerCallback(object : MediaProjection.Callback() {
                override fun onStop() = if (running) fail(strings.t("android.subtitles.ended")) else Unit
            }, main)
            builder.setAudioPlaybackCaptureConfig(AudioPlaybackCaptureConfiguration.Builder(allowed)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA).addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN).excludeUid(Process.myUid()).build())
        }
        return builder.build().also { it.startRecording() }
    }

    /** One thread does everything, asleep between packets. The model is loaded only while somebody talks. */
    private fun listen(record: AudioRecord) {
        var loaded: String? = null
        var active = SystemClock.elapsedRealtime()
        var failures = 0
        var warned = false
        // Sound heard and time worked, for the log: whether this phone keeps up.
        var heard = 0L
        var worked = 0L
        fun load() {
            val now = plan
            val key = listOf("path", "gpu", "language", "threads").joinToString("|") { now.optString(it) }
            if (loaded == key) return
            val started = SystemClock.elapsedRealtime()
            val problem = Native.load(applicationInfo.nativeLibraryDir, now.getString("path"), now.text("language").ifEmpty { "auto" },
                now.getBoolean("gpu"), now.getBoolean("parakeet"), now.getInt("threads"))
            Log.add(this, "Subtitles model: ${problem ?: "loaded in ${SystemClock.elapsedRealtime() - started} ms"}")
            check(problem == null) { strings.t("subtitles.model_failed") }
            loaded = key
        }
        try {
            load()
            main.post { if (plan.getBoolean("locked")) window?.status(strings.t("subtitles.listening"), 2) else window?.status(strings.t("android.subtitles.move"), 5) }
            val packet = ShortArray(PACKET)
            while (running) {
                var count = record.read(packet, 0, PACKET, AudioRecord.READ_BLOCKING)
                var talking = false
                while (count > 0) {
                    heard += count * 1000L / Recorder.RATE
                    talking = Native.subtitlesHear(packet, count)
                    // Whatever waited during a pass goes in before the next one.
                    count = record.read(packet, 0, PACKET, AudioRecord.READ_NON_BLOCKING)
                }
                check(count >= 0) { strings.t("android.subtitles.noSound") }
                val now = SystemClock.elapsedRealtime()
                if (talking) {
                    active = now
                    load()
                } else if (loaded != null && now - active > plan.getInt("idle_seconds") * 1000L) {
                    Native.unload()
                    loaded = null
                }
                val answer = Native.subtitlesText()
                worked += SystemClock.elapsedRealtime() - now
                if (heard >= 20_000) {
                    if (worked > 500) Log.add(this, "Subtitles: worked ${worked * 100 / heard}% of the last ${heard / 1000} s")
                    heard = 0
                    worked = 0
                }
                val text = answer ?: continue
                if (text.startsWith('\u0002')) {
                    Log.add(this, "Subtitles: ${text.substring(1)}")
                    check(++failures < 3) { strings.t("subtitles.model_failed") }
                    continue
                }
                failures = 0
                val settled = text.substringBefore('\u0001')
                val unsure = text.substringAfter('\u0001')
                main.post { window?.show(settled, unsure) }
                if (!warned && Native.subtitlesBehind()) {
                    warned = true
                    main.post { say(strings.t("subtitles.slow")) }
                }
            }
        } finally {
            record.release()
        }
    }

    private fun lock() {
        if (!running) return
        say(strings.t("android.subtitles.locked"))
        save(JSONObject().put("locked", true)) { read() }
    }
    private fun moved(place: JSONObject) = save(place) {}

    /** The settings file is the only place this is kept. */
    private fun save(values: JSONObject, then: () -> Unit) = Opener.background.execute {
        val changes = JSONObject()
        for (name in values.keys()) changes.put("subtitles.$name", values.get(name))
        val saved = runCatching { Native.ask("set", changes) }
        main.post {
            saved.onSuccess { if (running) runCatching(then) }.onFailure { say(it.message.orEmpty()) }
            tell(null)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        window?.place()
    }

    private fun tell(state: String?) {
        val message = Message.obtain().apply { data = Bundle().apply { putString("state", state) } }
        runCatching { news?.send(message) }
    }

    private fun say(text: String) = Toast.makeText(applicationContext, text, Toast.LENGTH_LONG).show()

    private fun fail(problem: String) {
        if (problem.isNotEmpty()) say(problem)
        // The message is shown by this process, so it stays for a moment.
        stop(wait = 3_000)
    }

    private var stopping = false
    private fun stop(wait: Long = 0) {
        if (stopping) return
        stopping = true
        running = false
        window?.close()
        window = null
        projection?.stop()
        tell(Subtitles.OFF)
        stopForeground(STOP_FOREGROUND_REMOVE)
        main.postDelayed({
            stopSelf()
            // Also ends a model that hangs, and gives its memory back now.
            Process.killProcess(Process.myPid())
        }, maxOf(wait, 150))
    }

    private fun notification(): Notification {
        fun action(name: String, icon: Int, label: String) = Notification.Action.Builder(Icon.createWithResource(this, icon), label,
            PendingIntent.getService(this, name.hashCode(), Intent(this, SubtitlesService::class.java).setAction(name), PendingIntent.FLAG_IMMUTABLE)).build()
        return Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.key_subtitles).setOngoing(true)
            .setContentTitle(getString(R.string.subtitles)).setContentText("SmallTalkAI")
            .setContentIntent(PendingIntent.getActivity(this, 0, Intent(this, SetupActivity::class.java), PendingIntent.FLAG_IMMUTABLE))
            .addAction(action("stop", R.drawable.key_stop, strings.t("android.reader.stop")))
            .build()
    }

    private companion object {
        const val CHANNEL = "subtitles"
        const val NOTICE = 3
        /** The smallest piece the engine takes. */
        const val PACKET = Recorder.RATE / 25
        const val BUFFER_SECONDS = 10
    }
}
