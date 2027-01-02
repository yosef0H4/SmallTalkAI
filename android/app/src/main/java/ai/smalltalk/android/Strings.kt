package ai.smalltalk.android

import android.content.Context
import android.widget.Toast
import org.json.JSONObject
import java.util.Locale

/**
 * English and Arabic text. Notices come from the desktop's locale files (assets/locales/desktop.*.json,
 * copied in at build time); android.*.json only adds what a phone needs.
 */
/** A few words for someone who is in another app, where this one has no place to write. */
fun tell(context: Context, text: String) = Toast.makeText(context.applicationContext, text, Toast.LENGTH_LONG).show()

class Strings(context: Context) {
    val arabic = when (Prefs(context).uiLanguage) {
        "ar" -> true
        "en" -> false
        else -> Locale.getDefault().language == "ar"
    }
    private val locale = if (arabic) Locale.forLanguageTag("ar") else if (Locale.getDefault().language == "ar") Locale.ENGLISH else Locale.getDefault()
    private val table = HashMap<String, String>()

    init {
        val assets = context.assets
        fun load(name: String) = runCatching {
            val json = JSONObject(assets.open("locales/$name").bufferedReader().use { it.readText() })
            json.keys().forEach { key -> table[key] = json.getString(key) }
        }
        for (base in listOf("desktop", "android")) {
            load("$base.en.json")
            if (arabic) load("$base.ar.json")
        }
    }

    fun t(key: String, vararg args: Pair<String, Any>): String {
        var text = table[key] ?: key
        for ((name, value) in args) text = text.replace("{$name}", value.toString())
        return text
    }

    fun dictationError(code: String) = if (code.startsWith("gpu_failed:"))
        t("android.setup.gpuFailed", "error" to code.substringAfter(':'))
    else when (code) {
        "cancelled" -> t("notice.cancelled")
        "no_model" -> t("android.status.noModel")
        "worker_crashed" -> t("android.status.engineFailed")
        "network_blocked" -> t("android.network.blocked")
        "remote_failed" -> t("android.status.remoteFailed")
        "remote_failed_no_fallback" -> t("android.status.remoteUnavailable")
        else -> t("android.status.failed", "error" to code.take(120))
    }

    /** Why nothing is heard. What exactly went wrong is in the log. */
    fun readingError(failure: String) = t(if ("audio output" in failure) "reader.output_gone" else "reader.voice_failed")

    fun languageName(code: String): String =
        Locale.forLanguageTag(code).getDisplayLanguage(locale).replaceFirstChar { it.titlecase() }
}
