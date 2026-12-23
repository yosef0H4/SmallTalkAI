package ai.smalltalk.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState

/**
 * Keeps reading while another app is open, with the usual media controls on the lock
 * screen, in the notification and on headphones. It lives only while something is read.
 */
class ReaderService : Service() {
    private lateinit var media: MediaSession
    private lateinit var strings: Strings
    private val audio by lazy { getSystemService(AUDIO_SERVICE) as AudioManager }
    private var interrupted = false

    private val focus by lazy {
        AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN).setAudioAttributes(Speaker.ATTRIBUTES)
            .setWillPauseWhenDucked(true)
            .setOnAudioFocusChangeListener { change ->
                when (change) {
                    AudioManager.AUDIOFOCUS_GAIN -> if (interrupted) {
                        interrupted = false
                        Speaker.resume()
                    }
                    AudioManager.AUDIOFOCUS_LOSS -> Speaker.pause()
                    else -> if (Speaker.state != Speaker.State.PAUSED) {
                        interrupted = true
                        Speaker.pause()
                    }
                }
            }.build()
    }

    private val unplugged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = Speaker.pause()
    }

    override fun onBind(intent: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        strings = Strings(this)
        media = MediaSession(this, "SmallTalkAI").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = Speaker.resume()
                override fun onPause() = Speaker.pause()
                override fun onStop() = Speaker.stop()
                override fun onSkipToNext() = Speaker.skip(this@ReaderService, 1)
                override fun onSkipToPrevious() = Speaker.skip(this@ReaderService, -1)
            })
            isActive = true
        }
        (getSystemService(NOTIFICATION_SERVICE) as NotificationManager).createNotificationChannel(
            NotificationChannel(CHANNEL, strings.t("android.reader.title"), NotificationManager.IMPORTANCE_LOW))
        registerReceiver(unplugged, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        audio.requestAudioFocus(focus)
        shown = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Android requires the notification even when the reading already ended.
        startForeground(1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        when (intent?.action) {
            "pause" -> Speaker.pause()
            "resume" -> Speaker.resume()
            "stop" -> Speaker.stop()
            "next" -> Speaker.skip(this, 1)
            "previous" -> Speaker.skip(this, -1)
        }
        update()
        return START_NOT_STICKY
    }

    private fun update() {
        if (Speaker.state == Speaker.State.IDLE) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return
        }
        val playing = Speaker.state != Speaker.State.PAUSED
        media.setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, title())
            .putString(MediaMetadata.METADATA_KEY_ARTIST, Speaker.place.ifEmpty { "SmallTalkAI" }).build())
        media.setPlaybackState(PlaybackState.Builder().setActions(PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP or PlaybackState.ACTION_SKIP_TO_NEXT or
            PlaybackState.ACTION_SKIP_TO_PREVIOUS)
            .setState(if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED,
                PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f).build())
        (getSystemService(NOTIFICATION_SERVICE) as NotificationManager).notify(1, notification())
    }

    private fun title() = Speaker.sentence.ifEmpty { strings.t("android.reader.preparing") }.take(200)

    private fun notification(): Notification {
        fun action(name: String, icon: Int, label: String) = Notification.Action.Builder(Icon.createWithResource(this, icon), strings.t(label),
            PendingIntent.getService(this, name.hashCode(), Intent(this, ReaderService::class.java).setAction(name), PendingIntent.FLAG_IMMUTABLE)).build()
        val playing = Speaker.state != Speaker.State.PAUSED
        return Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.key_record)
            .setContentTitle(title()).setContentText(Speaker.place.ifEmpty { "SmallTalkAI" }).setOngoing(playing)
            .setContentIntent(PendingIntent.getActivity(this, 0, Intent(this, SetupActivity::class.java).setAction(SetupActivity.READER),
                PendingIntent.FLAG_IMMUTABLE))
            .addAction(action("previous", android.R.drawable.ic_media_previous, "android.reader.previous"))
            .addAction(if (playing) action("pause", android.R.drawable.ic_media_pause, "android.reader.pause")
                else action("resume", android.R.drawable.ic_media_play, "android.reader.resume"))
            .addAction(action("next", android.R.drawable.ic_media_next, "android.reader.next"))
            .addAction(action("stop", R.drawable.key_stop, "android.reader.stop"))
            .setStyle(Notification.MediaStyle().setMediaSession(media.sessionToken).setShowActionsInCompactView(0, 1, 3))
            .build()
    }

    override fun onDestroy() {
        shown = null
        audio.abandonAudioFocusRequest(focus)
        unregisterReceiver(unplugged)
        media.release()
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "reader"
        private var shown: ReaderService? = null

        fun start(context: Context) {
            Speaker.observers += ::refresh
            context.startForegroundService(Intent(context, ReaderService::class.java))
        }

        private fun refresh() {
            shown?.update()
            if (Speaker.state == Speaker.State.IDLE) Speaker.observers -= ::refresh
        }
    }
}
