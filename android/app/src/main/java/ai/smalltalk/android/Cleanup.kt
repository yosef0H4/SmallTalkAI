package ai.smalltalk.android

import android.os.Handler
import android.os.Looper
import java.io.IOException
import java.net.SocketTimeoutException
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** AI cleanup of dictated text: the desktop's requests, answers and notices (src/cleanup/mod.rs), without its worker. */
object Cleanup {
    /** [notice] is the desktop's text for this problem. */
    class Failed(val notice: String) : Exception(notice)

    private val main = Handler(Looper.getMainLooper())

    fun server(prefs: Prefs, config: JSONObject): RemoteSpeech {
        val provider = config.optJSONObject("openai_compatible") ?: JSONObject()
        val url = provider.optString("base_url")
        return RemoteSpeech(url, provider.optString("model").trim(), prefs.keyFor("cleanup", url))
    }

    fun clean(prefs: Prefs, config: JSONObject, text: String): String {
        val server = server(prefs, config)
        if (prefs.networkBlocked(server.url)) throw Failed("android.network.blocked")
        if (!server.valid) throw Failed("notice.cleanupConnect")
        val body = JSONObject().put("model", server.model).put("messages", JSONArray()
            .put(JSONObject().put("role", "system").put("content", config.optString("prompt")))
            .put(JSONObject().put("role", "user").put("content", "<transcript>\n$text\n</transcript>")))
            .put("max_tokens", config.optInt("max_output_tokens", 2048)).put("stream", false)
        val effort = config.optJSONObject("openai_compatible")?.optString("reasoning_effort").orEmpty()
        if (effort.isNotEmpty() && effort != "none") body.put("reasoning_effort", effort)
        val cleaned = try {
            answer(server.post("chat/completions", body, timeout(config)))
        } catch (error: SocketTimeoutException) {
            throw Failed("notice.cleanupTimeout")
        } catch (error: RemoteSpeech.Refused) {
            throw Failed(when (error.status) {
                401, 403 -> "notice.cleanupAuth"
                429 -> "notice.cleanupRate"
                else -> "notice.cleanupFailed"
            })
        } catch (error: IOException) {
            throw Failed("notice.cleanupConnect")
        } catch (error: JSONException) {
            throw Failed("notice.cleanupResponse")
        }
        return cleaned.trim().ifEmpty { throw Failed("notice.cleanupEmpty") }
    }

    private fun timeout(config: JSONObject) = config.optInt("timeout_ms", 30_000).coerceIn(1_000, 120_000)

    private fun answer(response: String): String {
        val text = response.trimStart()
        // Some servers stream even when asked not to.
        if (!text.startsWith("{")) return text.lineSequence().filter { it.startsWith("data:") }.map { it.removePrefix("data:").trim() }
            .filter { it.isNotEmpty() && it != "[DONE]" }.joinToString("") { event ->
                val choice = JSONObject(event).optJSONArray("choices")?.optJSONObject(0)
                content(choice?.optJSONObject("delta") ?: choice?.optJSONObject("message")).orEmpty()
            }.ifEmpty { throw Failed("notice.cleanupResponse") }
        val choice = JSONObject(text).getJSONArray("choices").getJSONObject(0)
        if (choice.optString("finish_reason") == "length") throw Failed("notice.cleanupTokens")
        return content(choice.getJSONObject("message")) ?: throw Failed("notice.cleanupResponse")
    }

    private fun content(message: JSONObject?) = message?.opt("content") as? String

    fun explain(strings: Strings, config: JSONObject, error: Throwable) =
        strings.t((error as? Failed)?.notice ?: "notice.cleanupFailed", "seconds" to (timeout(config) + 999) / 1000)

    /** Cleans [text] when that is on. A failure returns the original text and says why, as on the desktop. */
    fun run(prefs: Prefs, strings: Strings, text: String, done: (text: String, problem: String?) -> Unit) {
        val config = prefs.cleanup
        if (!config.optBoolean("enabled") || text.isBlank()) return done(text, null)
        thread(name = "cleanup") {
            val result = runCatching { clean(prefs, config, text) }
            main.post { done(result.getOrDefault(text), result.exceptionOrNull()?.let { explain(strings, config, it) }) }
        }
    }
}
