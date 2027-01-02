package ai.smalltalk.android

import android.content.Context
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.PowerManager
import android.os.SystemClock
import kotlin.math.sqrt

/**
 * 16 kHz mono PCM capture. [onLevel] receives 0..1 loudness from the audio thread. [onEnded] hears of a recording
 * that ended by itself: true when it is as long as it may be, false when the microphone went away.
 */
class Recorder(private val onEnded: (Boolean) -> Unit = {}, private val onLevel: (Float) -> Unit) {
    companion object {
        const val RATE = 16_000
        private const val CHUNK = RATE / 50 // 20 ms
        private const val MAX_SAMPLES = RATE * 60 * 10

        /** Microphones that can be chosen. Bluetooth calls need their own link and are left to Android. */
        fun inputs(context: Context) = (context.getSystemService(Context.AUDIO_SERVICE) as AudioManager)
            .getDevices(AudioManager.GET_DEVICES_INPUTS).filter { it.type in KINDS }.distinctBy(::id)

        /** Stays the same after unplugging or restarting, unlike Android's own number. */
        fun id(device: AudioDeviceInfo) = "${device.type}:${device.productName}"
        /** Well under the shortest screen timeout phones offer, 15 seconds. */
        private const val TOUCH_MS = 4_000L
        private val KINDS = setOf(AudioDeviceInfo.TYPE_BUILTIN_MIC, AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_BLE_HEADSET)
    }

    @Volatile private var running = false
    private var gain = 1f
    private var thread: Thread? = null
    private val lock = Any()
    private var buffer = ShortArray(RATE * 30)
    private var size = 0

    val active get() = running

    /** Returns false when the microphone cannot be opened. */
    fun start(context: Context, prefs: Prefs): Boolean {
        stopThread()
        gain = prefs.gain
        val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val record = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE,
                AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
                maxOf(min, CHUNK * 2) * 4,
            )
        } catch (_: SecurityException) {
            return false
        } catch (_: IllegalArgumentException) {
            return false
        }
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            return false
        }
        prefs.microphone.takeIf { it.isNotEmpty() }?.let { wanted ->
            inputs(context).firstOrNull { id(it) == wanted }?.let(record::setPreferredDevice)
        }
        synchronized(lock) { size = 0 }
        try {
            record.startRecording()
        } catch (_: IllegalStateException) {
            record.release()
            return false
        }
        if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
            record.release()
            return false
        }
        running = true
        val screen = screenLock(context)
        thread = Thread({ loop(record, screen) }, "smalltalkai-mic").apply {
            priority = Thread.MAX_PRIORITY
            start()
        }
        return true
    }

    /**
     * Talking is not touching, so the phone would sleep in the middle of a dictation. The window
     * flag that prevents it is up to the phone maker's power saving, and speech recognition for
     * other apps has no window. Letting go of this lock counts as a touch (ON_AFTER_RELEASE), so
     * renewing it also restarts the screen timeout. It never turns on a screen that is off.
     */
    @Suppress("DEPRECATION")
    private fun screenLock(context: Context) = (context.getSystemService(Context.POWER_SERVICE) as PowerManager)
        .newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK or PowerManager.ON_AFTER_RELEASE, "smalltalkai:dictation")
        .apply { setReferenceCounted(false) }

    private fun loop(record: AudioRecord, screen: PowerManager.WakeLock) {
        val chunk = ShortArray(CHUNK)
        var level = 0f
        var touchAt = 0L
        var wasFull = false
        try {
            while (running) {
                val now = SystemClock.elapsedRealtime()
                if (now >= touchAt) {
                    touchAt = now + TOUCH_MS
                    runCatching {
                        if (screen.isHeld) screen.release()
                        screen.acquire(TOUCH_MS * 3) // ends by itself if this thread gets stuck
                    }
                }
                val read = record.read(chunk, 0, CHUNK)
                if (read < 0) {
                    // Another app or the system took the microphone. It does not come back by itself.
                    if (running) onEnded(false)
                    break
                }
                if (read == 0) continue
                if (gain != 1f) for (i in 0 until read) chunk[i] = (chunk[i] * gain).toInt().coerceIn(-32768, 32767).toShort()
                var sum = 0.0
                val full = synchronized(lock) {
                    if (size + read > buffer.size && buffer.size < MAX_SAMPLES) {
                        buffer = buffer.copyOf(minOf(MAX_SAMPLES, buffer.size * 2))
                    }
                    val take = minOf(read, buffer.size - size)
                    System.arraycopy(chunk, 0, buffer, size, take)
                    size += take
                    take < read
                }
                if (full && !wasFull) {
                    wasFull = true
                    onEnded(true)
                }
                for (i in 0 until read) sum += chunk[i].toDouble() * chunk[i]
                level = Native.meterLevel((sqrt(sum / read) / 32768.0).toFloat(), level)
                onLevel(level)
            }
        } finally {
            runCatching { if (screen.isHeld) screen.release() }
            runCatching { record.stop() }
            record.release()
        }
    }

    private fun stopThread() {
        running = false
        thread?.join(600)
        thread = null
    }

    /** What is recorded so far, once it is longer than [more] samples. */
    fun peek(more: Int): ShortArray? = synchronized(lock) { if (size > more) buffer.copyOf(size) else null }

    /** Whether the speaker has clearly finished. The last ten seconds decide. */
    fun speechHasEnded() = Native.speechHasEnded(
        synchronized(lock) { buffer.copyOfRange((size - RATE * 10).coerceAtLeast(0), size) },
    )

    /** Forgets the first [count] samples, which are already text. */
    fun drop(count: Int) = synchronized(lock) {
        val left = (size - count).coerceAtLeast(0)
        System.arraycopy(buffer, size - left, buffer, 0, left)
        size = left
    }

    /** Stops and returns everything recorded. */
    fun stop(): ShortArray {
        stopThread()
        return synchronized(lock) { buffer.copyOf(size) }
    }

    fun cancel() {
        stopThread()
        synchronized(lock) { size = 0 }
    }
}
