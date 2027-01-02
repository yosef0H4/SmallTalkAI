package ai.smalltalk.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowInsetsController
import dev.rune.RuneActivity
import org.json.JSONObject
import java.io.File

/** The Settings window, which is the same Rust program as on a computer. This adds permissions and files. */
class SetupActivity : RuneActivity() {
    private val prefs by lazy { Prefs(this) }
    private val opener by lazy { Opener(this, prefs, Strings(this)) { Native.bring("progress", "", "$it", 2) } }

    override fun nativeLibraryName() = "smalltalkai_android"

    override fun onCreate(savedInstanceState: Bundle?) {
        current = this
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) receive(intent)
        tidy()
    }

    /** The window's own colour until Rust has drawn it. */
    override fun createSplashView() = View(this).apply { setBackgroundColor(Palette.of(this@SetupActivity, Prefs(this@SetupActivity)).face) }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) window.decorView.post(::lightIcons)
    }

    /** The clock and the battery are on blue in both themes. */
    private fun lightIcons() {
        if (Build.VERSION.SDK_INT >= 30) window.insetsController?.setSystemBarsAppearance(0, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        window.decorView.post(::lightIcons)
    }

    override fun onResume() {
        super.onResume()
        current = this
        visible = true
        // Permissions, the keyboard and the floating reader change outside of this window.
        changed()
        askForNetwork()
    }

    override fun onPause() {
        super.onPause()
        visible = false
    }

    override fun onDestroy() {
        if (current === this) current = null
        super.onDestroy()
    }

    private fun changed() = Native.bring("changed", "", "", 2)

    // ---- Permissions ----

    private fun allowed(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    fun askForMicrophone() = requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), PERMISSION)

    /** Only for the progress of an audio file, which is made either way. */
    fun askForNotifications() {
        if (Build.VERSION.SDK_INT >= 33 && !allowed(Manifest.permission.POST_NOTIFICATIONS))
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), PERMISSION)
    }

    private var askedNetwork = false
    /** Android 17 asks before an app may reach a server at home. Asked once each time the app is opened. */
    fun askForNetwork() {
        if (!visible || askedNetwork || !prefs.serverBlocked) return
        askedNetwork = true
        requestPermissions(arrayOf(Manifest.permission.ACCESS_LOCAL_NETWORK), PERMISSION)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        val microphone = permissions.indexOf(Manifest.permission.RECORD_AUDIO)
        // Android asks only twice. After that its button would do nothing, so go where it can be allowed.
        if (microphone >= 0 && grantResults[microphone] != PackageManager.PERMISSION_GRANTED && !shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO))
            runCatching { startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))) }
        changed()
    }

    // ---- Files from other apps and from the file picker ----

    override fun dispatchShareIntent(intent: Intent?) = false
    override fun dispatchViewIntent(intent: Intent?) = false

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receive(intent)
    }

    private fun receive(intent: Intent) {
        if (intent.action == KEYBOARD) Native.bring("keyboard", "", "", 2)
        if (intent.action == MODELS) Native.bring("models", "", "", 2)
        if (intent.action == OCR_MODELS) Native.bring("ocr-models", "", "", 2)
        if (intent.action == VOICES) Native.bring("voices", "", "", 2)
        if (intent.action == TALK) Native.bring("talk", "", "", 2)
        if (intent.action == SENTENCES) Native.bring("sentences", "", "", 2)
        if (intent.action == READER) Native.bring("show", "", "", 2)
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val streams = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(stream(intent))
            Intent.ACTION_SEND_MULTIPLE -> streams(intent)
            Intent.ACTION_VIEW -> listOfNotNull(intent.data)
            else -> return
        }.filter { it.scheme == "content" && it.authority != ShareProvider.AUTHORITY }
        val aloud = if (intent.component?.className?.endsWith(".ShareToReader") == true) 1 else 0
        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        if (streams.isNotEmpty()) open(streams, aloud)
        else if (!text.isNullOrBlank()) Native.bring("text", intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty(), text, aloud)
    }

    @Suppress("DEPRECATION")
    private fun stream(intent: Intent): Uri? = intent.getParcelableExtra(Intent.EXTRA_STREAM)

    @Suppress("DEPRECATION")
    private fun streams(intent: Intent): List<Uri> = intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()

    /** [aloud] is 0 for no, 1 for yes, and 2 when the setting decides. */
    private fun open(files: List<Uri>, aloud: Int) {
        Native.bring("opening", "", "", 2)
        Opener.background.execute {
            runCatching { opener.open(files) }.onSuccess {
                Native.bring(if (it.timed == null) "text" else "transcript", it.name, it.timed ?: it.text, if (aloud == 2 && it.extracted == "audio") 0 else aloud)
            }.onFailure {
                Log.add(this, "Opening a file failed: ${it.javaClass.simpleName}")
                Native.bring("problem", "", it.message ?: it.toString(), 2)
            }
        }
    }

    fun stopOpening() = opener.stop()

    private fun document(action: String, type: String) = Intent(action).addCategory(Intent.CATEGORY_OPENABLE).setType(type)

    @Suppress("DEPRECATION")
    fun pick() = startActivityForResult(document(Intent.ACTION_OPEN_DOCUMENT, "*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("text/*", "image/*", "audio/*", "video/*", "application/ogg", "application/json", "application/x-subrip")), PICK)

    @Suppress("DEPRECATION")
    fun exportSettings() = startActivityForResult(document(Intent.ACTION_CREATE_DOCUMENT, "application/json")
        .putExtra(Intent.EXTRA_TITLE, "smalltalkai-config.json"), EXPORT)

    @Suppress("DEPRECATION")
    fun importSettings() = startActivityForResult(document(Intent.ACTION_OPEN_DOCUMENT, "*/*")
        .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/json", "text/*", "application/octet-stream")), IMPORT)

    private fun move(file: Uri, export: Boolean) = Opener.background.execute {
        runCatching {
            val config = File(filesDir, "config.json")
            if (export) contentResolver.openOutputStream(file, "wt")!!.use { to -> config.inputStream().use { it.copyTo(to) } } else {
                val bytes = contentResolver.openInputStream(file)!!.use { it.readNBytes(LARGEST + 1) }
                check(bytes.size <= LARGEST) { Strings(this).t("android.reader.cannotOpen") }
                Native.ask("import", JSONObject().put("text", bytes.decodeToString()))
                prefs.file.reload(force = true)
            }
        }.onFailure { Native.bring("problem", "", it.message ?: it.toString(), 2) }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        when (requestCode) {
            EXPORT, IMPORT -> data?.data?.let { move(it, requestCode == EXPORT) }
            PICK -> {
                val several = data?.clipData
                val files = if (several != null) (0 until several.itemCount).mapNotNull { several.getItemAt(it).uri } else listOfNotNull(data?.data)
                if (files.isNotEmpty()) open(files, 2)
            }
        }
    }

    /** Working files are deleted after use; this removes what a crash or a finished share left. */
    private fun tidy() = Opener.background.execute {
        val old = System.currentTimeMillis() - 60 * 60 * 1000
        cacheDir.walk().maxDepth(2).filter { it.isFile && it.lastModified() < old &&
            (it.parentFile?.name in setOf("share", "capture") || listOf("audio-", "speech-", "dictation-").any(it.name::startsWith))
        }.toList().forEach { it.delete() }
    }

    companion object {
        var current: SetupActivity? = null
            private set
        /** Whether the window is on screen, so finished work shows there instead of in a notification. */
        var visible = false
            private set
        /** Opens the keyboard's page. */
        const val KEYBOARD = "ai.smalltalk.android.KEYBOARD"
        /** Opens the speech models. */
        const val MODELS = "ai.smalltalk.android.MODELS"
        const val OCR_MODELS = "ai.smalltalk.android.OCR_MODELS"
        const val VOICES = "ai.smalltalk.android.VOICES"
        /** Opens the page of Type to talk. */
        const val TALK = "ai.smalltalk.android.TALK"
        const val SENTENCES = "ai.smalltalk.android.SENTENCES"
        const val READER = "ai.smalltalk.android.READER"
        private const val LARGEST = 1 shl 20
        // Rune keeps the numbers from 1000 up for itself.
        private const val PERMISSION = 1
        private const val PICK = 2
        private const val EXPORT = 5
        private const val IMPORT = 6
    }
}
