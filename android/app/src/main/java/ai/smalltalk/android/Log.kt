package ai.smalltalk.android

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import android.os.Process
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * The log the user can copy or share from Settings. The keyboard and the speech
 * worker append to one file, and the worker also sends its native output there, so
 * the reason survives when a GPU driver aborts the process. It never holds
 * dictated text, addresses or keys.
 */
object Log {
    private const val MAX = 400_000L
    private const val SHARED = 120_000

    fun file(context: Context) = File(context.filesDir, "smalltalkai.log")

    @Synchronized
    fun add(context: Context, text: String) {
        android.util.Log.i("smalltalkai", text)
        val time = SimpleDateFormat("MM-dd HH:mm:ss.SSS", Locale.US).format(Date())
        runCatching {
            FileOutputStream(file(context), true).use { it.write("$time [${Process.myPid()}] $text\n".toByteArray()) }
        }
    }

    /** Records where the app itself failed. The message is left out, because it could hold text. */
    fun crashes(context: Context) {
        val android = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, failure ->
            runCatching {
                add(context, "The app crashed: " + generateSequence(failure) { it.cause }.take(4).joinToString(" from ") { cause ->
                    cause.javaClass.name + cause.stackTrace.take(12).joinToString("") { "\n    at $it" }
                })
            }
            android?.uncaughtException(thread, failure)
        }
    }

    /** Keeps the newer half once the file is large. Called while no worker holds it open. */
    @Synchronized
    fun trim(context: Context) {
        val file = file(context)
        if (file.length() > MAX) runCatching { file.writeText(file.readText().takeLast((MAX / 2).toInt()).substringAfter('\n')) }
    }

    fun size(context: Context) = file(context).length()

    /** What the engine printed since [from] that explains a failure, for one line of status. */
    fun reason(context: Context, from: Long): String {
        val text = runCatching {
            file(context).inputStream().use { it.skip(from); it.readBytes().decodeToString() }
        }.getOrDefault("")
        val lines = text.lines().map { it.trim() }.filter { NOISE !in it && REASON.containsMatchIn(it) }
        return (lines.lastOrNull { "pipeline creation failed" in it } ?: lines.lastOrNull()).orEmpty().take(200)
    }

    /** The phone, the app and the log, ready to paste into a report. */
    fun report(context: Context, prefs: Prefs): String {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        val memory = ActivityManager.MemoryInfo().also {
            (context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(it)
        }
        val vulkan = context.packageManager.systemAvailableFeatures
            .filter { it.name.orEmpty().startsWith("android.hardware.vulkan") }.joinToString { "${it.name!!.substringAfterLast('.')}=${it.version}" }
        val chip = if (Build.VERSION.SDK_INT >= 31) "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}" else Build.HARDWARE
        val routes = (if (prefs.perLanguage) prefs.languages else listOf(prefs.language)).joinToString("\n") {
            "  $it: ${prefs.modelFor(it).ifEmpty { "no model" }}, ${if (prefs.usesGpu(it)) "GPU" else "CPU"}" +
                (if (prefs.gpuBlocked(prefs.modelFor(it))) " (failed, using CPU)" else "") +
                if (prefs.remoteFor(it) != null) ", remote" else ""
        }
        val header = """
            SmallTalkAI ${info.versionName} (${info.longVersionCode})
            ${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT}), $chip
            Build ${Build.DISPLAY}
            Vulkan: $vulkan
            Memory: ${memory.availMem shr 20} of ${memory.totalMem shr 20} MB free
        """.trimIndent()
        val log = runCatching { file(context).readLines().filter { NOISE !in it }.joinToString("\n") }.getOrDefault("")
        return "$header\nDictation:\n$routes\n\n${log.takeLast(SHARED)}"
    }

    /** Adds Android's own record of why the worker [pid] ended. */
    fun exitReason(context: Context, pid: Int) {
        if (Build.VERSION.SDK_INT < 30 || pid <= 0) return
        val manager = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val exit = runCatching { manager.getHistoricalProcessExitReasons(context.packageName, pid, 1).firstOrNull() }.getOrNull()
            ?: return add(context, "Worker $pid ended; Android gave no reason")
        val name = when (exit.reason) {
            ApplicationExitInfo.REASON_CRASH_NATIVE -> "native crash"
            ApplicationExitInfo.REASON_CRASH -> "crash"
            ApplicationExitInfo.REASON_LOW_MEMORY -> "out of memory"
            ApplicationExitInfo.REASON_SIGNALED -> "signal"
            ApplicationExitInfo.REASON_ANR -> "not responding"
            else -> "reason ${exit.reason}"
        }
        add(context, "Worker $pid ended: $name, status ${exit.status}, ${exit.description.orEmpty()}, " +
            "memory ${exit.pss shr 10}/${exit.rss shr 10} MB (PSS/RSS)")
        if (Build.VERSION.SDK_INT < 31 || exit.reason != ApplicationExitInfo.REASON_CRASH_NATIVE) return
        // The crash record is a protobuf that also holds raw memory, which could contain
        // dictated text. Keep only library, function and abort names.
        val trace = runCatching { exit.traceInputStream?.use { it.readBytes() } }.getOrNull() ?: return
        PRINTABLE.findAll(String(trace, Charsets.ISO_8859_1)).map { it.value }.filter { FRAME.containsMatchIn(it) }
            .distinct().take(60).forEach { add(context, "  crash: ${it.take(200)}") }
    }

    // ggml looks for optional plug-in folders that Android never lets an app read.
    private const val NOISE = "failed to enumerate"
    private val REASON = Regex("(?i)failed|error|terminating|device.?lost|abort|assert|out of memory|unavailable|panic")
    private val PRINTABLE = Regex("[ -~]{6,}")
    private val FRAME = Regex("^/(system|vendor|apex|data/app)/\\S+\\.so$|^_Z\\w+$|^(ggml|vk|crispasr|cohere)_?\\w+$|terminating due|SIG[A-Z]{3,}|vk::\\w+")
}
