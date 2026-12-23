package ai.smalltalk.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import java.io.File

/**
 * Makes an audio file while the user does something else. Its notification shows the
 * progress and, when it is done, opens or shares the file. It lives only during the work.
 */
class AudioService : Service() {
    private class Job(val text: String, val name: String, val share: Boolean, val done: (Result<String>) -> Unit)

    private lateinit var strings: Strings
    private val notices by lazy { getSystemService(NOTIFICATION_SERVICE) as NotificationManager }
    private val awake by lazy { (getSystemService(POWER_SERVICE) as PowerManager).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "smalltalkai:audio") }

    override fun onBind(intent: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        strings = Strings(this)
        notices.createNotificationChannel(NotificationChannel(CHANNEL, strings.t("reader.save_audio"), NotificationManager.IMPORTANCE_LOW))
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startForeground(PROGRESS, working(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        if (intent?.action == CANCEL) cancelled = true
        val job = waiting
        waiting = null
        if (job != null) {
            awake.acquire(60 * 60 * 1000L)
            Opener.background.execute {
                val result = runCatching { make(job) }
                main.post { finish(job, result) }
            }
        } else if (!busy) stop()
        return START_NOT_STICKY
    }

    /** Android ended the allowed background time. */
    override fun onTimeout(startId: Int, type: Int) {
        cancelled = true
        stop()
    }

    private fun make(job: Job): Pair<Uri, String> {
        val sound = File.createTempFile("speech-", ".m4a", cacheDir)
        try {
            Speaker.record(this, job.text, sound, { !cancelled }) { part, parts ->
                done = part
                total = parts
                notices.notify(PROGRESS, working())
            }
            if (!job.share) return ShareProvider.download(this, job.name) { to -> sound.inputStream().use { it.copyTo(to) } }
            // The cache keeps it only until something else is shared.
            return ShareProvider.prepare(this, job.name) { check(sound.renameTo(it)) } to job.name
        } finally {
            sound.delete()
        }
    }

    private fun finish(job: Job, result: Result<Pair<Uri, String>>) {
        busy = false
        stop()
        result.onSuccess { (file, name) ->
            // On screen, the page shows it; elsewhere the notification does.
            if (SetupActivity.visible) {
                if (job.share) startActivity(share(file).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            } else notices.notify(READY, ready(file, name))
        }.onFailure {
            Log.add(this, "Making audio failed: ${it.message}")
            if (!SetupActivity.visible && !cancelled) notices.notify(READY, builder().setContentTitle(strings.t("reading.failed"))
                .setContentText(it.message).setAutoCancel(true).setContentIntent(page()).build())
        }
        job.done(if (cancelled) Result.success("") else result.map { it.second })
    }

    private fun stop() {
        if (awake.isHeld) awake.release()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun builder() = Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.key_record)

    private fun page() = PendingIntent.getActivity(this, 0, Intent(this, SetupActivity::class.java).setAction(SetupActivity.READER), PendingIntent.FLAG_IMMUTABLE)

    private fun working() = builder().setContentTitle(strings.t("reader.making_audio"))
        .setContentText(if (total > 1) "${done + 1} / $total" else null).setProgress(total, done, total == 0)
        .setOngoing(true).setOnlyAlertOnce(true).setContentIntent(page())
        .addAction(Notification.Action.Builder(Icon.createWithResource(this, R.drawable.key_stop), strings.t("reader.cancel_audio"),
            PendingIntent.getService(this, 1, Intent(this, AudioService::class.java).setAction(CANCEL), PendingIntent.FLAG_IMMUTABLE)).build())
        .build()

    private fun ready(file: Uri, name: String): Notification {
        val open = Intent(Intent.ACTION_VIEW).setDataAndType(file, ShareProvider.type(name)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        fun activity(id: Int, intent: Intent) = PendingIntent.getActivity(this, id, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return builder().setContentTitle(strings.t("android.reader.audioReady")).setContentText(name).setAutoCancel(true)
            .setContentIntent(activity(2, open))
            .addAction(Notification.Action.Builder(Icon.createWithResource(this, android.R.drawable.ic_menu_share), strings.t("reader.share_audio"),
                activity(3, share(file))).build())
            .build()
    }

    companion object {
        private const val CHANNEL = "audio"
        private const val CANCEL = "cancel"
        private const val PROGRESS = 2
        private const val READY = 3
        private val main = Handler(Looper.getMainLooper())
        private var waiting: Job? = null
        @Volatile private var cancelled = false
        @Volatile var busy = false
            private set
        @Volatile var done = 0
            private set
        @Volatile var total = 0
            private set

        /** One file at a time. [result] gets the saved name, or an empty one when cancelled. */
        fun start(context: Context, text: String, name: String, share: Boolean, result: (Result<String>) -> Unit) {
            check(!busy) { "busy" }
            waiting = Job(text, name, share, result)
            busy = true
            cancelled = false
            done = 0
            total = 0
            context.startForegroundService(Intent(context, AudioService::class.java))
        }

        fun cancel() {
            cancelled = true
        }

        fun share(file: Uri): Intent = Intent.createChooser(Intent(Intent.ACTION_SEND).setType(ShareProvider.type(file.lastPathSegment.orEmpty()).let {
            if (file.authority == ShareProvider.AUTHORITY) it else "audio/mp4"
        }).putExtra(Intent.EXTRA_STREAM, file).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION).apply { clipData = ClipData.newRawUri(null, file) }, null)
    }
}
