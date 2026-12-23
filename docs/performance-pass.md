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

## Still open, best judged on a slower computer

These are ideas, not measured wins. None of the changes above has been built or run on Linux.

- **Linux shell (`src/bin/smalltalkai_linux.rs`).** Commands still start `smalltalkai-ctl`. `ipc_server` and `local_client` may allow direct requests, as on Windows. Several loops wake every 200 to 750 ms.
- **X11 clipboard.** `start_clipboard_listener` checks every 50 ms. Waiting on the connection would avoid that.
- **CPU dictation.** Transcribing at pauses while the user still talks would hide most of the work. Compare the final text with a whole-recording run on many clips first.
- **Thread counts.** `fast_cores()` and the limits in `crispasr.rs` and `smalltalkai-tts` were chosen on a 16-thread desktop. Check them on 2 and 4 cores, including CPU time and heat.
- **Cold starts.** Measure from starting the worker to the first text with the model file out of the disk cache.
- **Memory.** Look at the peak while loading as well as the size at rest.

## Measuring

- Measure on a quiet machine, alternate the old and new build, and report the median.
- Launch workers with the environment from `configure_worker_libraries`. Without it, the overlay layers hide the real result.
- Compare transcripts between builds with the same clips, not only times.
- `scripts/bench-windows.py` measures installed Windows workers. [performance.md](performance.md) holds the older full-app figures.
