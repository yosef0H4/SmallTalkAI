package dev.shebang.devboard.dict

/**
 * How much each emoji is used: every use counts one, and what was counted before fades a little with each, so that a new
 * favourite soon passes an old one. Until there are enough, the ones that most people use fill up.
 */
class EmojiUses(private val scores: Map<String, Double>) {
    fun used(emoji: String) = EmojiUses(
        (scores.mapValues { it.value * FADE } + (emoji to (scores[emoji] ?: 0.0) * FADE + 1)).entries
            .sortedByDescending { it.value }.take(KEPT).associate { it.key to it.value },
    )

    val order: List<String> get() = scores.entries.sortedByDescending { it.value }.map { it.key }

    fun most(count: Int, exists: (String) -> Boolean) = (order + POPULAR).distinct().filter(exists).take(count)

    override fun toString() = scores.entries.joinToString("\n") { "${it.key}\t${it.value}" }

    companion object {
        private const val FADE = 0.98
        private const val KEPT = 80

        /** From [toString], or from the older list of recent ones, which had no scores. */
        fun parse(text: String) = EmojiUses(text.split('\n').filter { it.isNotBlank() }.withIndex().associate { (i, line) ->
            line.substringBefore('\t') to (line.substringAfter('\t', "").toDoubleOrNull() ?: (1.0 / (i + 2)))
        })

        private val POPULAR = listOf(
            "😂", "❤️", "🤣", "👍", "😭", "🙏", "😘", "🥰", "😍", "😊", "🎉", "😁", "💕", "🥺", "😅", "🔥", "🤦", "🤷",
            "🙄", "😆", "🤗", "😉", "🤔", "👏", "🙂", "😳", "🥳", "😎", "👌", "💔", "💪", "✨", "😢", "👀", "😴", "💯",
        )
    }
}
