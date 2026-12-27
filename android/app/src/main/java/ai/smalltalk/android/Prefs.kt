package ai.smalltalk.android

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import android.view.inputmethod.InputMethodManager
import android.view.inputmethod.InputMethodSubtype
import java.util.Locale
import org.json.JSONObject

/** What the app reads and changes: the settings file, what the app remembers on its own, and the API keys. */
class Prefs(private val context: Context) {
    val file = ConfigFile.of(context)

    /** Not settings: what this phone was found to do, and where the user left off. */
    private val state = context.getSharedPreferences("state", Context.MODE_PRIVATE)

    private val android get() = section("android")
    private fun set(key: String, value: Any) = file.set(key, value)

    private fun section(name: String): JSONObject = file.value.getJSONObject(name)
    val cleanup get() = section("cleanup")
    val lowercase get() = section("output").optBoolean("lowercase", false)
    val capitalizeI get() = section("output").optBoolean("capitalize_i", true)
    val removePunctuation get() = section("output").optBoolean("remove_punctuation", false)
    val trailingSpace get() = section("output").optBoolean("trailing_space", false)
    val microphone get() = section("audio").text("preferred_device_id")
    val gain get() = section("audio").optDouble("gain", 1.0).toFloat()
    val stopGraceMs get() = section("audio").optLong("stop_grace_ms", 250)
    /** "auto", "light", "dark" or "oled". */
    val theme get() = section("general").text("ui_theme").ifEmpty { "auto" }
    /** "auto", "en" or "ar". */
    val uiLanguage get() = section("general").text("ui_language").ifEmpty { "auto" }

    var autoStart: Boolean get() = android.getBoolean("auto_start"); set(v) { set("auto_start", v) }
    var autoReturn: Boolean get() = android.getBoolean("auto_return"); set(v) { set("auto_return", v) }
    /** The side the keys are on: "left", "right", or "full" for the whole width. */
    var hand: String get() = android.getString("hand"); set(v) { set("hand", v) }
    var haptics: Boolean get() = android.getBoolean("haptics"); set(v) { set("haptics", v) }
    /** The full keyboard. */
    var numberRow: Boolean get() = android.getBoolean("number_row"); set(v) { set("number_row", v) }
    /** The tools above the keys. */
    var toolsRow: Boolean get() = android.getBoolean("tools_row"); set(v) { set("tools_row", v) }
    /** The buttons of the top row, in order. */
    val topBar: List<String> get() = android.getJSONArray("top_bar").let { all -> (0 until all.length()).map(all::getString) }
    val easternDigits get() = android.getBoolean("eastern_digits")
    val autocorrect get() = android.getBoolean("autocorrect")
    var suggestions: Boolean get() = android.getBoolean("suggestions"); set(v) { set("suggestions", v) }
    val glide get() = android.getBoolean("glide")
    val clipboardHistory get() = android.getBoolean("clipboard_history")
    val keyPopups get() = android.getBoolean("key_popups")
    val keySound get() = android.getBoolean("key_sound")
    val nextWords get() = android.getBoolean("next_words")
    val spaceAfterWord get() = android.getBoolean("space_after_word")
    val autoCaps get() = android.getBoolean("auto_caps")
    val doubleSpace get() = android.getBoolean("double_space")
    val learnWords get() = android.getBoolean("learn_words")
    val keySymbols get() = android.getBoolean("key_symbols")
    val emojiKey get() = android.getBoolean("emoji_key")
    val ctrlKey get() = android.getBoolean("ctrl_key")
    val arrowKeys get() = android.getBoolean("arrow_keys")
    val slideWords get() = android.getBoolean("slide_words")
    /** How much of the width the full keyboard has in one-handed mode, in percent. */
    var handWidth: Int get() = android.getInt("hand_width").coerceIn(60, 95); set(v) { set("hand_width", v) }
    /** In milliseconds. */
    val holdDelay get() = when (android.getString("hold_delay")) { "short" -> 220L; "long" -> 500L; else -> 320L }
    val keyScale get() = when (android.getString("key_height")) { "low" -> 0.86f; "tall" -> 1.14f; else -> 1f }

    /** The alphabets of the full keyboard: those chosen, or those of the phone and its other keyboards. */
    val typing: List<String> get() = when (val chosen = android.getString("typing_language")) {
        "both" -> listOf("en", "ar")
        "auto" -> if ("ar" in languages) listOf("en", "ar") else listOf("en")
        else -> listOf(chosen)
    }
    /** The alphabet that was used last. */
    var typingLanguage: String
        get() = state.getString("typing", null)?.takeIf { it in typing } ?: typing.first()
        set(v) = state.edit().putString("typing", v).apply()

    /** Both alphabets, or only the one that shows. */
    fun typeBoth(on: Boolean) = set("typing_language", if (on) "both" else typingLanguage)
    /** The full keyboard's alphabet is the language that is spoken, unless Settings names one or it is not spoken at all. */
    fun speak(typed: String) {
        if (fixedLanguage == null && typed in languages) language = typed
    }

    /** Older versions saved the computer's default, a space after every dictation. Both keyboards put one where it is needed. */
    fun dropTrailingSpace() {
        if (state.getBoolean("no_trailing_space", false)) return
        if (trailingSpace) runCatching { Native.ask("set", JSONObject().put("output.trailing_space", false)) }.onFailure { return }
        state.edit().putBoolean("no_trailing_space", true).apply()
        file.reload(force = true)
    }

    /** The first versions of the full keyboard saved these, which now stand in the menu or on other keys. */
    fun calmKeyboard() {
        if (state.getBoolean("calm_keyboard", false)) return
        runCatching {
            Native.ask("set", JSONObject().put("android.number_row", false).put("android.tools_row", false)
                .put("android.emoji_key", false).put("android.ctrl_key", true))
        }.onFailure { return }
        state.edit().putBoolean("calm_keyboard", true).apply()
        file.reload(force = true)
    }

    val watchdogEnabled get() = speech.getJSONObject("watchdog").getBoolean("enabled")
    val patience get() = speech.getJSONObject("watchdog").getInt("patience_percent")

    val speech: JSONObject get() = section("speech")

    // ---- GPU failures: after two in a row this app version runs that model on the CPU. ----

    private fun gpuFailures(): JSONObject {
        val saved = runCatching { JSONObject(state.getString(GPU_FAILURES, "{}") ?: "{}") }.getOrDefault(JSONObject())
        return if (saved.optLong("version") == version) saved else JSONObject().put("version", version)
    }
    private val version by lazy { context.packageManager.getPackageInfo(context.packageName, 0).longVersionCode }

    fun gpuBlocked(file: String) = gpuFailures().optInt(file) >= 2
    val gpuError get() = gpuFailures().optString("error")

    fun gpuFailed(file: String, error: String) {
        val next = gpuFailures()
        state.edit().putString(GPU_FAILURES, next.put(file, next.optInt(file) + 1).put("error", error).toString()).apply()
    }

    /** Choosing a device again gives the GPU another chance. */
    fun forgetGpuFailures() {
        state.edit().remove(GPU_FAILURES).apply()
        ReaderWorker.forgetFailures()
    }

    fun gpuWorked(file: String) {
        val next = gpuFailures()
        if (next.has(file)) state.edit().putString(GPU_FAILURES, next.apply { remove(file); remove("error") }.toString()).apply()
    }

    val perLanguage get() = speech.optString("selection_mode") == "follow_keyboard"
    val oneShot get() = speech.optString("processing_mode") == "one_shot"

    /** The model and service for [language]. */
    fun route(language: String) = file.route(language)

    // ---- Reading aloud and text recognition ----

    private fun plans(request: JSONObject) = runCatching { Native.ask("plan", request) }.isSuccess
    /** A model on the phone or a server is ready. */
    val canRecognize get() = plans(JSONObject())
    val canRead get() = canRead(false)
    /** The same for the voice of Type to talk with [say]. */
    fun canRead(say: Boolean) = plans(JSONObject().put("warm_voice", true).put("say", say))

    /** What the floating icon reacts to. It stays as the user left it. */
    var floatCopies: Boolean get() = android.getBoolean("float_copies"); set(v) { set("float_copies", v) }
    /** What happens to a new screenshot. Only one thing at a time. */
    enum class Shots { OFF, READ, COPY; val id = name.lowercase() }
    var floatShots: Shots get() = Shots.entries.first { it.id == android.getString("float_shots") }; set(v) { set("float_shots", v.id) }

    /** The shared switch: also reads what password managers and private browser windows mark as private. */
    val readPrivate get() = section("reading").optJSONObject("privacy")?.optBoolean("read_private_copies") == true

    /** Type to talk: new words wait for those being said, instead of taking their place. */
    val finishFirst get() = section("reading").optJSONObject("say")?.optBoolean("finish_first") == true

    /** Android 17 blocks servers on the local network until the user allows them. */
    fun networkBlocked(url: String) = Build.VERSION.SDK_INT >= 37 && local(url) &&
        context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

    /** Whether a server that the settings name is blocked, for dictation, reading, text recognition or cleanup. */
    val serverBlocked get() = Regex("\"base_url\":\"((?:[^\"\\\\]|\\\\.)*)\"").findAll(file.value.toString())
        .any { networkBlocked(it.groupValues[1].replace("\\/", "/")) }

    /** The languages the user dictates in: those chosen in Settings, or else those of the phone's keyboards. */
    val languages: List<String> get() = android.getJSONArray("languages").let { all -> (0 until all.length()).map(all::getString) }
        .ifEmpty {
            // Android is asked at most every few seconds: this is read several times while the keyboard opens.
            val now = SystemClock.elapsedRealtime()
            heard?.takeIf { now - it.first < 5_000 }?.second ?: keyboardLanguages(context).also { heard = now to it }
        }

    /** One model can be told a language; otherwise the keyboard's language key decides. */
    private val fixedLanguage: String?
        get() = speech.text("transcription_language").takeIf { !perLanguage && it.isNotEmpty() && it != "auto" }

    val switchesLanguage get() = fixedLanguage == null && languages.size > 1

    var language: String
        get() = fixedLanguage ?: state.getString("language", null)?.takeIf { it in languages } ?: languages.first()
        set(v) = state.edit().putString("language", v).apply()

    /** Coming from a keyboard that changed its language changes the dictation language too. */
    fun followKeyboard() {
        val ime = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        val typed = runCatching { ime.lastInputMethodSubtype?.let(::subtypeLanguage) }.getOrNull() ?: return
        val before = state.getString("keyboard_language", null)
        if (typed == before) return
        state.edit().putString("keyboard_language", typed).apply()
        // The first sighting is not a change; keep what the user chose.
        if (before != null && typed in languages) language = typed
    }

    /** Processing seconds per audio second measured on this phone (0 = unknown). */
    var observedSpeed: Float
        get() = state.getFloat("observed_speed", 0f)
        set(v) = state.edit().putFloat("observed_speed", v).apply()

    val idleUnloadSeconds get() = speech.getInt("idle_worker_timeout_secs")

    companion object {
        // Java still reports three languages by their old codes.
        private val renamed = mapOf("iw" to "he", "in" to "id", "ji" to "yi")
        private fun primary(locale: Locale) = locale.language.let { renamed[it] ?: it }

        private fun subtypeLanguage(subtype: InputMethodSubtype): String? {
            @Suppress("DEPRECATION")
            val tag = subtype.languageTag.ifEmpty { subtype.locale.replace('_', '-') }
            return if (tag.isEmpty()) null else primary(Locale.forLanguageTag(tag)).takeIf { it in known }
        }

        /** The languages of the phone and its other keyboards, as far as there are models for them. */
        fun keyboardLanguages(context: Context): List<String> {
            val ime = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
            val keyboards = runCatching {
                ime.enabledInputMethodList.filter { it.packageName != context.packageName }
                    .flatMap { ime.getEnabledInputMethodSubtypeList(it, true) }.mapNotNull(::subtypeLanguage)
            }.getOrDefault(emptyList())
            val phone = context.resources.configuration.locales
            val spoken = keyboards.toSet() + (0 until phone.size()).map { primary(phone[it]) }
            return known.filter { it in spoken }.ifEmpty { listOf("en") }
        }

        /** The languages that some model knows. */
        val known: List<String> by lazy { Native.ask("languages").getJSONArray("ok").let { all -> (0 until all.length()).map(all::getString) } }

        /** Whether this server is on the same network rather than on the internet. */
        fun local(url: String): Boolean {
            val host = runCatching { java.net.URI(url.trim()).host }.getOrNull() ?: return false
            val ip = host.split('.').map { it.toIntOrNull() ?: -1 }
            if (ip.size != 4 || ip.any { it !in 0..255 }) return host.endsWith(".local") || '.' !in host && host != "localhost"
            return ip[0] == 10 || ip[0] == 192 && ip[1] == 168 || ip[0] == 172 && ip[1] in 16..31 ||
                ip[0] == 169 && ip[1] == 254 || ip[0] == 100 && ip[1] in 64..127
        }

        @Volatile private var heard: Pair<Long, List<String>>? = null
        private const val GPU_FAILURES = "gpu_failures"
    }
}
