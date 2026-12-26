# Shebang DevBoard

This module is [Shebang DevBoard](https://github.com/aquilaelabs/Shebang-DevBoard) by Stencil923 (aquilaelabs), under the MIT license in `LICENSE`. It was taken at commit `0f8c437a97c406190c28d9cc139fcbb0cb58def6` and changed since. The touch handling, the corrections, the swipe decoder, the word models and the tests behind them are DevBoard's work. Its package names are kept, so its later fixes can be compared and brought over.

What SmallTalkAI changed:

- `DevBoardService` is abstract. The app's `KeyboardIme` gives it the colours, icons and settings, and puts the talk key in the top row. DevBoard's own app, settings screens, voice input and palettes are gone.
- The look is SmallTalkAI's: bevelled keys and the app's icons.
- Arabic: `text/Letters.kt` gives the engine both alphabets, and `ime/Lang.kt` lists the languages. Hamza, final ة and ى are mended, and swiping works. `tools/build_arabic.py` builds the words and the word model.
- Emoji can be found by what people call them, in English and Arabic, with slips forgiven and other words offered (`dict/EmojiSearch.kt`, `tools/build_emoji_search.py`, `tools/emoji_words.txt`).
- Shift is held as on a real keyboard, so holding it no longer locks capitals; a double tap does. Ctrl works the same way, and its letters do what the tools do (`input/CtrlTool.kt`). Holding ?123 shows the symbols meanwhile.
- Holding or sliding on Space belongs to the app (`startSlide`), which shows the text over the keys.
- With learning off nothing about the typing is counted, and `forgetLearned` deletes what was.
- The emoji take the place of the whole keyboard, and looking for one brings the keys back below what was found.
- One-handed mode can be dragged to any width.
- Switches for next words, the space after a picked word, corner symbols, the emoji key and the hold time.
- The keys hold everyday symbols and tools rather than a programmer's. The symbols have three pages. Esc, Tab and Alt are above them, and a terminal has more of those.

Licenses of the bundled data are in `THIRD_PARTY_NOTICES.md`. Do not copy from GPL keyboards or from FUTO's.
