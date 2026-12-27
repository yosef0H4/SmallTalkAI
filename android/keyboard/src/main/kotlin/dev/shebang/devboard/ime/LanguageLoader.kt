package dev.shebang.devboard.ime

import android.content.Context
import android.os.SystemClock
import android.util.Log
import dev.shebang.devboard.dict.BlockedWords
import dev.shebang.devboard.dict.Dictionary
import dev.shebang.devboard.dict.NextWordModel
import dev.shebang.devboard.dict.NgramData
import dev.shebang.devboard.dict.PersonalSnapshot
import dev.shebang.devboard.dict.PersonalWords
import dev.shebang.devboard.dict.Suggester
import dev.shebang.devboard.dict.WordPacks
import dev.shebang.devboard.glide.GlideModel
import java.io.File
import java.io.InputStream
import java.lang.ref.SoftReference
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Loads the word list, then the n-gram data, the user's learned words and Android's user dictionary, and
 * builds a [LanguageBundle], all on one background thread. The keyboard appears immediately: suggestions
 * start when the word list arrives ([Listener.onDictionary]), glide when the bundle does ([Listener.onLanguage]).
 * [rebuild] makes a new bundle when the personal vocabulary changed.
 *
 * There is one for each alphabet in the process ([shared]). Android makes a new keyboard each time the user changes
 * to it and can keep the old one in memory for minutes, so words that belonged to a keyboard filled the memory.
 */
class LanguageLoader internal constructor(
    filesDir: File,
    private val personal: PersonalWords,
    val lang: Lang,
    private val open: (asset: String) -> InputStream,
    private val systemWords: () -> List<SystemUserDictionary.Word>,
) {
    /** Called on the loader's thread, or at once from [add]. */
    interface Listener {
        fun onDictionary(suggester: Suggester)
        fun onLanguage(bundle: LanguageBundle)
    }

    /** The thread ends when there is nothing to do: a running thread would keep all this in memory. */
    private val executor = ThreadPoolExecutor(1, 1, 5, TimeUnit.SECONDS, LinkedBlockingQueue()) { r ->
        Thread(r, "devboard-language").apply { isDaemon = true }
    }.apply { allowCoreThreadTimeOut(true) }
    private val listeners = LinkedHashSet<Listener>()
    /** The newest of each, for a keyboard that comes later. Guarded by [listeners]. */
    private var suggester: Suggester? = null
    private var bundle: LanguageBundle? = null
    /** What [bundle] was built with, besides the versions it has itself. On the loader thread. */
    private var builtSystem = emptyList<SystemUserDictionary.Word>()
    private var builtLearnWords = true
    private val started = AtomicBoolean(false)
    /** Built-in words the user removed (Settings > Learning and privacy > Built-in dictionary). */
    val removedWords = dev.shebang.devboard.dict.RemovedWords.get(filesDir)
    /** Slurs, never offered from any list ([BlockedWords]); read with the word list. */
    private var blocked = BlockedWords.NONE
    /** Which word packs are on, and the lists the user imported (Settings > Dictionaries). */
    val packs = dev.shebang.devboard.dict.WordPackStore.get(filesDir)
    /** [packs]' version the current word list reflects. */
    @Volatile
    var packsVersion = -1
        private set
    private var regular: Dictionary? = null
    private val packCache = HashMap<Int, Dictionary>()
    private val rebuildQueued = AtomicBoolean(false)
    private var base: Dictionary? = null
    private var data: NgramData? = null
    private var glideModel: GlideModel? = null
    private var nextWord: NextWordModel? = null

    /** Settings that decide what the build includes, read on the loader thread. */
    @Volatile
    var learnWords = true

    /** [listener] hears of every build from now on, and gets what is there already. */
    fun add(listener: Listener) {
        synchronized(listeners) {
            if (!listeners.add(listener)) return
            bundle?.let(listener::onLanguage) ?: suggester?.let(listener::onDictionary)
        }
        if (started.get()) executor.execute(::refresh)
    }

    fun remove(listener: Listener) = synchronized(listeners) { listeners.remove(listener) }

    /** Builds again if the words changed while no keyboard was there to notice. */
    private fun refresh() {
        val b = synchronized(listeners) { bundle } ?: return
        if (packs.version != packsVersion) return reloadBase()
        if (b.vocabularyVersion != personal.vocabularyVersion || b.removedVersion != removedWords.version ||
            builtLearnWords != learnWords || builtSystem != systemWords()
        ) rebuild()
    }

    private fun publish(words: Suggester) = synchronized(listeners) {
        suggester = words
        listeners.forEach { it.onDictionary(words) }
    }

    private fun publish(built: LanguageBundle) = synchronized(listeners) {
        bundle = built
        suggester = null
        listeners.forEach { it.onLanguage(built) }
    }

    fun ensureLoading() {
        if (!started.compareAndSet(false, true)) return
        executor.execute {
            val t0 = SystemClock.elapsedRealtime()
            blocked = runCatching { open(BlockedWords.ASSET).bufferedReader().useLines { BlockedWords.parse(it) } }
                .onFailure { Log.w(TAG, "no blocked words", it) }.getOrDefault(BlockedWords.NONE)
            val dict = loadBase()
            base = dict
            val t1 = SystemClock.elapsedRealtime()
            publish(Suggester(dict.withoutWords(removedWords.snapshot(), blocked)))
            data = open(lang.ngrams).use { NgramData.load(it) }
            glideModel = lang.glideModel?.let { asset ->
                runCatching { open(asset).use { GlideModel.load(it) } }.onFailure { Log.w(TAG, "no glide model", it) }.getOrNull()
            }
            nextWord = lang.nextWord?.let { asset ->
                runCatching { open(asset).use { NextWordModel.load(it) } }.onFailure { Log.w(TAG, "no next-word model", it) }.getOrNull()
            }
            personal.load()
            buildNow("load", t1)
            Log.i(TAG, "dictionary ${dict.size} words in ${t1 - t0} ms")
        }
    }

    /**
     * The regular words merged with the packs that are on and the user's own lists that are on (their words the
     * rest lacks). Parsed packs are kept, so turning one on or off again is quick. On the loader thread.
     */
    private fun loadBase(): Dictionary {
        packsVersion = packs.version
        val reg = regular ?: parseAsset(lang.words, WordPacks.REGULAR).also { regular = it }
        // The packs are English.
        if (lang != Lang.ENGLISH) return reg
        val parts = arrayListOf(reg)
        for (p in WordPacks.builtIn) {
            if (!packs.isEnabled(p.key)) continue
            val d = packCache[p.id] ?: runCatching { parseAsset(p.asset, p.id) }.onFailure { Log.w(TAG, "no ${p.key} pack", it) }.getOrNull()
            if (d != null) {
                packCache[p.id] = d
                parts.add(d)
            }
        }
        var merged = Dictionary.merge(parts)
        val own = packs.enabledImportedTiers().filter { merged.indexOfLower(it.first.lowercase()) < 0 }.distinctBy { it.first.lowercase() }
        if (own.isNotEmpty()) {
            merged = Dictionary.merge(listOf(merged, Dictionary.parse(own.asSequence().map { (w, t) -> "$w\t$t" }, WordPacks.IMPORTED)))
        }
        return merged
    }

    private fun parseAsset(asset: String, pack: Int): Dictionary =
        open(asset).bufferedReader(Charsets.UTF_8).useLines { Dictionary.parse(it, pack) }

    /** The word packs changed: the word list is put together again, then the bundle rebuilt. */
    fun reloadBase() {
        if (!started.get()) return
        executor.execute {
            val t0 = SystemClock.elapsedRealtime()
            base = loadBase()
            base?.let { publish(Suggester(it.withoutWords(removedWords.snapshot(), blocked))) }
            buildNow("packs", t0)
        }
    }

    /** Builds a new bundle from the current learned words; coalesces requests made while one is queued. */
    fun rebuild() {
        if (!started.get()) return
        if (!rebuildQueued.compareAndSet(false, true)) return
        executor.execute {
            rebuildQueued.set(false)
            buildNow("rebuild", SystemClock.elapsedRealtime())
        }
    }

    private fun buildNow(why: String, t0: Long) {
        val b = base ?: return
        val d = data ?: return
        val learning = learnWords
        val vocab = personal.vocabularyVersion
        val counts = personal.countsVersion
        val snapshot = if (learning) personal.snapshot().of(lang) else PersonalSnapshot.EMPTY
        val system = systemWords()
        val removedVersion = removedWords.version
        val bundle = LanguageBuilder.build(b, d, snapshot, system, vocab, counts, glideModel, nextWord, removedWords.snapshot(), removedVersion, packsVersion, blocked)
        Log.i(TAG, "$why: ${bundle.dictionary.size} words (${bundle.dictionary.size - b.size} personal or system, " +
            "${bundle.systemWords} from the system dictionary), trie ${bundle.glide.trie.nodeCount} nodes in " +
            "${SystemClock.elapsedRealtime() - t0} ms")
        builtSystem = system
        builtLearnWords = learning
        publish(bundle)
    }

    /** What was learned in one alphabet, with its share of the total. */
    private fun PersonalSnapshot.of(lang: Lang): PersonalSnapshot {
        val mine = words.filter { lang.writes(it.lower) }
        if (mine.size == words.size) return this
        val share = mine.sumOf { it.count }.toDouble() / words.sumOf { it.count }.coerceAtLeast(1)
        return PersonalSnapshot(mine, pairs, (totalTokens * share).toInt())
    }

    companion object {
        /** Soft: when memory runs out and no keyboard uses them, the words go, to be read again. */
        private val loaders = HashMap<Lang, SoftReference<LanguageLoader>>()

        fun shared(context: Context, lang: Lang): LanguageLoader = synchronized(loaders) {
            loaders[lang]?.get() ?: context.applicationContext.let { app ->
                LanguageLoader(app.filesDir, PersonalWords.get(app.filesDir), lang, app.assets::open) { SystemUserDictionary.read(app, lang.code) }
            }.also { loaders[lang] = SoftReference(it) }
        }

        /** The regular words; the packs are listed in [WordPacks]. */
        const val DICTIONARY_ASSET = WordPacks.REGULAR_ASSET
        /** Tier of a word from the user's own lists: offered and glidable, never autocorrected to. */
        /** Where an imported word without a frequency starts ([WordPackStore.IMPORTED_TIER]). */
        const val IMPORTED_TIER = dev.shebang.devboard.dict.WordPackStore.IMPORTED_TIER
        private const val TAG = "DevBoard"
    }
}
