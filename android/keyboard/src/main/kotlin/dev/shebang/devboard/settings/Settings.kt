package dev.shebang.devboard.settings

/** What is above the keys, besides the menu and the talk key. */
enum class StripMode(val tools: Boolean, val words: Boolean) {
    WORDS(false, true),
    /** The tools have a row of their own. */
    TOOLS(true, false),
    BOTH(true, true),
    NONE(false, false),
}

/** How the keyboard behaves. The app decides what of this people can change; the rest is what suits most. */
data class Settings(
    /** Multiplier on the base row height, 0.7..1.4. */
    val heightScale: Float = 1.0f,
    val numberRow: Boolean = false,
    /** What stands in the top row, by the names in BarItem.BUTTONS. */
    val topBar: List<String> = emptyList(),
    /** One-handed mode: narrower keys docked to one side ([oneHandedLeft]), a side panel in the space left. */
    val oneHanded: Boolean = false,
    /** One-handed mode docks the keys on the left; otherwise on the right. Kept while the mode is off. */
    val oneHandedLeft: Boolean = false,
    /** How much of the width the keys have in one-handed mode. */
    val oneHandedWidth: Float = 0.8f,
    val keyPreview: Boolean = true,
    val haptics: Boolean = true,
    val keySounds: Boolean = false,
    val glide: Boolean = true,
    val glideTrail: Boolean = true,
    /** Dip into the space bar mid-glide to start the next word in the same stroke. */
    val phraseGlide: Boolean = false,
    /** Learn words typed or glided in ordinary text fields, on this device only. */
    val learnWords: Boolean = true,
    /** Remember addresses entered in email fields and offer them there, on this device only. */
    val rememberEmails: Boolean = true,
    /** Keep recent copies for the clipboard panel, on this device only. Off: none kept, and those kept are deleted. */
    val clipboardHistory: Boolean = true,
    /** Adapt glide to where this user's strokes actually pass the keys. */
    val adaptGlide: Boolean = true,
    /** Autocorrect learns where this user's taps land on each key. */
    val adaptTaps: Boolean = true,
    val autocorrect: Boolean = true,
    val autoCaps: Boolean = true,
    val doubleSpacePeriod: Boolean = true,
    /** A glide may change the glided word right before it. Off in the app: a word that was accepted stays. */
    val fixPreviousGlide: Boolean = true,
    /** After a space, the strip offers the words likely to come next. */
    val nextWord: Boolean = true,
    /** In code mode, ( [ { and quotes are typed in pairs. */
    val pairBrackets: Boolean = false,
    val stripMode: StripMode = StripMode.WORDS,
    /** A word picked from the strip is followed by a space. */
    val spaceAfterPick: Boolean = true,
    /** Keys show in their corner what holding them writes. */
    val keyHints: Boolean = true,
    /** Off: the emoji are in the menu, and with Shift on its key. */
    val emojiKey: Boolean = false,
    val holdDelayMs: Long = 320,
    /** A Ctrl key: Ctrl+C and the like, whole words with Delete and the arrows. */
    val ctrlKey: Boolean = true,
    /** A row with the arrows, Home and End. */
    val arrowKeys: Boolean = false,
    /** ١٢٣ with the Arabic letters. */
    val easternDigits: Boolean = false,
)
