# SmallTalkAI for Android

A keyboard you can talk to, a floating reader, and Settings.

**The full keyboard is built on [Shebang DevBoard](https://github.com/aquilaelabs/Shebang-DevBoard) by Stencil923 (aquilaelabs), MIT.** `keyboard/` holds it, and [`keyboard/UPSTREAM.md`](keyboard/UPSTREAM.md) says what we changed.

- `rust/` is the bridge for the keyboard. It compiles the desktop's own sources with `#[path]`, so a change in `src/infer` or `src/common` also changes the phone.
- `app/` is the native Kotlin app. Speech and OCR run in the desktop workers, packaged as `libsmalltalkai-tts.so` and `libsmalltalkai-ocr.so`.
- `KeyboardIme.kt` is the full keyboard: the app's look, settings and talk key on top of `keyboard/`. `DictationIme.kt` is the voice-only one: the same keyboard with a big talk key and `layouts/voice.json` in place of the letters. It holds only what differs, so a change to `KeyboardIme.kt` or `keyboard/` reaches both.
- `TalkActivity.kt` is type to talk: a small window that opens over any app and over the lock screen. `TalkDoors.kt` has the ways into it (tile, widget, icon), and `SentenceMenu.kt` what a held sentence offers. They are Kotlin only so that they open at once; the sentences, kept sounds, voice and speech rules are the desktop's (`src/reader.rs`, `src/phone.rs`). The voice stays loaded while the window is open.
- `KeyboardCall.kt` lets the floating reader open the keyboard in apps without a text field, such as games and remote desktops. Only the selected keyboard may show itself, so with another one Android's list opens first. Without a field, Android turns what is typed into key presses.
- Settings is native too: `SetupActivity.kt` is the window and one class for each page fills it. `Theme.kt` and `Controls.kt` draw the Windows 95 look for every window, the keyboard and the floating reader.
- The one-colour icons are drawn in `tools/icons.py`.
- The strings, prompts and catalogs come from `../assets/`. `app/src/main/locales/` only adds what a phone needs.
- `config.json` in the app's private folder holds all settings: the desktop's sections and `android`. Settings can export and import it. API keys are separate, encrypted with a key from the phone's keystore.

## Build

You need the Android SDK with an NDK, a JDK 17 or later, Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets, `cargo-ndk`, CMake, and Ninja. Set `ANDROID_HOME` and `JAVA_HOME`.

```sh
bash android/build-engines.sh   # once, and slow
python3 android/build-apk.py
```

The script stops when an engine is missing. `--processor-only` downloads a CrispASR release without GPU support instead of using its build. `--dawn` adds GPU reading and image text from `scripts/build-dawn-runtime.py --android`, which is a very large build. The APK goes to `artifacts/android/`.

`build-engines.sh` is a port of the Windows commands and has not been run on Linux yet.

The APK is signed with the debug key of the computer that built it. A phone refuses an update signed with another key until the old app, with its settings and models, is removed.

## Keyboard tests

```sh
cd android && ./gradlew :keyboard:testDebugUnitTest
```

`python scripts/check.py --commit` runs them too, and compiles the app.

They include benchmarks of corrections and swiping with the words the app ships, in English and Arabic.

## Defaults of the keyboard

What people disagree about has a switch, and the default is what suits most of them.

- Corrections are on. In [a study of 37,000 people](https://www.pokristensson.com/pubs/PalinEtAlMobileHCI2019.pdf), those who only used autocorrect typed fastest, with about the same mistakes left. In [a survey of 1,501 Canadians](https://mobilesyrup.com/2023/08/08/majority-of-canadians-annoyed-by-autocorrect-survey/), about three in four found it useful and half were annoyed by it. So a word the keyboard knows is never changed, the word that Space will write is marked first, Delete takes a correction back, and a word taken back is left alone afterwards.
- A swipe never changes the word before it.
- Spaces belong to whoever wrote them. A space the user typed is never removed, and none is added between typed characters ("Hello :" and "hi,there" stay as typed). Only the space the keyboard adds after a picked or swiped word moves behind punctuation.
- Dictation adds a space only where the text needs one.
- The keys keep working while someone talks. What was said goes where the cursor is when they finish.
- The keyboard learns from typing, like most, but one switch turns all of it off and one button deletes it.
- The top row is the user's own (`android.top_bar`; `BarItem.BUTTONS` has everything that can stand there). At first it shows the keys-to-the-left button, emoji, language, clipboard, Repeat and Talk, which ends at the edge and stays in sight; scrolled, it goes on with Settings, Esc, Tab, Alt and the keys-to-the-right button. The language only shows when there are two, and has a key in the bottom row only when it is not in the top one, and Shift only for Arabic, whose letters have none.
- A tap on Talk starts and a tap finishes, however long it is, as a swipe over it scrolls the row.
- Repeat types the last dictation again, and is Cancel while there is one going on.
- The suggestions have the row below to themselves. A terminal has its keys there, with the arrows and more. Settings, held, chooses which rows are shown: suggestions, tools, numbers, and whether there are two languages.
- Delete takes one letter, and repeats faster while it is held. Whole words go with Ctrl, or by sliding left from it.
- Ctrl works as on a computer, and small blue marks show what it does.
- A double tap on Shift locks it. Locked, it selects with Space held and with arrows.
- What was copied has a page like the emoji: cards, a search that brings the keys, and an X back to typing. A paste goes back by itself.
- The emoji page starts with the ones used most, and a swipe to the side goes to the next group.
- Holding ?123 shows the symbols until it is let go. A tap keeps them.
- With one hand the keys take 80 percent of the width, as Gboard's do. The strip beside them is dragged to change that.
- The row of arrow keys is off: sliding on Space moves the cursor.

## Emulator

The app is arm64, so an x86_64 emulator needs a Google APIs image that translates ARM, such as Android 14. Its translation cannot run ONNX Runtime, so pass `--worker-abi x86_64` and leave out `--dawn`. An emulator shows crashes, layout, memory, and wakeups. Its speech timings say little about a phone.

## Rules

- Do not declare `RECEIVE_SMS`, `READ_SMS`, `BIND_NOTIFICATION_LISTENER_SERVICE`, or `BIND_ACCESSIBILITY_SERVICE`. Play Protect then blocks the install.
- Do not use the assistant role or screen recording for screenshots.
- Never log dictated text, and send an API key only to the server it was saved for. A key never goes into `config.json`, an export, the log or a notification.
- Inference runs in the `:infer` process. A watchdog ends it when it hangs, and idle workers exit.
- `patches/parakeet-threads.patch` lets the app say how many threads Parakeet gets, with `PARAKEET_THREADS`. The library itself always starts eight.
- `patches/adreno-vulkan.patch` works around Adreno driver bugs in CrispASR's ggml. `adb shell setprop debug.smalltalkai.vulkan adreno` takes that path on any GPU, and `broken` tests the fallback to the processor.
