# SmallTalkAI for Android

A dictation keyboard, a floating reader, and the shared Settings app.

- `rust/` is the bridge for the keyboard. It compiles the desktop's own sources with `#[path]`, so a change in `src/infer` or `src/common` also changes the phone.
- `app/` is the native Kotlin app. Speech and OCR run in the desktop workers, packaged as `libsmalltalkai-tts.so` and `libsmalltalkai-ocr.so`.
- `../web/settings/android/` runs the desktop Settings pages in a WebView. `bridge.svelte.ts` answers the requests that the desktop server would.

## Build

You need the Android SDK with an NDK, a JDK 17 or later, Node, Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets, `cargo-ndk`, CMake, and Ninja. Set `ANDROID_HOME` and `JAVA_HOME`.

```sh
bash android/build-engines.sh   # once, and slow
python3 android/build-apk.py --vulkan-build android/.cache/vulkan-arm64 --parakeet-build android/.cache/parakeet-arm64
```

Without the two engine folders, the script downloads a CrispASR release that runs on the processor only, and leaves Parakeet out. `--dawn` adds GPU reading and image text from `scripts/build-dawn-runtime.py --android`, which is a very large build. The APK goes to `artifacts/android/`.

`build-engines.sh` is a port of the Windows commands and has not been run on Linux yet.

The APK is signed with the debug key of the computer that built it. A phone refuses an update signed with another key until the old app, with its settings and models, is removed.

## Emulator

The app is arm64, so an x86_64 emulator needs a Google APIs image that translates ARM, such as Android 14. Its translation cannot run ONNX Runtime, so pass `--worker-abi x86_64` and leave out `--dawn`. An emulator shows crashes, layout, memory, and wakeups. Its speech timings say little about a phone.

## Rules

- Do not declare `RECEIVE_SMS`, `READ_SMS`, `BIND_NOTIFICATION_LISTENER_SERVICE`, or `BIND_ACCESSIBILITY_SERVICE`. Play Protect then blocks the install.
- Do not use the assistant role or screen recording for screenshots.
- Never log dictated text, and send an API key only to the server it was saved for.
- Inference runs in the `:infer` process. A watchdog ends it when it hangs, and idle workers exit.
- `patches/adreno-vulkan.patch` works around Adreno driver bugs in CrispASR's ggml. `adb shell setprop debug.smalltalkai.vulkan adreno` takes that path on any GPU, and `broken` tests the fallback to the processor.
