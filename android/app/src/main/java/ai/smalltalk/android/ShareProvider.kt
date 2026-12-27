package ai.smalltalk.android

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import java.io.File
import java.io.OutputStream

/** Lends one prepared file, read-only, to the app the user shares it with. */
class ShareProvider : ContentProvider() {
    private fun file(uri: Uri): File? = File(folder(context!!), uri.lastPathSegment.orEmpty().substringAfterLast('/')).takeIf { it.isFile }

    override fun onCreate() = true
    override fun getType(uri: Uri) = type(uri.lastPathSegment.orEmpty())
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor? =
        file(uri)?.let { ParcelFileDescriptor.open(it, ParcelFileDescriptor.MODE_READ_ONLY) }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, args: Array<out String>?, order: String?): Cursor {
        val columns = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return MatrixCursor(columns).apply {
            file(uri)?.let { file ->
                addRow(columns.map { if (it == OpenableColumns.DISPLAY_NAME) file.name else if (it == OpenableColumns.SIZE) file.length() else null })
            }
        }
    }

    override fun insert(uri: Uri, values: ContentValues?) = null
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?) = 0
    override fun delete(uri: Uri, selection: String?, args: Array<out String>?) = 0

    companion object {
        const val AUTHORITY = "ai.smalltalk.android.share"
        private fun folder(context: Context) = File(context.cacheDir, "share")

        // Android adds an ending that does not fit the type.
        fun type(name: String) = when (name.substringAfterLast('.')) {
            "m4a" -> "audio/mp4"
            "srt" -> "application/x-subrip"
            "vtt" -> "text/vtt"
            "json" -> "application/json"
            else -> "text/plain"
        }

        /** One file at a time, in the cache: preparing the next one removes the last. */
        fun prepare(context: Context, name: String, write: (File) -> Unit): Uri {
            folder(context).deleteRecursively()
            folder(context).mkdirs()
            write(File(folder(context), name))
            return Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(name).build()
        }

        /** Saves into the phone's Downloads. Android picks a free name instead of replacing a file. */
        fun download(context: Context, name: String, write: (OutputStream) -> Unit): Pair<Uri, String> {
            val resolver = context.contentResolver
            val target = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, type(name))
                // Android puts captions into Movies when nothing is said.
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
            }) ?: error("Downloads is unavailable")
            resolver.openOutputStream(target)!!.use(write)
            return target to (resolver.query(target, arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: name)
        }
    }
}
