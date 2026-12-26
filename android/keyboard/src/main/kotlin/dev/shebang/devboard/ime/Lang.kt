package dev.shebang.devboard.ime

import dev.shebang.devboard.dict.NextWordModel
import dev.shebang.devboard.dict.NgramModel
import dev.shebang.devboard.dict.WordPacks
import dev.shebang.devboard.glide.GlideModel
import dev.shebang.devboard.text.Letters

/** The alphabets the keyboard types, each with its keys and its words. */
enum class Lang(
    val code: String,
    val layout: String,
    val words: String,
    val ngrams: String,
    /** A learned reading of swipes and of what comes next: only English has them. */
    val glideModel: String?,
    val nextWord: String?,
    /** The key back to the letters, the key that changes to them, and the name on Space. */
    val letters: String,
    val short: String,
    val title: String,
) {
    ENGLISH("en", "layouts/text_qwerty.json", WordPacks.REGULAR_ASSET, NgramModel.ASSET, GlideModel.ASSET, NextWordModel.ASSET, "ABC", "EN", "English"),
    ARABIC("ar", "layouts/text_arabic.json", "dict/ar_words.txt", "dict/ar_ngrams.bin", null, null, "أبج", "ع", "العربية");

    val other get() = if (this == ENGLISH) ARABIC else ENGLISH

    /** Whether [word] is written in this alphabet. */
    fun writes(word: String) = word.any(Letters::isArabic) == (this == ARABIC)

    companion object {
        fun of(code: String) = entries.firstOrNull { it.code == code } ?: ENGLISH
    }
}
