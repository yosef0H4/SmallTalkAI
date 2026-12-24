package ai.smalltalk.android

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.FrameLayout
import android.view.inputmethod.InputMethodManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.File
import kotlin.concurrent.thread

class SetupActivity : Activity(), Downloader.Listener {
    private lateinit var prefs: Prefs
    private lateinit var strings: Strings
    private lateinit var web: WebView
    private var tester: InferClient? = null
    private val recorder = Recorder { level -> previewLevel = level }
    @Volatile private var previewLevel = 0f
    private var previewLanguage = "en"
    private var previewRemote = false
    private var previewSession = 0L
    private var previewReply = 0
    private var error = ""
    private var notice = ""
    private var downloaded = 0L
    private var downloadTotal = 0L
    private var picking = 0
    private var shared: List<android.net.Uri> = emptyList()
    private var sharedText: String? = null
    private var sharedId = 0
    private var sharedName = ""
    private var sharedAloud = false
    private var showReader = false
    private val opener by lazy { Opener(this, prefs, strings) }
    private val ime get() = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
    private val gpuAvailable get() = packageManager.hasSystemFeature(PackageManager.FEATURE_VULKAN_HARDWARE_VERSION)
        && File(applicationInfo.nativeLibraryDir, "libggml-vulkan.so").isFile

    private val gpuInUse get() = prefs.readerUsesGpu || prefs.languages.any(prefs::usesGpu)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        prefs = Prefs(this)
        strings = Strings(this)
        web = WebView(this).apply {
            setBackgroundColor(Palette.of(this@SetupActivity, prefs).paper)
            settings.javaScriptEnabled = true
            settings.allowContentAccess = false
            settings.allowFileAccess = false
            settings.saveFormData = false
            settings.domStorageEnabled = false
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
                override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                    val url = request.url
                    val path = url.encodedPath.orEmpty()
                    if (url.scheme != "https" || url.encodedAuthority != "settings.smalltalkai.invalid" ||
                        request.method != "GET" || !ASSET_PATH.matches(path)) {
                        return missing()
                    }
                    val type = when (path.substringAfterLast('.')) {
                        "html" -> "text/html"
                        "css" -> "text/css"
                        "js" -> "application/javascript"
                        "woff2" -> "font/woff2"
                        "png" -> "image/png"
                        else -> return missing()
                    }
                    return runCatching {
                        WebResourceResponse(type, if (type.startsWith("font/") || type.startsWith("image/")) null else "UTF-8", 200, "OK",
                            mapOf("Content-Security-Policy" to CSP, "X-Content-Type-Options" to "nosniff"),
                            assets.open("settings$path"))
                    }.getOrElse { missing() }
                }
            }
            addJavascriptInterface(SettingsBridge(), "AndroidSettings")
        }
        val content = FrameLayout(this).apply {
            addView(web)
            setOnApplyWindowInsetsListener { view, insets ->
                val bars = if (android.os.Build.VERSION.SDK_INT >= 30) {
                    insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or
                        WindowInsets.Type.ime())
                } else {
                    @Suppress("DEPRECATION")
                    android.graphics.Insets.of(insets.systemWindowInsetLeft, insets.systemWindowInsetTop,
                        insets.systemWindowInsetRight, insets.stableInsetBottom)
                }
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                insets
            }
        }
        setContentView(content)
        if (savedInstanceState == null) receive(intent)
        tidy()
        web.loadUrl("https://settings.smalltalkai.invalid/index.html")
    }

    /** Something shared or opened from another app goes to the Reader page. */
    private fun receive(intent: Intent) {
        if (intent.action == READER) showReader = true
        val streams = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(stream(intent))
            Intent.ACTION_SEND_MULTIPLE -> streams(intent)
            Intent.ACTION_VIEW -> listOfNotNull(intent.data)
            else -> return
        }.filter { it.scheme == "content" && it.authority != ShareProvider.AUTHORITY }
        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        if (streams.isEmpty() && text.isNullOrBlank()) return
        shared = streams
        sharedText = text
        sharedName = if (streams.isEmpty()) intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty() else opener.name(streams.first())
        sharedAloud = intent.component?.className?.endsWith(".ShareToReader") == true
        sharedId++
    }

    @Suppress("DEPRECATION")
    private fun stream(intent: Intent): android.net.Uri? = intent.getParcelableExtra(Intent.EXTRA_STREAM)

    @Suppress("DEPRECATION")
    private fun streams(intent: Intent): List<android.net.Uri> =
        intent.getParcelableArrayListExtra<android.net.Uri>(Intent.EXTRA_STREAM).orEmpty()

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receive(intent)
        publish()
    }

    private fun missing() = WebResourceResponse("text/plain", "UTF-8", 404, "Not Found", emptyMap(),
        ByteArrayInputStream(ByteArray(0)))

    override fun onResume() {
        super.onResume()
        visible = true
        Downloader.listener = this
        publish()
        askNetwork.run()
    }

    /** Waits until an address has been typed, and asks once each time the app is opened. */
    private val askNetwork = Runnable {
        if (visible && !askedNetwork && prefs.serverBlocked) requestNetwork()
    }
    private var askedNetwork = false

    private fun requestNetwork() {
        askedNetwork = true
        requestPermissions(arrayOf(Manifest.permission.ACCESS_LOCAL_NETWORK), NETWORK)
    }

    private fun serverChanged() {
        web.removeCallbacks(askNetwork)
        web.postDelayed(askNetwork, 2000)
    }

    override fun onPause() {
        Downloader.listener = null
        if (previewSession != 0L) endPreview()
        super.onPause()
        visible = false
    }

    override fun onDestroy() {
        endPreview()
        web.removeJavascriptInterface("AndroidSettings")
        web.destroy()
        super.onDestroy()
    }

    inner class SettingsBridge {
        @JavascriptInterface
        fun send(json: String) {
            if (json.length > 8_000_000) return
            runOnUiThread {
                if (isDestroyed) return@runOnUiThread
                val request = runCatching { JSONObject(json) }.getOrNull() ?: return@runOnUiThread
                if (request.has("request")) {
                    val id = request.getInt("request")
                    runCatching { answer(id, request.getString("action"), request.getJSONObject("body")) }
                        .onFailure { reply(id, error = strings.t("android.setup.invalidSettings")) }
                    return@runOnUiThread
                }
                if (request.optString("action") == "saveConfig") {
                    // The page already shows these values.
                    val failed = prefs.gpuError
                    val look = prefs.theme to prefs.uiLanguage
                    runCatching { prefs.saveConfig(request.getJSONObject("body")) }
                    serverChanged()
                    if (prefs.theme to prefs.uiLanguage != look) {
                        strings = Strings(this@SetupActivity)
                        publish()
                    } else if (prefs.gpuError != failed) publish()
                    return@runOnUiThread
                }
                error = ""
                runCatching { action(request) }.onFailure {
                    error = strings.t("android.setup.invalidSettings")
                }
                publish()
            }
        }
    }

    private fun publish() {
        if (!::web.isInitialized || isDestroyed) return
        val palette = Palette.of(this, prefs)
        (web.parent as? View)?.setBackgroundColor(palette.paper)
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            val mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (palette == Palette.light) mask else 0, mask)
        }
        val models = JSONArray()
        for (model in Catalog.variants) models.put(JSONObject()
            .put("file", model.file).put("family", model.family).put("engine", model.engine).put("quant", model.quant).put("mb", model.mb)
            .put("languages", JSONArray(model.languages))
            .put("installed", Catalog.installed(this, model.file)))
        val readerAssets = JSONArray()
        for (asset in ReaderAssets.all(this)) readerAssets.put(JSONObject().put("id", asset.id).put("bytes", asset.bytes)
            .put("installed", ReaderAssets.installed(this, asset)))
        val state = JSONObject()
            .put("readerAssets", readerAssets).put("reader", prefs.reader).put("readerRevision", prefs.readerRevision)
            .put("readOnOpen", prefs.readOnOpen).put("extracting", Downloader.extracting)
            .put("shared", if (sharedId == 0) JSONObject.NULL else JSONObject().put("id", sharedId).put("name", sharedName).put("aloud", sharedAloud))
            .put("showReader", showReader).put("cleanupKey", prefs.hasKey("cleanup"))
            .put("labels", strings.webLabels())
            .put("lang", if (strings.arabic) "ar" else "en")
            .put("mic", checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
            .put("keyboard", ime.enabledInputMethodList.any { it.packageName == packageName })
            .put("floatingAllowed", FloatingReader.allowed(this)).put("floating", FloatingReader.shown)
            .put("models", models).put("languages", JSONArray(prefs.languages)).put("allLanguages", JSONArray(Prefs.allLanguages))
            .put("config", JSONObject(prefs.config.toString()).put("speech", prefs.speech)).put("speechRevision", prefs.speechRevision)
            .put("downloading", Downloader.active).put("queued", JSONArray(Downloader.queued))
            .put("downloadedBytes", downloaded).put("downloadTotalBytes", downloadTotal)
            .put("error", error).put("notice", notice)
            .put("theme", prefs.theme).put("light", Palette.of(this, prefs) == Palette.light)
            .put("gpu", gpuAvailable).put("gpuError", if (gpuInUse && prefs.gpuError.isNotEmpty())
                strings.t("android.setup.gpuFailed", "error" to prefs.gpuError) else "")
            .put("talkMode", prefs.talkMode).put("autoStart", prefs.autoStart).put("autoReturn", prefs.autoReturn).put("haptics", prefs.haptics)
            .put("moveByWords", prefs.moveByWords).put("deleteWords", prefs.deleteWords)
        notice = ""
        showReader = false
        web.evaluateJavascript("window.receiveSettings?.(JSON.parse(" + JSONObject.quote(state.toString()) + "))", null)
    }

    private fun action(request: JSONObject) {
        val value = request.optString("value")
        val enabled = request.optBoolean("value")
        when (request.getString("action")) {
            "read" -> Unit
            "mic" -> requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            "enableKeyboard" -> startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
            "appInfo" -> startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", packageName, null)))
            "floating" -> if (FloatingReader.allowed(this)) FloatingReader.toggle(this)
                else startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, android.net.Uri.fromParts("package", packageName, null)))
            "chooseKeyboard" -> ime.showInputMethodPicker()
            "download" -> Catalog.variant(value)?.let { model ->
                if (!Catalog.installed(this, model.file)) {
                    if (Downloader.active == null) {
                        downloaded = 0
                        downloadTotal = 0
                    }
                    Downloader.start(this, model)
                }
            }
            "downloadReader" -> ReaderAssets.find(this, value)?.let { if (!ReaderAssets.installed(this, it)) Downloader.start(this, it) }
            "removeReader" -> if (Downloader.active != value) ReaderAssets.find(this, value)?.let {
                Speaker.stop()
                ReaderAssets.remove(this, it.id)
            }
            "readOnOpen" -> prefs.readOnOpen = enabled
            "cancelDownload" -> Downloader.cancel(value)
            "addLanguage" -> prefs.addLanguage(value)
            "removeLanguage" -> prefs.removeLanguage(value)
            "removeModel" -> if (Downloader.active != value) Catalog.variant(value)?.let { prefs.removeModel(it.file) }
            "unload" -> {
                InferClient.unloadAll()
                Speaker.unload()
                Opener.unload()
                notice = strings.t("api.modelsUnloaded")
            }
            "reset" -> {
                prefs.reset(value)
                notice = strings.t("android.setup.resetDone")
            }
            "copyLog" -> {
                (getSystemService(CLIPBOARD_SERVICE) as ClipboardManager)
                    .setPrimaryClip(ClipData.newPlainText("SmallTalkAI log", Log.report(this, prefs)))
                notice = strings.t("android.setup.logCopied")
            }
            "shareLog" -> startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
                .putExtra(Intent.EXTRA_SUBJECT, "SmallTalkAI log").putExtra(Intent.EXTRA_TEXT, Log.report(this, prefs)), null))
            "talkMode" -> if (value in listOf("both", "toggle", "hold")) prefs.talkMode = value
            "autoStart" -> prefs.autoStart = enabled
            "autoReturn" -> prefs.autoReturn = enabled
            "haptics" -> prefs.haptics = enabled
            "moveByWords" -> prefs.moveByWords = enabled
            "deleteWords" -> prefs.deleteWords = enabled
        }
    }

    // ---- Requests the desktop answers in its Settings server ----

    private fun answer(id: Int, name: String, body: JSONObject) {
        when (name) {
            "inputDevices" -> reply(id, JSONObject().put("devices", JSONArray(Recorder.inputs(this).map {
                JSONObject().put("id", Recorder.id(it)).put("name", if (it.type == android.media.AudioDeviceInfo.TYPE_BUILTIN_MIC)
                    strings.t("android.setup.phoneMic") else it.productName.toString())
            })))
            "saveConfig" -> {
                prefs.saveConfig(body)
                reply(id, JSONObject())
            }
            "keyboardLanguages" -> reply(id, JSONObject().put("available", true).put("message", "")
                .put("languages", JSONArray(prefs.languages.map { JSONObject().put("id", it).put("name", it) })))
            "key" -> {
                val slot = body.getString("slot")
                if (body.optBoolean("clear")) prefs.saveKey(slot, "")
                else if (body.optString("value").isNotBlank()) prefs.saveKey(slot, body.getString("value"))
                reply(id, JSONObject().put("saved", prefs.hasKey(slot)))
            }
            "discover" -> discover(id, body.getString("base_url"), body.optString("api_key"), body.optString("key_slot", "stt"))
            "preview" -> preview(id, body)
            "readerKeys" -> reply(id, JSONObject().put("speech", prefs.hasKey("speech")).put("ocr", prefs.hasKey("ocr"))
                .put("stt", prefs.hasKey("stt")).put("cleanup", prefs.hasKey("cleanup")))
            "cleanup" -> cleanup(id, body)
            "saveReader" -> {
                prefs.saveReader(body.getJSONObject("config"))
                serverChanged()
                reply(id, JSONObject())
            }
            "readerStatus" -> reply(id, JSONObject().put("status", JSONObject().put("state", Speaker.state.name.lowercase())
                .put("sentence_text", Speaker.sentence).put("error", Speaker.error))
                .put("making", if (AudioService.busy) JSONObject().put("done", AudioService.done).put("total", AudioService.total) else JSONObject.NULL))
            "readerAction" -> {
                when (body.getString("action")) {
                    "read_text" -> {
                        if (!prefs.canRead) return reply(id, error = strings.t("android.reader.noVoice"))
                        Speaker.read(this, body.getString("text"))
                    }
                    "pause" -> Speaker.pause()
                    "resume" -> Speaker.resume()
                    "stop" -> Speaker.stop()
                    "next" -> Speaker.skip(this, 1)
                    "previous" -> Speaker.skip(this, -1)
                    else -> error("unknown reader action")
                }
                reply(id, JSONObject())
            }
            "previewVoice" -> {
                val config = prefs.reader
                val speech = config.optJSONObject("speech") ?: JSONObject().also { config.put("speech", it) }
                speech.put("selection", JSONObject().put("mode", "single_model").put("single", body.getJSONObject("binding")))
                Speaker.read(this, body.getString("text"), config) { error ->
                    reply(id, if (error == null) JSONObject() else null, error?.replace("cancelled", strings.t("notice.cancelled")))
                }
            }
            "previewVoiceLevel" -> reply(id, JSONObject().put("waveform", Native.waveform(Speaker.level, 10)))
            "openShared" -> {
                val files = shared
                val text = sharedText
                shared = emptyList()
                sharedText = null
                when {
                    files.isNotEmpty() -> openFiles(id, files)
                    text != null -> reply(id, JSONObject().put("name", sharedName).put("text", text))
                    else -> reply(id, JSONObject().put("name", "").put("text", JSONObject.NULL))
                }
            }
            "openFile" -> {
                if (picking != 0) reply(picking, JSONObject().put("text", JSONObject.NULL))
                picking = id
                startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                    .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("text/*", "image/*", "audio/*", "video/*", "application/ogg",
                        "application/json", "application/x-subrip")), PICK)
            }
            "saveText" -> export(id) {
                val bytes = body.getString("text").toByteArray()
                saved(ShareProvider.download(this, fileName(body.getString("name"))) { it.write(bytes) }.second)
            }
            "shareText" -> export(id) {
                val bytes = body.getString("text").toByteArray()
                offer(ShareProvider.prepare(this, fileName(body.getString("name"))) { it.writeBytes(bytes) })
            }
            "saveAudio", "shareAudio" -> {
                val share = name == "shareAudio"
                if (!prefs.canRead) return reply(id, error = strings.t("android.reader.noVoice"))
                // Only for the progress notification; the file is made either way.
                if (android.os.Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
                    requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 3)
                AudioService.start(applicationContext, body.getString("text"), fileName(body.getString("name") + ".m4a"), share) { made ->
                    reply(id, made.getOrNull()?.let { if (it.isEmpty() || share) JSONObject().put("path", "") else saved(it) },
                        made.exceptionOrNull()?.let { it.message ?: it.toString() })
                }
            }
            "cancelAudio" -> {
                AudioService.cancel()
                reply(id, JSONObject())
            }
            else -> error("unknown request")
        }
    }

    /** Prepares a file away from the screen, then answers the page. */
    private fun export(id: Int, work: () -> JSONObject) = Opener.background.execute {
        val result = runCatching(work)
        runOnUiThread { reply(id, result.getOrNull(), result.exceptionOrNull()?.let { it.message ?: it.toString() }) }
    }

    private fun saved(name: String) = JSONObject().put("path", "${strings.t("android.reader.downloads")}/$name")

    private fun offer(file: android.net.Uri): JSONObject {
        runOnUiThread {
            startActivity(AudioService.share(file))
        }
        return JSONObject()
    }

    /** Working files are deleted after use; this removes what a crash or a finished share left. */
    private fun tidy() = Opener.background.execute {
        val old = System.currentTimeMillis() - 60 * 60 * 1000
        cacheDir.walk().maxDepth(2).filter { it.isFile && it.lastModified() < old &&
            (it.parentFile?.name in setOf("share", "capture") || it.name.startsWith("audio-") || it.name.startsWith("speech-") || it.name.startsWith("dictation-"))
        }.toList().forEach { it.delete() }
    }

    private fun fileName(name: String) = name.replace(Regex("[\\\\/:*?\"<>|\\p{Cntrl}]"), "_").trim('.', ' ').let { if (it.length > 120) it.take(100) + it.takeLast(4) else it }.ifEmpty { "SmallTalkAI.txt" }

    private fun openFiles(id: Int, files: List<android.net.Uri>) = Opener.background.execute {
        val opened = runCatching { opener.open(files) }
        opened.exceptionOrNull()?.let { Log.add(this, "Opening a file failed: ${it.javaClass.simpleName}") }
        runOnUiThread {
            reply(id, opened.getOrNull()?.let { JSONObject().put("name", it.name).put("text", it.text).putOpt("extracted", it.extracted) },
                opened.exceptionOrNull()?.let { it.message ?: it.toString() })
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        super.onActivityResult(request, result, data)
        if (request != PICK || picking == 0) return
        val id = picking
        picking = 0
        val several = data?.clipData
        val files = if (several != null) (0 until several.itemCount).mapNotNull { several.getItemAt(it).uri } else listOfNotNull(data?.data)
        if (files.isEmpty()) reply(id, JSONObject().put("text", JSONObject.NULL)) else openFiles(id, files)
    }

    private fun reply(id: Int, result: JSONObject? = null, error: String? = null) {
        if (isDestroyed) return
        val value = result?.let { "JSON.parse(${JSONObject.quote(it.toString())})" } ?: "null"
        web.evaluateJavascript("window.receiveReply?.($id, $value, ${error?.let(JSONObject::quote) ?: "null"})", null)
    }

    /** The Text cleanup page's buttons. The page sends its config with each of them. */
    private fun cleanup(id: Int, body: JSONObject) {
        val config = body.getJSONObject("config").getJSONObject("cleanup")
        val server = Cleanup.server(prefs, config)
        when (val action = body.getString("action")) {
            "save_api_key", "delete_api_key" -> {
                val save = action == "save_api_key"
                if (save && !server.valid) return reply(id, error = strings.t("android.setup.invalidSettings"))
                prefs.saveConfig(body.getJSONObject("config"))
                prefs.saveKey("cleanup", if (save) body.getString("secret") else "")
                reply(id, JSONObject().put("message", strings.t(if (save) "api.keySaved" else "api.keyRemoved")))
            }
            "list_models", "test" -> {
                if (prefs.networkBlocked(server.url)) requestNetwork()
                thread(name = "cleanup-settings") {
                    val result = runCatching {
                        if (action == "test") JSONObject().put("message", strings.t("api.testPassed"))
                            .put("result", JSONObject().put("text", Cleanup.clean(prefs, config, body.getString("transcript"))))
                        else JSONObject().put("message", strings.t("api.modelsRefreshed")).put("models", server.models(null))
                    }
                    runOnUiThread {
                        reply(id, result.getOrNull(), result.exceptionOrNull()?.let {
                            if (action == "test") Cleanup.explain(strings, config, it) else strings.t("android.setup.discoveryFailed")
                        })
                    }
                }
            }
            else -> error("unknown cleanup action")
        }
    }

    private fun discover(id: Int, url: String, key: String, slot: String) {
        val server = RemoteSpeech(url, "", key.trim().ifEmpty { prefs.keyFor(slot, url) })
        if (!server.valid) return reply(id, error = strings.t("android.setup.invalidSettings"))
        if (prefs.networkBlocked(url)) {
            requestNetwork()
            return reply(id, error = strings.t("android.network.blocked"))
        }
        thread(name = "discover-models") {
            val result = runCatching { JSONObject().put("models", server.models(when { slot == "ocr" -> "ocr"; slot == "speech" || slot.startsWith("tts.") -> "tts"; else -> "stt" })).put("voices", JSONArray()) }.getOrNull()
            runOnUiThread { reply(id, result, if (result == null) strings.t("android.setup.discoveryFailed") else null) }
        }
    }

    /** "Record" on a model card: records, then transcribes with that card's local model. */
    private fun preview(id: Int, body: JSONObject) {
        val session = body.getLong("session_id")
        when (body.getString("action")) {
            "start" -> {
                endPreview()
                if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                    requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
                    return reply(id, error = strings.t("android.setup.micMissing"))
                }
                if (!recorder.start(this, prefs)) return reply(id, error = strings.t("notice.noMicrophone"))
                previewLanguage = body.getString("language").takeIf { it != "single" } ?: prefs.language
                previewSession = session
                web.keepScreenOn = true
                // The box on the General page works like dictation; a model card tests its local model.
                previewRemote = body.optBoolean("dictate")
                tester = (if (previewRemote) InferClient(this, prefs, previewListener)
                    else InferClient(this, prefs, previewListener, TestInferService::class.java, cpuFallback = false))
                    .also { it.prepare(allowRemote = previewRemote, language = previewLanguage) }
                reply(id, JSONObject())
            }
            "waveform" -> if (session == previewSession && recorder.active)
                reply(id, JSONObject().put("waveform", Native.waveform(previewLevel, 10)))
                else reply(id, error = "")
            "stop" -> {
                check(session == previewSession)
                previewSession = 0
                val pcm = recorder.stop()
                if (pcm.size < Recorder.RATE / 3) {
                    reply(id, error = strings.t("notice.recordingShort"))
                    return endPreview()
                }
                previewReply = id
                tester?.transcribe(1, pcm, previewLanguage, allowRemote = previewRemote)
            }
            else -> {
                if (session == previewSession) endPreview()
                reply(id, JSONObject())
            }
        }
    }

    private fun finishPreview(text: String?, error: String? = null) {
        val id = previewReply
        if (id == 0) return
        previewReply = 0
        reply(id, text?.let { JSONObject().put("text", it) }, error)
        endPreview()
        publish()
    }

    private fun endPreview() {
        recorder.cancel()
        previewSession = 0
        web.keepScreenOn = false
        val id = previewReply
        previewReply = 0
        if (id != 0) reply(id, error = strings.t("notice.cancelled"))
        tester?.dropPending()
        tester?.unload()
        tester = null
    }

    private val previewListener = object : InferClient.Listener {
        override fun onModelLoading() {}
        override fun onModelReady(loadMs: Long) {}
        override fun onModelUnloaded() {}
        override fun onModelFailed(error: String) = finishPreview(null, strings.dictationError(error))
        override fun onTranscript(session: Int, text: String) = finishPreview(text)
        override fun onTranscriptFailed(session: Int, error: String) = finishPreview(null, strings.dictationError(error))
        override fun onCountdown(phase: Int, secondsLeft: Int?) {}
        override fun onStuck(phase: Int, seconds: Int) = finishPreview(null,
            strings.t(if (phase == 0) "notice.modelStuckStopped" else "notice.workerStuckStopped", "seconds" to seconds))
    }

    override fun onProgress(file: String, done: Long, total: Long) {
        downloaded = done
        downloadTotal = total
        publish()
    }

    override fun onFinished(file: String, error: String?) {
        this.error = error.orEmpty()
        publish()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        publish()
    }

    companion object {
        /** Whether the page is on screen, so finished work shows there instead of in a notification. */
        var visible = false
            private set
        const val READER = "ai.smalltalk.android.READER"
        private const val PICK = 2
        private const val NETWORK = 4
        private val ASSET_PATH = Regex("/(?:assets/)?[A-Za-z0-9_.-]+")
        private const val CSP = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self'; " +
            "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    }
}
