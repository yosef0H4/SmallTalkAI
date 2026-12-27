package ai.smalltalk.android

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.inputmethod.InputMethodManager
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Callable
import java.util.concurrent.FutureTask

private val main = Handler(Looper.getMainLooper())

/** Runs [work] on the main thread and waits for it. */
fun <T> onMain(work: () -> T): T {
    if (Looper.myLooper() == Looper.getMainLooper()) return work()
    val task = FutureTask(Callable(work))
    main.post(task)
    return try {
        task.get()
    } catch (failure: java.util.concurrent.ExecutionException) {
        throw failure.cause ?: failure
    }
}

/** What the shared Rust code asks for because only Android can do it. Called from any of its threads. */
class SettingsHost(private val context: Context) {
    private val prefs by lazy { Prefs(context) }
    private val screen get() = checkNotNull(SetupActivity.current) { "The window is closed" }
    private val screenOrNull get() = SetupActivity.current
    private val ime get() = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
    private var recording: DictationTest? = null

    fun call(operation: String, body: String): String = try {
        JSONObject().put("ok", answer(operation, if (body == "null") JSONObject() else JSONObject(body)) ?: JSONObject()).toString()
    } catch (failure: Throwable) {
        JSONObject().put("error", failure.message ?: failure.javaClass.simpleName).toString()
    }

    private fun answer(operation: String, body: JSONObject): Any? = when (operation) {
        "key" -> key(body)
        "languages" -> JSONArray(Prefs.keyboardLanguages(context))
        "phone" -> state()
        "phone-language" -> java.util.Locale.getDefault().language
        "settings-changed" -> onMain { changed() }
        "unload" -> onMain { unload() }
        "test-model" -> test(body.getString("filename"))
        "subtitles" -> onMain { Subtitles.ask(context, screenOrNull, body) }
        "input-devices" -> JSONObject().put("devices", JSONArray(Recorder.inputs(context).map {
            val own = it.type == android.media.AudioDeviceInfo.TYPE_BUILTIN_MIC
            JSONObject().put("id", Recorder.id(it)).put("name", if (own) Strings(context).t("android.setup.phoneMic") else it.productName.toString())
        }))
        "dictation-preview" -> preview(body.getString("action"))
        "reader-action" -> onMain { if (body.getString("action") == "read_text") Speaker.read(context, body.getString("text")) else Speaker.stop() }
        "preview-voice" -> onMain { Speaker.read(context, body.getString("text"), body.getJSONObject("binding")) }
        "preview-voice-level" -> JSONObject().put("waveform", Native.waveform(Speaker.level, BARS))
        "reader-save-text" -> {
            val saved = ShareProvider.download(context, name(body, body.text("format").ifEmpty { "text" }.replace("text", "txt"))) { it.write(body.getString("text").toByteArray()) }.second
            JSONObject().put("path", "${Strings(context).t("android.reader.downloads")}/$saved")
        }
        "reader-save-audio" -> audio(body)
        "say-make" -> onMain { QuickSentences.make(context) }
        "platform-action" -> act(body)
        else -> error("Android cannot do $operation")
    }

    private fun key(body: JSONObject): JSONObject {
        val account = body.getString("account")
        if (body.has("key")) body.getString("key").let { if (it.isEmpty()) Keys.remove(context, account) else Keys.put(context, account, it) }
        return JSONObject().put("key", Keys.get(context, account))
    }

    private val micAllowed get() = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun state() = JSONObject().put("microphone", micAllowed)
        .put("keyboard", ime.enabledInputMethodList.any { it.packageName == context.packageName })
        .put("floating_allowed", FloatingReader.allowed(context)).put("floating_shown", FloatingReader.shown)
        .put("talk", TalkDoors.state(context)).put("say_making", QuickSentences.making ?: JSONObject.NULL)
        .put("gpu_error", prefs.gpuError.takeIf { it.isNotEmpty() }?.let { Strings(context).t("android.setup.gpuFailed", "error" to it) } ?: JSONObject.NULL)

    /** The keyboard and the reader keep a copy of the settings. */
    private fun changed() {
        val before = devices()
        prefs.file.reload(force = true)
        if (devices() != before) prefs.forgetGpuFailures()
        SetupActivity.current?.askForNetwork()
        Subtitles.changed(context)
        TalkWidget.refresh(context)
    }

    private fun devices() = Regex("\"(runtime|runtime_dir|language_runtimes|inference_device|language_devices)\":(\"[^\"]*\"|\\{[^}]*\\})")
        .findAll(prefs.file.value.toString()).map { it.value }.toList()

    private fun unload() {
        InferClient.unloadAll()
        Speaker.stop()
        Speaker.unload()
        Opener.unload()
    }

    private fun preview(action: String): JSONObject {
        val answer = JSONObject()
        when (action) {
            "start" -> {
                recording?.close()
                if (!micAllowed) {
                    onMain { screen.askForMicrophone() }
                    error(Strings(context).t("android.setup.micMissing"))
                }
                onMain { Speaker.stop() }
                recording = DictationTest(context).also { it.record() }
            }
            "stop" -> recording?.let {
                recording = null
                answer.put("text", it.finish())
            }
            "waveform" -> answer.put("waveform", Native.waveform(checkNotNull(recording).level, BARS))
            else -> {
                recording?.close()
                recording = null
            }
        }
        return answer
    }

    /** Runs one model on the sentence that comes with the app. */
    private fun test(model: String): JSONObject {
        val sound = File.createTempFile("audio-", ".pcm", context.cacheDir)
        try {
            context.assets.open("sample.wav").use { from ->
                from.skip(44)
                sound.outputStream().use(from::copyTo)
            }
            val (_, seconds) = DictationTest(context, only = model).transcribe(sound, "en")
            return JSONObject().put("audio_seconds", sound.length() / 2.0 / Recorder.RATE).put("seconds", seconds)
        } finally {
            sound.delete()
        }
    }

    private fun name(body: JSONObject, ending: String): String {
        val name = body.text("name").ifBlank { body.getString("text").trim().split(Regex("\\s+")).take(6).joinToString(" ") }
        return name.replace(Regex("[\\\\/:*?\"<>|\\p{Cntrl}]"), "_").trim('.', ' ').take(80).ifEmpty { "SmallTalkAI" } + ".$ending"
    }

    private fun audio(body: JSONObject): JSONObject {
        val done = java.util.concurrent.LinkedBlockingQueue<Result<String>>()
        onMain {
            screen.askForNotifications()
            AudioService.start(context, body.getString("text"), name(body, "m4a"), share = false, done::add)
        }
        val saved = done.take().getOrThrow()
        check(saved.isNotEmpty()) { Strings(context).t("assets.cancelled") }
        return JSONObject().put("path", "${Strings(context).t("android.reader.downloads")}/$saved")
    }

    private fun open(action: String, uri: Uri? = null) = screen.startActivity(Intent(action, uri))
    private val self get() = Uri.fromParts("package", context.packageName, null)

    private fun act(body: JSONObject): Any? = onMain {
        when (val action = body.getString("action")) {
            "ask_microphone" -> screen.askForMicrophone()
            "enable_keyboard" -> open(Settings.ACTION_INPUT_METHOD_SETTINGS)
            "choose_keyboard" -> ime.showInputMethodPicker()
            "keyboard_credit" -> open(Intent.ACTION_VIEW, Uri.parse("https://github.com/aquilaelabs/Shebang-DevBoard"))
            "forget_learned" -> {
                KeyboardIme.forget(context)
                return@onMain JSONObject().put("message_id", "win.forgotten")
            }
            "allow_floating" -> open(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, self)
            "toggle_floating" -> {
                FloatingReader.toggle(screen)
                Native.bring("changed", "", "", 2)
            }
            "open_typing_box" -> screen.startActivity(TalkActivity.intent(screen))
            "add_talk_tile" -> TalkDoors.addTile(screen)
            "add_talk_widget" -> TalkDoors.addWidget(screen)
            "toggle_talk_icon" -> {
                TalkDoors.toggleIcon(context)
                Native.bring("changed", "", "", 2)
            }
            "app_info" -> open(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, self)
            "copy_log" -> {
                (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager)
                    .setPrimaryClip(ClipData.newPlainText("SmallTalkAI log", Log.report(context, prefs)))
                return@onMain JSONObject().put("message_id", "reader.copied")
            }
            "share_log" -> share("SmallTalkAI log", Log.report(context, prefs))
            "share_text" -> share(body.text("name"), body.getString("text"))
            "open_file" -> screen.pick()
            "stop_open" -> screen.stopOpening()
            "export_config" -> screen.exportSettings()
            "import_config" -> screen.importSettings()
            "unload_models" -> unload()
            else -> error("Android cannot do $action")
        }
        null
    }

    private fun share(title: String, text: String) = screen.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
        .putExtra(Intent.EXTRA_SUBJECT, title).putExtra(Intent.EXTRA_TEXT, text), null))

    private companion object { const val BARS = 20 }
}
