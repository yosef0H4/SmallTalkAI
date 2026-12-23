package ai.smalltalk.android

import android.content.Context
import android.os.Handler
import android.os.Looper
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

private class Download(val file: String, val install: () -> Unit)

/** Resumable model download with SHA-256 verification (same hashes as the desktop catalog). */
object Downloader {
    interface Listener {
        fun onProgress(file: String, done: Long, total: Long)
        fun onFinished(file: String, error: String?)
    }

    private val main = Handler(Looper.getMainLooper())
    @Volatile var active: String? = null
        private set
    @Volatile private var cancelled = false
    var listener: Listener? = null
    /** Chosen while another download runs. Main thread only. */
    private val waiting = ArrayDeque<Download>()
    val queued get() = waiting.map { it.file }

    /** Unpacking a voice reports no byte count. */
    @Volatile var extracting = false
        private set

    fun start(context: Context, variant: ModelVariant) = start(Download(variant.file) {
        val target = Catalog.modelFile(context, variant.file)
        variant.tokenizer?.let { download(variant.file, it, Catalog.tokenizerFile(target), false) }
        download(variant.file, variant.weights, target, true)
        check(!cancelled) { "cancelled" }
        Prefs(context).adoptModel(variant.file)
    })

    fun start(context: Context, asset: ReaderAsset) = start(Download(asset.id) {
        val folder = ReaderAssets.folder(context, asset.id).apply { mkdirs() }
        // The partial archive survives here, so an interrupted download resumes.
        val archive = File(folder, "download")
        asset.archive?.let { source ->
            download(asset.id, source, archive, true)
            extracting = true
            main.post { listener?.onProgress(asset.id, 0, 0) }
            Native.unpack(archive.path, folder.path, asset.required.joinToString("\n"))?.let { error(it) }
        }
        for ((name, source) in asset.files) download(asset.id, source, File(folder, name), true)
        check(!cancelled) { "cancelled" }
        File(folder, ReaderAssets.RECEIPT).writeText(asset.sha256)
        archive.delete()
        Prefs(context).adoptReaderModel(asset)
    })

    private fun start(job: Download) {
        if (active == job.file || waiting.any { it.file == job.file }) return
        if (active != null) {
            waiting.add(job)
            return
        }
        active = job.file
        cancelled = false
        extracting = false
        Thread({
            val error = runCatching {
                job.install()
            }.exceptionOrNull()?.let { it.message ?: it.toString() }
            main.post {
                active = null
                extracting = false
                waiting.removeFirstOrNull()?.let(::start)
                listener?.onFinished(job.file, error)
            }
        }, "smalltalkai-download").start()
    }

    fun cancel(file: String) {
        if (!waiting.removeAll { it.file == file } && active == file) cancelled = true
    }

    private fun download(file: String, asset: ModelDownload, target: File, report: Boolean) {
        if (target.isFile) return
        val part = File(target.path + ".part")
        // A phone changes networks all the time. Carry on from what is already here.
        var tries = 0
        while (true) {
            val before = part.length()
            try {
                fetch(file, asset.url, part, report)
                break
            } catch (failure: IOException) {
                if (cancelled) error("cancelled")
                if (part.length() > before) tries = 0
                if (++tries > 5) throw failure
                Thread.sleep(1000L * tries)
            }
        }
        check(!cancelled) { "cancelled" }
        verify(asset.sha256, part, target)?.let { error(it) }
    }

    private fun fetch(file: String, address: String, part: File, report: Boolean) {
        var url = URL(address)
        var redirects = 0
        while (true) {
            val have = if (part.exists()) part.length() else 0L
            require(url.protocol == "https") { "Model downloads require HTTPS" }
            val connection = url.openConnection() as HttpURLConnection
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 20_000
            connection.readTimeout = 30_000
            if (have > 0) connection.setRequestProperty("Range", "bytes=$have-")
            val code = connection.responseCode
            if (code in 300..399) {
                val location = connection.getHeaderField("Location") ?: error("redirect without a location")
                url = URL(url, location)
                connection.disconnect()
                if (++redirects > 8) error("too many redirects")
                continue
            }
            if (code == 416) return // already complete
            if (code != 200 && code != 206) error("HTTP $code")
            val append = code == 206
            val total = (if (append) have else 0L) + connection.contentLengthLong.coerceAtLeast(0)
            var done = if (append) have else 0L
            var lastPost = 0L
            connection.inputStream.use { input ->
                FileOutputStream(part, append).use { output ->
                    val buffer = ByteArray(256 * 1024)
                    while (true) {
                        if (cancelled) error("cancelled")
                        val read = input.read(buffer)
                        if (read < 0) break
                        output.write(buffer, 0, read)
                        done += read
                        val now = System.currentTimeMillis()
                        if (report && now - lastPost > 200) {
                            lastPost = now
                            val d = done
                            main.post { listener?.onProgress(file, d, total) }
                        }
                    }
                }
            }
            return
        }
    }

    private fun verify(sha256: String, part: File, target: File): String? {
        val digest = MessageDigest.getInstance("SHA-256")
        part.inputStream().use { input ->
            val buffer = ByteArray(1024 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                digest.update(buffer, 0, read)
            }
        }
        val hex = digest.digest().joinToString("") { "%02x".format(it) }
        if (hex != sha256) {
            part.delete()
            return "checksum mismatch; download again"
        }
        return if (part.renameTo(target)) null else "could not save the model"
    }
}
