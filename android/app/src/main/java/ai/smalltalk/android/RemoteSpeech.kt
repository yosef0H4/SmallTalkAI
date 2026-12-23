package ai.smalltalk.android

import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.Proxy
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/** OpenAI-compatible speech endpoint, also served by CrispASR on another device. */
data class RemoteSpeech(val url: String, val model: String, val token: String, val prompt: String = "",
    val fallback: Boolean = true) {
    val valid get() = runCatching { endpoint() }.isSuccess

    fun endpoint(operation: String = "audio/transcriptions"): URI {
        val base = URI(url.trim())
        val host = base.host ?: error("invalid endpoint")
        require(base.rawUserInfo == null && base.rawFragment == null)
        require(base.scheme == "https" || (base.scheme == "http" && privateAddress(host)))
        val path = base.rawPath.trimEnd('/').ifEmpty { "/v1" }
            .removeSuffix("/audio/transcriptions").removeSuffix("/models")
        val query = base.rawQuery?.let { "?$it" }.orEmpty()
        return URI("${base.scheme}://${base.rawAuthority}$path/$operation$query")
    }

    fun transcribe(pcm: ShortArray, language: String): String {
        val boundary = UUID.randomUUID().toString()
        val lead = ("--$boundary\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n$model\r\n" +
            Native.transcriptionPrompt(model, prompt)?.let {
                "--$boundary\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\n$it\r\n"
            }.orEmpty() +
            "--$boundary\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n$language\r\n" +
            "--$boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n" +
            "Content-Type: audio/wav\r\n\r\n").toByteArray()
        val tail = "\r\n--$boundary--\r\n".toByteArray()
        val wav = ByteBuffer.allocate(44 + pcm.size * 2).order(ByteOrder.LITTLE_ENDIAN)
        wav.put("RIFF".toByteArray()).putInt(36 + pcm.size * 2)
        wav.put("WAVEfmt ".toByteArray()).putInt(16).putShort(1).putShort(1)
        wav.putInt(Recorder.RATE).putInt(Recorder.RATE * 2).putShort(2).putShort(16)
        wav.put("data".toByteArray()).putInt(pcm.size * 2)
        wav.asShortBuffer().put(pcm)
        val connection = open(endpoint(), readTimeoutMs = 15000)
        try {
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "multipart/form-data; boundary=$boundary")
            connection.setFixedLengthStreamingMode(lead.size + wav.capacity() + tail.size)
            connection.outputStream.use { it.write(lead); it.write(wav.array()); it.write(tail) }
            return JSONObject(read(connection)).get("text") as? String ?: error("invalid transcript")
        } finally {
            connection.disconnect()
        }
    }

    /** Posts JSON to another operation of the same server. */
    fun post(operation: String, body: JSONObject, timeoutMs: Int): String {
        val connection = open(endpoint(operation), timeoutMs)
        try {
            val bytes = body.toString().toByteArray()
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "application/json")
            connection.setFixedLengthStreamingMode(bytes.size)
            connection.outputStream.use { it.write(bytes) }
            return read(connection)
        } finally {
            connection.disconnect()
        }
    }

    /** The server's models that can do [capability], for servers that say what each one is for. */
    fun models(capability: String?): JSONArray {
        val connection = open(endpoint("models"), readTimeoutMs = 8000)
        val list = try {
            val body = JSONTokener(read(connection)).nextValue()
            body as? JSONArray ?: (body as JSONObject).let { it.optJSONArray("data") ?: it.optJSONArray("models") } ?: JSONArray()
        } finally {
            connection.disconnect()
        }
        val models = JSONArray()
        for (index in 0 until list.length()) {
            val entry = list.optJSONObject(index) ?: continue
            val capabilities = entry.optJSONArray("capabilities")
            if (capability != null && capabilities != null && (0 until capabilities.length()).none { capabilities.optString(it) == capability }) continue
            val id = entry.optString("id").ifEmpty { entry.optString("name") }.trim()
            if (id.isNotEmpty()) models.put(JSONObject().put("id", id)
                .put("label", entry.optString("label").ifEmpty { entry.optString("name") }.ifEmpty { id }))
        }
        return models
    }

    private fun open(endpoint: URI, readTimeoutMs: Int): HttpURLConnection {
        val connection = (if (endpoint.scheme == "http") endpoint.toURL().openConnection(Proxy.NO_PROXY)
            else endpoint.toURL().openConnection()) as HttpURLConnection
        connection.instanceFollowRedirects = false
        connection.connectTimeout = 3000
        connection.readTimeout = readTimeoutMs
        connection.setRequestProperty("Accept", "application/json")
        if (token.isNotEmpty()) connection.setRequestProperty("Authorization", "Bearer $token")
        return connection
    }

    private fun read(connection: HttpURLConnection): String {
        val status = connection.responseCode
        if (status !in 200..299) throw Refused(status)
        val response = ByteArrayOutputStream()
        connection.inputStream.use { input ->
            val buffer = ByteArray(8192)
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                check(response.size() + count <= 1024 * 1024)
                response.write(buffer, 0, count)
            }
        }
        return response.toString("UTF-8")
    }

    class Refused(val status: Int) : java.io.IOException("HTTP $status")

    companion object {
        /** Whether this server is on the same network rather than on the internet. */
        fun local(url: String): Boolean {
            val host = runCatching { URI(url.trim()).host }.getOrNull() ?: return false
            return privateAddress(host) && !host.startsWith("127.") || host.endsWith(".local") || '.' !in host && host != "localhost"
        }

        private fun privateAddress(host: String): Boolean {
            val parts = host.split('.')
            if (parts.size != 4 || parts.any { it.length > 3 || it.isEmpty() || it.any { c -> c !in '0'..'9' } }) return false
            val ip = parts.map { it.toInt() }
            if (ip.any { it !in 0..255 } || parts.zip(ip).any { (part, octet) -> part != octet.toString() }) return false
            return ip[0] == 10 || ip[0] == 127 || (ip[0] == 192 && ip[1] == 168) ||
                (ip[0] == 172 && ip[1] in 16..31) || (ip[0] == 169 && ip[1] == 254) ||
                (ip[0] == 100 && ip[1] in 64..127)
        }

        fun origin(url: String) = runCatching { URI(url.trim()) }.getOrNull()
            ?.takeIf { it.scheme != null && it.host != null }
            ?.let { "${it.scheme}://${it.rawAuthority}".lowercase() }
    }
}
