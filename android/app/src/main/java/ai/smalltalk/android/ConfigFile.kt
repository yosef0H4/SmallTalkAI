package ai.smalltalk.android

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

/** The model and service that dictation in one language uses, as the shared code decides it. */
class Route(from: JSONObject) {
    val file = from.text("file")
    val path = from.text("path")
    val installed = from.getBoolean("installed")
    val parakeet = from.getBoolean("parakeet")
    val gpu = from.getBoolean("gpu")
    /** What the model is told, "auto" when it has to find out. */
    val language = from.text("language").ifEmpty { "auto" }
    val online = from.optJSONObject("online")?.let { Online(it, from.text("key")) }
}

/** An online speech service. Not a data class, whose text would hold the key. */
class Online(val connection: JSONObject, val key: String) {
    val url = connection.text("base_url")
    val fallback = connection.optBoolean("fallback_to_local")
    val timeoutMs = connection.optLong("timeout_ms", 60_000)
}

/** A copy of the settings for the keyboard and the reader. Reading, checking and writing the file is the shared code's work. */
class ConfigFile private constructor(context: Context) {
    private val app = context.applicationContext
    private val file = File(app.filesDir, "config.json")
    private val writer = Executors.newSingleThreadExecutor { Thread(it, "settings") }
    private val routes = ConcurrentHashMap<String, Route>()
    private var stamp = 0L to 0L
    private var waiting = 0

    /** Everything, with the defaults filled in. It is replaced and never changed, so any thread can read it. */
    @Volatile var value = JSONObject()
        private set

    init {
        read()
    }

    private fun stampOnDisk() = file.lastModified() to file.length()

    /** Reads the file again if it changed, or always with [force]: a model may have come or gone. */
    @Synchronized
    fun reload(force: Boolean = false) {
        if (force) routes.clear()
        if (waiting == 0 && (force || stampOnDisk() != stamp)) read()
    }

    private fun read() {
        routes.clear()
        // With a mistake in the file, the last good settings stay in use. Settings explains it.
        value = runCatching { Native.ask("config").getJSONObject("ok") }.getOrElse {
            Log.add(app, "config.json cannot be used")
            if (value.length() > 0) value else Native.ask("defaults").getJSONObject("ok")
        }
        stamp = stampOnDisk()
    }

    /** Changes one setting of the "android" section at once, and saves it on another thread. */
    @Synchronized
    fun set(key: String, setting: Any) {
        value = JSONObject(value.toString()).apply { getJSONObject("android").put(key, setting) }
        waiting++
        writer.execute {
            runCatching { Native.ask("set", JSONObject().put("android.$key", setting)) }
                .onFailure { Log.add(app, "Saving config.json failed") }
            synchronized(this) { if (--waiting == 0) read() }
        }
    }

    fun route(language: String) = routes.getOrPut(language) { Route(Native.ask("route", JSONObject().put("language", language)).getJSONObject("ok")) }

    companion object {
        private var loaded: ConfigFile? = null
        @Synchronized
        fun of(context: Context) = loaded ?: ConfigFile(context).also { loaded = it }
    }
}
