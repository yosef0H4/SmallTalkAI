package ai.smalltalk.android

import android.app.ActivityManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock

/**
 * Ends a worker that has had nothing to do for the shared keep-warm time. Android freezes an
 * app in the background after about ten seconds, and a frozen timer never fires, so the
 * worker also ends as soon as nothing keeps the app awake. Otherwise its model would hold
 * the phone's memory until Android ran short.
 */
class IdleTimer(private val expire: () -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private var deadline = 0L
    private val tick = Runnable(::check)

    fun start(seconds: Int) {
        cancel()
        deadline = SystemClock.elapsedRealtime() + seconds * 1000L
        schedule()
    }

    fun cancel() = main.removeCallbacks(tick)

    private fun schedule() {
        main.postDelayed(tick, (deadline - SystemClock.elapsedRealtime()).coerceIn(0, STEP))
    }

    private fun check() {
        val process = ActivityManager.RunningAppProcessInfo().also(ActivityManager::getMyMemoryState)
        if (SystemClock.elapsedRealtime() >= deadline || process.importance >= ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED) expire()
        else schedule()
    }

    private companion object {
        const val STEP = 5000L
    }
}
