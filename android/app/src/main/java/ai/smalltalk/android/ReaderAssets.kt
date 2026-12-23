package ai.smalltalk.android

import android.content.Context
import org.json.JSONArray
import java.io.File

/** A voice, or a text recognition model with its detector and dictionary, from the desktop catalog. */
class ReaderAsset(val id: String, val feature: String, val bytes: Long, val sha256: String, val required: List<String>,
    val archive: ModelDownload?, val files: List<Pair<String, ModelDownload>>)

/**
 * Laid out as on the desktop, because the shared workers check it: one folder for each
 * model, with a ".verified" receipt that holds the checksum from the catalog.
 */
object ReaderAssets {
    private var loaded: List<ReaderAsset>? = null

    fun all(context: Context): List<ReaderAsset> = loaded ?: read(context).also { loaded = it }

    fun find(context: Context, id: String) = all(context).firstOrNull { it.id == id }

    fun root(context: Context) = File(context.filesDir, "assets")
    fun folder(context: Context, id: String) = File(root(context), id)

    fun installed(context: Context, asset: ReaderAsset): Boolean {
        val folder = folder(context, asset.id)
        return runCatching { File(folder, RECEIPT).readText() == asset.sha256 }.getOrDefault(false) &&
            asset.required.all { File(folder, it).exists() }
    }

    fun remove(context: Context, id: String) {
        folder(context, id).deleteRecursively()
    }

    private fun read(context: Context): List<ReaderAsset> {
        val rows = JSONArray(context.assets.open("catalog/reader-assets.json").bufferedReader().use { it.readText() })
        val byId = (0 until rows.length()).map(rows::getJSONObject).associateBy { it.getString("id") }
        fun names(row: org.json.JSONObject, key: String) = row.getJSONArray(key).let { list -> (0 until list.length()).map(list::getString) }
        fun source(row: org.json.JSONObject) = ModelDownload(row.getString("url"), row.getString("sha256"))
        return byId.values.filter { it.has("feature") }.map { row ->
            val archive = row.getString("format") == "tar_bz2"
            val parts = names(row, "dependencies").mapNotNull(byId::get)
            ReaderAsset(row.getString("id"), row.getString("feature"), row.getLong("bytes") + parts.sumOf { it.getLong("bytes") },
                row.getString("sha256"), names(row, "required"), if (archive) source(row) else null,
                if (archive) emptyList() else (parts + row).map { it.getString("filename") to source(it) })
        }
    }

    const val RECEIPT = ".verified"
}
