# Performance pass

Goal: the app should run all day unnoticed, and feel instant when used. Keep AutoHotkey limited to the tray, hotkeys, and final text delivery. No change may make the output of a model worse.

## What the Windows pass changed

| Path | Change |
| --- | --- |
| Shell to service | Window messages in both directions replace a `smalltalkai-ctl` launch per command. The launch remains as the fallback. |
| Finishing a recording | The release delay ends as soon as speech has clearly ended (`speech_has_ended`). |
| Reading shortcuts | The service asks a running Reader directly. |
| Vulkan start | Workers skip overlay layers. With several overlays installed, each driver start fell from about 1.1 s to 0.15 s. The worker keeps its first driver instance so the engine does not start the driver again. |
| Cohere on Vulkan | The decoder graph is reused, and word times are not computed. |
| Kokoro on the CPU | More threads, without idle threads spinning. |
| Settings | Graphics cards are listed once per process, and pages do not poll while hidden. |
| Copied text | Windows announces a copy. Nothing polls. |
| After an update | The installer starts each program once, because the antivirus check of a new program can take 25 s. |

## What the Linux and Android pass changed

Measured on a 4-core i5-7600K from 2017 with a GTX 1070, medians of the release builds before and after.

| Path | Change | Before | After |
| --- | --- | --- | --- |
| Key release to text, Cohere nano q4_k, GPU, 7.4 s clip | Shell commands ask the service directly, and events are pushed | 464 ms | 251 ms |
| The same with Cohere 2.0 q4_k, GPU | | 633 ms | 436 ms |
| The same with Cohere nano q4_k, CPU | | 647 ms | 445 ms |
| The first dictation after an install or driver update, Cohere nano, GPU | The warm-up covers longer recordings when the driver had nothing saved (`chunks::warm_up`) | 1038 ms | 318 ms |
| Listening while idle | The microphone is read from PulseAudio/PipeWire in larger blocks (`pulse_input.rs`) | 4.5 % CPU | 0.1 % |
| Idle shell | Loops wait for events (`reader_core::wait`) instead of polling | 110 wakeups/s | 2 |
| Idle Wayland overlay | It sleeps until a command, a compositor event or the end of a notice | 63 wakeups/s | 0 |
| Wayland clipboard buffer | It sleeps until the clipboard changes | 99 wakeups/s | 0 |
| Kokoro, GPU, 4.2 s of speech | The recurrent layers run on the processor (`KOKORO_CPU_NODES`) | 831 ms | 358 ms |
| Kokoro, CPU, 4.2 s of speech | One thread for each physical core, up to six | 1958 ms | 1431 ms |
| Image text, CPU, full page | Scale and shift steps become part of the convolutions (`fold.rs`), on the bundled ONNX Runtime | 5272 ms | 2747 ms |
| Image text, GPU, full page | The same model change | 614 ms | 509 ms |
| Opening Settings | WebKitGTK draws no frame while hidden, so the window no longer waits for one | 678 ms | 436 ms |
| Settings with a locked keyring | Saved keys are looked up in the background | empty until unlocked | opens normally |

On phones, `libggml-cpu.so` had no code for the dot-product instructions of newer cores. The APK now ships two more builds of it, and `preload_processor_library` picks one. They leave out half-precision arithmetic, which can change the text. The keyboard's stop delay ends as soon as speech has clearly ended. The keyboard's engine also warms up after loading on the GPU. It does not on the processor, which has no programs to prepare: a started round cannot be stopped, and on a slow processor it held up the first dictation until the engine was closed as hung. None of this has been timed on a phone.

The model change moves numbers by float rounding only. On Windows, 13 models gave the same text on 7 to 13 images each.

All platforms use the changed model, except with CUDA. On the processor it saves 11 to 31 % on the mobile models. Using the bundled ONNX Runtime there, as on Linux, saves another 11 to 41 %. With an RTX 5080 it saves 10 to 14 % on two mobile models and costs nothing on SVTRv2 and PP-OCRv6 medium. The change must keep what ONNX Runtime looks for in a model, or it costs more than it saves:

- A GELU stays whole. Without its last step, ONNX Runtime runs it as five.
- Weights that become too small for a normal float are set to zero. They made some convolutions of PP-OCRv6 medium several times slower.
- Known shapes stay in the model. ONNX Runtime needs them to join the steps of attention in SVTRv2.
- OAR picks the batch size of PP-OCRv6 tiny by its file name, which a changed model does not have, so `main.rs` sets it. The batch size changes the text.

## First use after loading

Measured on Windows with an RTX 5080. The first page or sentence took far longer than the next ones, because the graphics card's programs were compiled on every start.

- `program_cache.rs` keeps compiled programs in `graphics-programs/<ocr|tts>` in the reader's data directory, up to 96 MB each. It starts over when the ONNX Runtime library changes.
- After `Prepare`, each worker does one small job (`warm_up`) so the first real one finds everything ready. It is skipped when a request arrives within 30 ms.
- Kokoro runs its LSTMs on the processor on all platforms, as Linux already did.
- The image text worker keeps its memory pool on the processor. The explicit CPU provider of `ort` turns the pool off, and then every new image size asked Windows for all its memory again. The pool holds about 140 MB for English and 330 MB for Arabic with English while the worker runs, instead of 57 MB.

| | Before | After |
|---|---|---|
| First page, PP-OCRv5 English, GPU | 852 ms | 86 ms |
| First page, Arabic and English, GPU | 759 ms | 95 ms |
| First page, PP-OCRv6 medium, GPU | 955 ms | 250 ms |
| New image size, PP-OCRv5 English, processor | 967 ms | 560 ms |
| One Kokoro sentence, GPU | 580 ms | 104 ms |
| First Kokoro sentence after loading, GPU | 1234 ms | 146 ms |
| First Supertonic sentence after loading, GPU | 1038 ms | 171 ms |

The text stayed the same. Speech differed no more than between two runs of the same build.

The Settings page asked for the model list every two seconds, and every answer checked about 1300 files. The window used 284 seconds of processor time in 2.6 hours. It now asks every two seconds only during a download, every ten seconds while it is in focus, and not at all behind other windows.

## Tried and not kept

- **Transcribing at pauses while the user still talks.** The words stay the same, but the text depends on how much quiet follows the speech. Of 43 cuts, 6 changed with Cohere nano and 4 with Cohere 2.0 when 240 ms of quiet became 1.2 s, almost always in punctuation or spelling. Neither version was better.
- **Cohere's other Vulkan switches** (`CRISPASR_COHERE_V2_*`). The text was the same, but the best one saved 4 %.
- **Leaving out Kokoro's Chinese word list.** It saves 80 ms of a 1.65 s start, but an English voice could no longer read Chinese words.

## Still open

- Kokoro still needs about 1.65 s to start on the GPU. ONNX Runtime spends 0.6 s of that reading and optimizing the model.
- Cohere computes its sound features on one thread, about 57 ms for 16 s of audio.
- While a model is loaded, the NVIDIA driver's own threads wake up about 118 times a second.

## Measuring

- Measure on a quiet machine, alternate the old and new build, and report the median.
- Launch workers with the environment from `configure_worker_libraries`. Without it, the overlay layers hide the real result.
- Compare transcripts between builds with the same clips, not only times.
- `scripts/bench-windows.py` measures installed Windows workers. [performance.md](performance.md) holds the older full-app figures.
- On Linux, `scripts/bench-linux.py` measures the whole app on a private desktop, and `scripts/bench-linux-workers.py` measures one worker and prints its output. `scripts/test-linux-clipboard-cache.py` also reports idle wakeups.
