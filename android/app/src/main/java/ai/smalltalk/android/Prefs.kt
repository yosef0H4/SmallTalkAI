package ai.smalltalk.android

import android.content.Context
import android.view.inputmethod.InputMethodManager
import android.view.inputmethod.InputMethodSubtype
import java.util.Locale
import org.json.JSONObject

/** Settings, keyed like the desktop config fields they mirror. */
class Prefs(private val context: Context) {
    private val sp = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    private fun bool(key: String, default: Boolean) = sp.getBoolean(key, default)
    private fun put(key: String, value: Boolean) = sp.edit().putBoolean(key, value).apply()

    // ---- The desktop's "general", "audio", "output" and "cleanup" config sections, edited by the same pages. ----

    private var configText = ""
    private var configValue = JSONObject()
    val config: JSONObject
        get() {
            val text = sp.getString("app.config", null) ?: migrateConfig()
            if (text != configText) {
                configValue = JSONObject(text)
                configText = text
            }
            return configValue
        }

    /** Choices from versions that kept each one separately. */
    private fun migrateConfig(): String {
        val output = JSONObject()
        for (key in listOf("lowercase", "capitalize_i", "remove_punctuation")) if (sp.contains("output.$key")) output.put(key, sp.getBoolean("output.$key", false))
        return JSONObject().put("general", JSONObject().put("ui_theme", sp.getString("general.theme", "auto"))).put("output", output).toString()
    }

    fun saveConfig(value: JSONObject) {
        saveSpeech(value.getJSONObject("speech"))
        val rest = JSONObject()
        for (key in listOf("general", "audio", "output")) rest.put(key, value.getJSONObject(key))
        value.optJSONObject("cleanup")?.let { rest.put("cleanup", it) }
        sp.edit().putString("app.config", rest.toString()).apply()
    }

    private fun section(name: String) = config.optJSONObject(name) ?: JSONObject()
    val cleanup get() = section("cleanup")
    val lowercase get() = section("output").optBoolean("lowercase", false)
    val capitalizeI get() = section("output").optBoolean("capitalize_i", true)
    val removePunctuation get() = section("output").optBoolean("remove_punctuation", false)
    val trailingSpace get() = section("output").optBoolean("trailing_space", false)
    val microphone get() = text(section("audio"), "preferred_device_id")
    val gain get() = section("audio").optDouble("gain", 1.0).toFloat().coerceIn(0f, 10f)
    val stopGraceMs get() = section("audio").optLong("stop_grace_ms", 250).coerceIn(0, 10_000)
    /** "auto", "light" or "dark". */
    val theme get() = text(section("general"), "ui_theme").ifEmpty { "auto" }
    /** "auto", "en" or "ar". */
    val uiLanguage get() = text(section("general"), "ui_language").ifEmpty { "auto" }

    var autoStart: Boolean get() = bool("android.auto_start", true); set(v) = put("android.auto_start", v)
    var autoReturn: Boolean get() = bool("android.auto_return", true); set(v) = put("android.auto_return", v)
    /** "both", "toggle" or "hold". */
    var talkMode: String
        get() = sp.getString("android.talk_mode", "both") ?: "both"
        set(v) = sp.edit().putString("android.talk_mode", v).apply()
    /** The side the keys are on: "left", "right", or "full" for the whole width. */
    var hand: String get() = sp.getString("android.hand", "full") ?: "full"; set(v) = sp.edit().putString("android.hand", v).apply().also { if (v != "full") sp.edit().putString("android.hand_side", v).apply() }
    /** The side used last. */
    val handSide: String get() = sp.getString("android.hand_side", "right") ?: "right"
    var haptics: Boolean get() = bool("android.haptics", true); set(v) = put("android.haptics", v)
    var moveByWords: Boolean get() = bool("android.move_words", true); set(v) = put("android.move_words", v)
    var deleteWords: Boolean get() = bool("android.delete_words", true); set(v) = put("android.delete_words", v)
    val watchdogEnabled get() = speech.optJSONObject("watchdog")?.optBoolean("enabled", true) ?: true
    val patience get() = (speech.optJSONObject("watchdog")?.optInt("patience_percent", 100) ?: 100).coerceIn(50, 500)

    /** Forgets the choices of one Settings group, which brings back its defaults. */
    fun reset(group: String) {
        val keys = when (group) {
            "keyboard" -> listOf("android.talk_mode", "android.auto_start", "android.auto_return", "android.haptics",
                "android.move_words", "android.delete_words")
            else -> error("unknown group")
        }
        sp.edit().apply { keys.forEach(::remove) }.apply()
    }

    // ---- Speech settings: the desktop's "speech" config section, edited by its Settings page. ----

    private var speechText = ""
    private var speechValue = JSONObject()
    val speech: JSONObject
        get() {
            val text = sp.getString("speech.config", null) ?: migrateSpeech().toString().also(::storeSpeech)
            if (text != speechText) {
                speechValue = JSONObject(text)
                speechText = text
            }
            return speechValue
        }

    /** Grows when the app itself changes [speech], so an open Settings page reloads it. */
    val speechRevision get() = sp.getInt("speech.revision", 0)

    private fun storeSpeech(text: String) = sp.edit().putString("speech.config", text).apply()

    fun saveSpeech(value: JSONObject) {
        require(value.getString("selection_mode") in listOf("single_model", "follow_keyboard"))
        require(value.getString("provider") in listOf("local", REMOTE))
        for (key in listOf("remote_openai_compatible", "language_models", "language_devices", "remote_languages")) value.getJSONObject(key)
        // Choosing the GPU again gives it another chance.
        for (key in listOf("inference_device", "language_devices"))
            if (value.opt(key).toString() != speech.opt(key).toString()) sp.edit().remove(GPU_FAILURES).apply()
        storeSpeech(value.toString())
    }

    // ---- GPU failures: after two in a row this app version runs that model on the CPU. ----

    private fun gpuFailures(): JSONObject {
        val saved = runCatching { JSONObject(sp.getString(GPU_FAILURES, "{}") ?: "{}") }.getOrDefault(JSONObject())
        return if (saved.optLong("version") == version) saved else JSONObject().put("version", version)
    }
    private val version by lazy { context.packageManager.getPackageInfo(context.packageName, 0).longVersionCode }

    fun gpuBlocked(file: String) = gpuFailures().optInt(file) >= 2
    val gpuError get() = gpuFailures().optString("error")

    fun gpuFailed(file: String, error: String) {
        val next = gpuFailures()
        sp.edit().putString(GPU_FAILURES, next.put(file, next.optInt(file) + 1).put("error", error).toString()).apply()
    }

    fun gpuWorked(file: String) {
        val next = gpuFailures()
        if (next.has(file)) sp.edit().putString(GPU_FAILURES, next.apply { remove(file); remove("error") }.toString()).apply()
    }

    private fun changeSpeech(edit: (JSONObject) -> Unit) {
        val next = JSONObject(speech.toString()).also(edit)
        sp.edit().putString("speech.config", next.toString()).putInt("speech.revision", speechRevision + 1).apply()
    }

    private fun runtimeId(file: String, gpu: Boolean): String {
        val engine = Catalog.variant(file)?.engine ?: "crispasr"
        return "$engine-${if (gpu && engine == "crispasr") "vulkan" else "cpu"}"
    }

    /** Builds the section from the settings of earlier builds, or from the defaults. */
    private fun migrateSpeech(): JSONObject {
        val model = sp.getString("speech.model", null) ?: Catalog.DEFAULT_MODEL
        val device = sp.getString("speech.device", "cpu") ?: "cpu"
        val assigned = runCatching { JSONObject(sp.getString("speech.language_models", "{}") ?: "{}") }.getOrDefault(JSONObject())
        val models = JSONObject()
        val runtimes = JSONObject()
        val devices = JSONObject()
        for (language in languages) {
            val file = assigned.optString(language).ifEmpty { model.takeIf { language in Catalog.variant(it)?.languages.orEmpty() } } ?: continue
            models.put(language, file)
            runtimes.put(language, runtimeId(file, device == "gpu"))
            devices.put(language, device)
        }
        val url = sp.getString("speech.remote.base_url", "").orEmpty()
        sp.getString("speech.remote.token", null)?.let { token ->
            val origin = sp.getString("speech.remote.token_origin", null) ?: RemoteSpeech.origin(url)
            if (origin != null) sp.edit().putString("speech.key.stt", token).putString("speech.key.stt.origin", origin).apply()
        }
        sp.edit().remove("speech.remote.token").remove("speech.remote.token_origin").apply()
        return JSONObject().put("processing_mode", "chunked")
            .put("provider", if (bool("speech.remote.enabled", false)) REMOTE else "local")
            .put("remote_openai_compatible", JSONObject().put("base_url", url)
                .put("model", sp.getString("speech.remote.model", "").orEmpty())
                .put("prompt", sp.getString("speech.remote.prompt", "").orEmpty())
                .put("fallback_to_local", bool("speech.remote.fallback_to_local", true)).put("timeout_ms", 60_000))
            .put("remote_languages", JSONObject()).put("inference_device", device).put("vulkan_adapter", "gpu")
            .put("runtime_dir", "android/" + runtimeId(model, device == "gpu"))
            .put("language_runtimes", runtimes).put("language_devices", devices).put("model_dir", "")
            .put("selection_mode", sp.getString("speech.selection_mode", "single_model"))
            .put("single_model_filename", model).put("language_models", models)
            .put("transcription_language", "auto").put("fallback_language", languages.first())
            .put("idle_worker_timeout_secs", 180).put("worker_shutdown_grace_ms", 0)
            .put("watchdog", JSONObject().put("enabled", true).put("patience_percent", 100))
    }

    val perLanguage get() = speech.optString("selection_mode") == "follow_keyboard"
    val oneShot get() = speech.optString("processing_mode") == "one_shot"

    private fun text(from: JSONObject?, key: String) = if (from == null || from.isNull(key)) "" else from.optString(key)

    /** The language whose local model handles [language]: itself, or else the fallback language. */
    private fun localRoute(language: String): String {
        val models = speech.getJSONObject("language_models")
        val fallback = text(speech, "fallback_language")
        return if (!Catalog.installed(context, text(models, language)) && Catalog.installed(context, text(models, fallback))) fallback
        else language
    }

    fun modelFor(language: String) = if (perLanguage) text(speech.getJSONObject("language_models"), localRoute(language))
        else text(speech, "single_model_filename")

    fun usesGpu(language: String): Boolean {
        val device = text(speech.getJSONObject("language_devices").takeIf { perLanguage }, localRoute(language))
            .ifEmpty { text(speech, "inference_device") }
        return device == "gpu" && Catalog.variant(modelFor(language))?.engine == "crispasr"
    }

    /** The server for [language], when one is chosen and its address is usable. */
    fun remoteFor(language: String): RemoteSpeech? {
        val route = if (perLanguage) speech.getJSONObject("remote_languages").optJSONObject(language) else null
        val connection = when {
            route != null -> if (route.optBoolean("enabled")) route.getJSONObject("primary") else return null
            speech.optString("provider") == REMOTE -> speech.getJSONObject("remote_openai_compatible")
            else -> return null
        }
        val url = text(connection, "base_url")
        val slot = if (route != null) text(connection, "key_slot") else "stt"
        return RemoteSpeech(url, text(connection, "model").trim(), keyFor(slot, url), text(connection, "prompt"),
            (route ?: connection).optBoolean("fallback_to_local")).takeIf { it.valid }
    }

    /** Deletes a model and, as on the desktop, everything that pointed at it. */
    fun removeModel(file: String) {
        val path = Catalog.modelFile(context, file)
        Catalog.tokenizerFile(path).delete()
        check(!path.exists() || path.delete()) { "could not delete the model" }
        changeSpeech { next ->
            val models = next.getJSONObject("language_models")
            models.keys().asSequence().toList().filter { text(models, it) == file }.forEach(models::remove)
            if (text(next, "single_model_filename") == file) next.put("single_model_filename", JSONObject.NULL)
        }
    }

    // ---- Reading aloud and text recognition: the desktop's reader config, edited by the same page. ----

    val reader: JSONObject get() = JSONObject(sp.getString("reader.config", "{}") ?: "{}")

    /** Grows when the app itself changes [reader], so an open Settings page reloads it. */
    val readerRevision get() = sp.getInt("reader.revision", 0)

    fun saveReader(value: JSONObject) {
        for (key in listOf("speech", "ocr")) value.getJSONObject(key).getJSONObject("selection").getJSONObject("single")
        // Choosing the GPU again gives it another chance.
        if (devices(value) != devices(reader)) {
            sp.edit().remove(GPU_FAILURES).apply()
            ReaderWorker.forgetFailures()
        }
        sp.edit().putString("reader.config", value.toString()).apply()
    }

    private fun devices(value: JSONObject) = Regex("\"runtime\":\"[^\"]*\"").findAll(value.toString()).map { it.value }.toList()

    val readerUsesGpu get() = "-webgpu\"" in devices(reader).toString()

    private fun changeReader(edit: (JSONObject) -> Unit) = sp.edit().putString("reader.config", reader.also(edit).toString())
        .putInt("reader.revision", readerRevision + 1).apply()

    private fun JSONObject.child(key: String) = optJSONObject(key) ?: JSONObject().also { put(key, it) }

    /** The first voice or recognition model is used at once. A choice that still works stays. */
    fun adoptReaderModel(asset: ReaderAsset) {
        val section = if (asset.feature == "ocr") "ocr" else "speech"
        val chosen = text(reader.optJSONObject(section)?.optJSONObject("selection")?.optJSONObject("single"), "model")
        if (chosen.isNotEmpty() && ReaderAssets.find(context, chosen)?.let { ReaderAssets.installed(context, it) } == true) return
        changeReader {
            val selection = it.child(section).child("selection")
            if (!selection.has("mode")) selection.put("mode", "single_model")
            selection.child("single").put("model", asset.id).put("voice", JSONObject.NULL)
        }
    }

    fun hasReaderModel(feature: String) = ReaderAssets.all(context).any { it.feature == feature && ReaderAssets.installed(context, it) }

    /** A voice on the phone or a speech server is ready. The plan reports anything more specific. */
    val canRecognize get() = hasReaderModel("ocr") || "open_ai_compatible" in reader.optJSONObject("ocr")?.optJSONObject("provider").toString() ||
        "\"enabled\":true" in reader.optJSONObject("ocr")?.optJSONObject("selection").toString()

    val canRead get() = hasReaderModel("tts") || "open_ai_compatible" in reader.optJSONObject("speech")?.optJSONObject("provider").toString() ||
        "\"enabled\":true" in reader.optJSONObject("speech")?.optJSONObject("selection").toString()

    /** What the floating icon reacts to. It stays as the user left it. */
    var floatCopies: Boolean get() = bool("float.copies", true); set(v) = put("float.copies", v)
    /** What happens to a new screenshot. Only one thing at a time. */
    enum class Shots { OFF, READ, COPY }
    var floatShots: Shots
        get() = sp.getString("float.shots", null)?.let { saved -> Shots.entries.find { it.name == saved } }
            ?: if (bool("float.screenshots", true)) Shots.READ else Shots.OFF
        set(v) = sp.edit().putString("float.shots", v.name).apply()

    /** The shared switch: also reads what password managers and private browser windows mark as private. */
    val readPrivate get() = reader.optJSONObject("privacy")?.optBoolean("read_private_copies") == true

    var readOnOpen: Boolean get() = bool("reader.read_on_open", false); set(v) = put("reader.read_on_open", v)

    private fun readerAddress(slot: String): String {
        if (slot == "ocr" || slot == "speech") return text(reader.optJSONObject(slot)?.optJSONObject("provider"), "base_url")
        val selection = reader.optJSONObject("speech")?.optJSONObject("selection") ?: return ""
        val languages = selection.optJSONObject("languages") ?: JSONObject()
        val bindings = listOfNotNull(selection.optJSONObject("single")) + languages.keys().asSequence().mapNotNull(languages::optJSONObject)
        return bindings.mapNotNull { it.optJSONObject("remote")?.optJSONObject("primary") }
            .firstOrNull { text(it, "key_slot") == slot }?.let { text(it, "base_url") }.orEmpty()
    }

    /** Gives an installed model to whatever has no usable model yet. */
    fun adoptModel(file: String) {
        val variant = Catalog.variant(file) ?: return
        val single = !Catalog.installed(context, text(speech, "single_model_filename"))
        val models = speech.getJSONObject("language_models")
        val missing = languages.filter { it in variant.languages && !models.has(it) }
        if (!single && missing.isEmpty()) return
        changeSpeech { next ->
            val runtime = runtimeId(file, text(next, "inference_device") == "gpu")
            if (single) next.put("single_model_filename", file).put("runtime_dir", "android/$runtime")
            for (language in missing) {
                next.getJSONObject("language_models").put(language, file)
                next.getJSONObject("language_runtimes").put(language, runtime)
            }
        }
    }

    /** Android 17 blocks servers on the local network until the user allows them. */
    fun networkBlocked(url: String) = android.os.Build.VERSION.SDK_INT >= 37 && RemoteSpeech.local(url) &&
        context.checkSelfPermission(android.Manifest.permission.ACCESS_LOCAL_NETWORK) != android.content.pm.PackageManager.PERMISSION_GRANTED

    /** Whether a server in use is blocked, for dictation, reading or text recognition. */
    val serverBlocked: Boolean get() {
        val reading = listOf("speech", "ocr").mapNotNull(reader::optJSONObject).flatMap { section ->
            val selection = section.optJSONObject("selection")
            val languages = selection?.optJSONObject("languages")
            val bindings = listOfNotNull(selection?.optJSONObject("single")) +
                languages?.keys()?.asSequence()?.mapNotNull(languages::optJSONObject)?.toList().orEmpty()
            listOfNotNull(section.optJSONObject("provider")) +
                bindings.mapNotNull { it.optJSONObject("remote") }.filter { it.optBoolean("enabled") }.mapNotNull { it.optJSONObject("primary") }
        }.map { text(it, "base_url") }
        val cleaning = if (cleanup.optBoolean("enabled")) listOf(cleanupAddress) else emptyList()
        return (reading + cleaning + languages.mapNotNull { remoteFor(it)?.url }).any(::networkBlocked)
    }

    /** API keys are saved for one server. Other addresses never receive them. */
    fun keyFor(slot: String, url: String): String {
        val origin = RemoteSpeech.origin(url) ?: return ""
        return if (origin == sp.getString("speech.key.$slot.origin", null)) sp.getString("speech.key.$slot", "").orEmpty() else ""
    }

    private val cleanupAddress get() = text(cleanup.optJSONObject("openai_compatible"), "base_url")

    private fun addressFor(slot: String): String {
        if (slot == "cleanup") return cleanupAddress
        if (slot == "stt") return text(speech.getJSONObject("remote_openai_compatible"), "base_url")
        if (slot == "speech" || slot == "ocr" || slot.startsWith("tts.")) return readerAddress(slot)
        val routes = speech.getJSONObject("remote_languages")
        return routes.keys().asSequence().mapNotNull { routes.getJSONObject(it).optJSONObject("primary") }
            .firstOrNull { text(it, "key_slot") == slot }?.let { text(it, "base_url") }.orEmpty()
    }

    fun hasKey(slot: String) = keyFor(slot, addressFor(slot)).isNotEmpty()

    fun saveKey(slot: String, key: String) {
        val value = key.trim()
        require(slot.isNotEmpty() && slot.length <= 80 && value.length <= 4096 && value.all { it in '!'..'~' })
        if (value.isEmpty()) sp.edit().remove("speech.key.$slot").remove("speech.key.$slot.origin").apply()
        else sp.edit().putString("speech.key.$slot", value)
            .putString("speech.key.$slot.origin", requireNotNull(RemoteSpeech.origin(addressFor(slot)))).apply()
    }

    /** The languages the user dictates in. The list starts with those of the phone's keyboards. */
    val languages: List<String>
        get() = sp.getString("speech.languages", null)?.split(',')?.filter { it.isNotEmpty() }?.ifEmpty { null }
            ?: Catalog.languages.filter { it in keyboardLanguages() }.ifEmpty { listOf("en") }
                .also { sp.edit().putString("speech.languages", it.joinToString(",")).apply() }

    fun addLanguage(code: String) {
        require(code in allLanguages)
        sp.edit().putString("speech.languages", (languages + code).distinct().joinToString(",")).apply()
        val current = text(speech, "single_model_filename")
        Catalog.variants.filter { code in it.languages && Catalog.installed(context, it.file) }
            .maxByOrNull { it.file == current }?.let { adoptModel(it.file) }
    }

    fun removeLanguage(code: String) {
        val rest = languages - code
        if (rest.isEmpty()) return
        sp.edit().putString("speech.languages", rest.joinToString(",")).apply()
        changeSpeech { next ->
            for (key in listOf("language_models", "language_runtimes", "language_devices", "remote_languages"))
                next.getJSONObject(key).remove(code)
            if (text(next, "fallback_language") == code) next.put("fallback_language", rest.first())
        }
    }

    private fun keyboardLanguages(): Set<String> {
        val ime = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        val keyboards = runCatching {
            ime.enabledInputMethodList.filter { it.packageName != context.packageName }
                .flatMap { ime.getEnabledInputMethodSubtypeList(it, true) }.mapNotNull(::subtypeLanguage)
        }.getOrDefault(emptyList())
        val phone = context.resources.configuration.locales
        return keyboards.toSet() + (0 until phone.size()).map { primary(phone[it]) }
    }

    /** One model can be told a language; otherwise the keyboard's language key decides. */
    private val fixedLanguage: String?
        get() = text(speech, "transcription_language").takeIf { !perLanguage && it.isNotEmpty() && it != "auto" }

    val switchesLanguage get() = fixedLanguage == null && languages.size > 1

    var language: String
        get() = fixedLanguage ?: sp.getString("speech.language", null)?.takeIf { it in languages } ?: languages.first()
        set(v) = sp.edit().putString("speech.language", v).apply()

    /** Coming from a keyboard that changed its language changes the dictation language too. */
    fun followKeyboard() {
        val ime = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        val typed = runCatching { ime.lastInputMethodSubtype?.let(::subtypeLanguage) }.getOrNull() ?: return
        val before = sp.getString("speech.keyboard_language", null)
        if (typed == before) return
        sp.edit().putString("speech.keyboard_language", typed).apply()
        // The first sighting is not a change; keep what the user chose.
        if (before != null && typed in languages) language = typed
    }

    private fun subtypeLanguage(subtype: InputMethodSubtype): String? {
        @Suppress("DEPRECATION")
        val tag = subtype.languageTag.ifEmpty { subtype.locale.replace('_', '-') }
        return if (tag.isEmpty()) null else primary(Locale.forLanguageTag(tag)).takeIf { it in allLanguages }
    }

    /** Processing seconds per audio second measured on this phone (0 = unknown). */
    var observedSpeed: Float
        get() = sp.getFloat("speech.observed_speed", 0f)
        set(v) = sp.edit().putFloat("speech.observed_speed", v).apply()

    val idleUnloadSeconds get() = speech.optInt("idle_worker_timeout_secs", 180).coerceIn(1, 3600)

    companion object {
        // Java still reports three languages by their old codes.
        private val renamed = mapOf("iw" to "he", "in" to "id", "ji" to "yi")
        private fun primary(locale: Locale) = locale.language.let { renamed[it] ?: it }

        /** Every two-letter language, whether or not a model supports it, plus the models' own. */
        val allLanguages: List<String> by lazy {
            (Locale.getISOLanguages().map { renamed[it] ?: it } + Catalog.languages).distinct().sorted()
        }

        private const val GPU_FAILURES = "speech.gpu_failures"
        const val REMOTE = "remote_openai_compatible"
    }
}
