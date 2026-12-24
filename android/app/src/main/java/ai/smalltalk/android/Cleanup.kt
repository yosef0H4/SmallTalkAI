package ai.smalltalk.android

import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import kotlin.concurrent.thread

/** AI cleanup of dictated text, away from the main thread. */
object Cleanup {
    private val main = Handler(Looper.getMainLooper())

    /** Cleans [text] when that is on. A failure returns the original text and says why, as on the desktop. */
    fun run(prefs: Prefs, strings: Strings, text: String, done: (text: String, problem: String?) -> Unit) {
        val config = prefs.cleanup
        if (!config.optBoolean("enabled") || text.isBlank()) return done(text, null)
        if (prefs.networkBlocked(config.text("base_url"))) return done(text, strings.t("android.network.blocked"))
        thread(name = "cleanup") {
            val answer = runCatching { Native.ask("clean", JSONObject().put("text", text)).getJSONObject("ok") }
                .getOrDefault(JSONObject().put("problem", "notice.cleanupFailed"))
            val problem = answer.text("problem").takeIf { it.isNotEmpty() }?.let { strings.t(it, "seconds" to answer.optInt("seconds")) }
            main.post { done(answer.optString("text", text), problem) }
        }
    }
}
