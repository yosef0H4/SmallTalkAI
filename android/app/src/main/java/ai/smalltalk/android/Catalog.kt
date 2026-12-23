package ai.smalltalk.android

import android.app.Application
import android.content.Context
import org.json.JSONArray
import java.io.File

data class ModelDownload(val url: String, val sha256: String)

data class ModelVariant(
    val file: String,
    val family: String,
    val engine: String,
    val quant: String,
    val mb: Int,
    val languages: List<String>,
    val weights: ModelDownload,
    val tokenizer: ModelDownload?,
)

class SmallTalkApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        Log.crashes(this)
        Catalog.initialize(this)
    }
}

object Catalog {
    const val DEFAULT_MODEL = "cohere-transcribe-2-nano-q4_k.gguf"
    lateinit var variants: List<ModelVariant>
        private set
    lateinit var languages: List<String>
        private set

    fun initialize(context: Context) {
        val tag = Regex("\\(([a-z0-9-]+)\\)$")
        val catalogs = mutableListOf("cohere-models", "crispasr-models")
        if (File(context.applicationInfo.nativeLibraryDir, "libparakeet.so").isFile) catalogs.add("parakeet-models")
        variants = catalogs.flatMap { catalog ->
            val engine = if (catalog == "parakeet-models") "parakeet" else "crispasr"
            val rows = JSONArray(context.assets.open("catalog/$catalog.json").bufferedReader().use { it.readText() })
            (0 until rows.length()).map { index ->
                val row = rows.getJSONObject(index)
                val names = row.getJSONArray("languages")
                ModelVariant(row.getString("file"), row.getString("family"), engine, row.getString("quant"),
                    row.getInt("size_mb"), (0 until names.length()).mapNotNull { language ->
                        tag.find(names.getString(language))?.groupValues?.get(1)
                    }, ModelDownload(row.getString("url"), row.getString("sha256")),
                    row.optJSONObject("tokenizer")?.let { ModelDownload(it.getString("url"), it.getString("sha256")) })
            }
        }
        languages = variants.flatMap { it.languages }.distinct().sorted()
    }

    fun modelDir(context: Context) = File(context.filesDir, "models").apply { mkdirs() }
    fun modelFile(context: Context, file: String) = File(modelDir(context), file)
    fun tokenizerFile(model: File) = File(model.path + ".tokenizer.bin")
    fun variant(file: String) = variants.firstOrNull { it.file == file }

    fun installed(context: Context, file: String): Boolean {
        val variant = variant(file) ?: return false
        val model = modelFile(context, file)
        return model.isFile && (variant.tokenizer == null || tokenizerFile(model).isFile)
    }
}
