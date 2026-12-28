# SmallTalkAI architecture after overhaul

## Process boundaries

```text
SmallTalkAI.exe
    launches bundled AutoHotkey64.exe with smalltalkai.ahk
    thin AutoHotkey v2 desktop shell
    ├── tray icon and stateful menu
    ├── runtime hold/toggle recording hotkeys and Caps Lock tap behavior
    ├── foreground target capture and Unicode transcript typing
    ├── start-with-Windows shortcut
    ├── user-facing notices and shell log
    └── exact-PID supervision of smalltalkai-capture.exe

smalltalkai-ctl.exe
    disposable one-shot control helper for scripts, and the shell's fallback without a link
    ├── reads discovery state file
    ├── performs protocol/token handshake
    ├── sends one command to capture service over loopback
    ├── translates JSON response to escaped UTF-8 tab records
    └── exits

smalltalkai-capture.exe
    persistent lightweight Rust service
    ├── CPAL microphone capture
    ├── gain, mono downmix, linear 16 kHz resampling
    ├── PCM buffering only while recording
    ├── fast overlay and RMS level updates
    ├── local control server and structured events
    ├── model downloads and tests off the control thread
    ├── optional asynchronous AI transcript cleanup and in-memory history
    ├── optional bounded, in-memory screen context capture
    └── lazy supervision of smalltalkai-infer.exe

smalltalkai-settings.exe
    on-demand Settings window, drawn with Rune; no web page and no server
    ├── the same window code runs on Windows, Linux and Android
    ├── opening it again brings the open window to the front
    ├── calls `src/settings.rs` directly; `smalltalkai-ctl settings` calls the same code
    ├── writes each change to config.json at once; every area and page can be reset
    ├── streams capture/model events to the window
    ├── starts model refresh, download, selection, and test workflows
    ├── configures and tests AI cleanup
    ├── stores provider credentials only in the operating-system vault
    └── exits when the desktop window closes

smalltalkai-infer.exe
    disposable Rust inference worker
    ├── only active component allowed to load parakeet.dll
    ├── only active component allowed to load GGUF models
    ├── framed PCM/WAV-test protocol on stdin/stdout
    ├── warm reuse within the configured idle timeout
    └── graceful shutdown plus process exit cleanup guarantee
```

## Ownership matrix

| Feature | Owner | Notes |
| --- | --- | --- |
| Tray icon/menu | AHK shell | `A_TrayMenu`, menu object APIs, `TraySetIcon()`. |
| Linux global shortcuts | `smalltalkai-linux` | Automatic backend selection uses the GlobalShortcuts portal, native X11 passive grabs on X11 without it, GNOME custom shortcuts on GNOME before 48, and documented compositor commands when no Wayland portal exists. KDE Plasma on Fedora Wayland is the only real-hardware-tested Linux environment; other desktops remain experimental. |
| Linux dictation output | `smalltalkai-linux` + local reader controller | Action-only delivery settings. The controller serializes RemoteDesktop EIS typing, shortcuts and clicks with persistent grants, bounded cancellation and KDE foreground checks. Clipboard transactions preserve full formats. No legacy injector fallback; HTTP inference never exposes desktop input. |
| Settings UI | `smalltalkai-settings` (`settings/`) | One Rust window for Windows, Linux and Android. `settings/src/platform.rs` lists what a platform leaves out; everything else is shown everywhere. |
| User hotkeys | AHK shell | Runtime `Hotkey()` bindings; CapsLock custom combination path. |
| Final typing | AHK shell | Bounded `SendText()` chunks for Instant and variable-paced character sends for paced typing. The foreground window is checked between sends. |
| Service PID supervision | AHK shell | PID from `Run()`; graceful request then `ProcessWaitClose()` and exact-PID `ProcessClose()` fallback. |
| Audio capture | capture service | CPAL stream stays warm while shell runs. |
| Microphone preference | capture service | Empty preference follows the system default; a stable device ID is pinned and falls back temporarily. On Windows, Core Audio endpoint notifications trigger bounded readiness retries. The device is also resolved at recording start as a safety net, and switching never interrupts an active dictation. |
| PCM buffer | capture service | Allocated/grown only for active recording. |
| Rapid recording visualizer | capture service | Rust Win32 overlay. |
| Parakeet DLL and model | infer worker | Isolated; capture service cannot import loader. |
| Model idle cleanup | capture service + infer worker | request graceful worker shutdown, then process exit; exact-PID force kill only after grace period. |
| AI transcript cleanup | capture service | Optional and disabled by default. Runs after STT and before AHK transforms/delivery. Failures and timeouts deliver the original transcript. It never loads speech models. |
| Screen context | capture service | Separately opted in. Windows uses the recording target HWND, X11 captures the active window, and Wayland uses a compositor-owned portal prompt. Images remain in memory and are bounded before upload. |
| AI credentials | OS vault | Windows Credential Manager or the Linux desktop secret service. `SMALLTALKAI_AI_API_KEY` is an explicit process-environment override; secrets never enter `config.json` or logs. |
| Canonical config | schema-v10 JSON | Nullable single-model choice and per-keyboard-language assignments; Settings uses an explicit Save draft. |
| Component logs | each component | Shell, capture, and infer logs are separate. |

## Dictation sequence

A worker is loaded and primed once. Later recording starts using the same model
and device refresh its idle lifetime without sending another warm-up inference
or showing loading/ready notices. Successful transcription/model testing also
establishes readiness. Unload, timeout, crash, or a model/device change resets
readiness. A new start interrupts pending inference and prepares the replacement
while recording continues; shutdown coordinators for obsolete starts cannot
unload a newer start's worker. Cancelled generations are checked again after taking the worker
mutex, so queued obsolete requests cannot start inference later.

```text
AHK hotkey down
  capture foreground HWND
  assign session id
  send start-recording over the window link

capture service
  resolve fixed speech language or the foreground window's keyboard layout
  freeze that language for this recording
  reuse a ready worker for the same model/device, or load and prime a replacement
  enter Recording overlay state
  append future 16 kHz PCM frames to active session buffer

AHK hotkey up
  send stop-recording over the window link

capture service
  a finish delay of 500 ms or less ends as soon as the speaker has clearly stopped
  stop buffer
  reject clips shorter than 100 ms
  set Transcribing overlay state
  lazily launch or reuse smalltalkai-infer
  send framed PCM request on child stdin

smalltalkai-infer
  lazy-load the selected Parakeet runtime and GGUF model if needed
  transcribe PCM
  return framed Unicode transcript on stdout

capture service
  if AI cleanup is enabled, send transcript and optional screen context to the selected provider
  keep at most five raw/cleaned pairs in process memory
  queue cleaned transcript event, or original transcript on any cleanup failure
  keep the Transcribing overlay visible while awaiting desktop delivery acknowledgement

AHK shell
  receive the transcript event over the window link
  deliver the newest transcript by typing, paste, or clipboard
  verify same HWND before every chunk
  acknowledge completion so capture can hide the overlay
```

A new dictation supersedes all older work. Capture invalidates older inference and cleanup generations, terminates an obsolete inference worker when necessary, and discards stale results. The Windows shell cancels active or queued typing/paste work; the Linux shell checks the persisted session generation before delivery. This prevents delayed transcripts from arriving in a later context.

Clipboard publication is verified before ordinary paste injection. Linux serializes clipboard delivery across shell processes and advances its generation on cancellation. With preservation enabled, accessible controls receive direct insertion; the Wayland fallback snapshots every offered MIME payload before publishing a temporary selection. It waits for complete text transfers and a brief idle period before restoring the original formats, and respects selection cancellation when another copy replaces its source. Shift+Insert handles the primary selection as well. The fallback confirms data consumption, not a universal editor acknowledgement. Windows retains its full-format `ClipboardAll()` backup. It publishes the transcript with delayed rendering (`SetClipboardData(CF_UNICODETEXT, NULL)`), so the target’s read arrives as `WM_RENDERFORMAT`; that read receipt, followed by 200 ms of quiet, triggers the restore in every application, not only standard Edit controls. Neither shell automatically retries an uncertain paste.

Model installation is separate from dictation selection. Schema 10 stores a nullable single-model choice and nullable assignments keyed by keyboard language. Windows enumerates loaded keyboard layouts with locale ISO codes and reads the foreground thread's active layout at recording start. Linux discovers KDE Plasma layouts on Wayland, or XKB configured layouts and effective groups on X11, using installed rules XML including variant overrides. Regional variants share an assignment. Other Wayland desktops use one model; XWayland is never used to guess native Wayland input. None, an unassigned language, or a missing file skips before recording, overlay, screenshots, and worker prewarm. Recording freezes the actual model and device; workers are reused when only the language changes. Only the inference worker loads models. Settings exposes one runtime choice per local assignment. CPU dictation uses the bundled Vulkan package in CPU mode. Selecting a named accelerator requests GPU inference. Previously saved automatic choices keep their existing behavior.

On Windows, every app hotkey may be set to `None`. The AI-cleanup toggle defaults to `None`; when assigned, it atomically flips `cleanup.enabled`, requests capture-service reload, and affects the next dictation. On Wayland the equivalent action is compositor-assigned through the GlobalShortcuts portal.

AI cleanup is stateless at the provider boundary: each request contains only the current transcript, the configured system instructions, and at most one current screenshot. Transcript and screen text are explicitly delimited as untrusted content. The five-item Settings history is memory-only and disappears with the capture process.

## Worker cleanup sequence

```text
system memory pressure OR idle timeout reached OR Unload Speech Model OR model/runtime/timeout change OR capture shutdown
  capture sends framed Shutdown
  worker drops model context where possible
  worker flushes file logger as process exits
  capture polls child exit until worker_shutdown_grace_ms
  if the normal path is blocked behind inference: independent atomic PID tracker remains readable
  if still running: capture opens and terminates only that exact child PID
  operating system reclaims worker RAM and VRAM allocations with process exit
```

## Stuck-worker watchdog

A native inference library can deadlock or spin forever, and a thread that only stops
waiting leaves that work running. Every blocking exchange with `smalltalkai-infer` (startup
handshake, language update, warm-up, transcription, WAV test) therefore runs under
`src/capture/watchdog.rs`. When a job outlives its deadline the watchdog terminates the exact
child PID, the blocked pipe read fails, and the supervisor reports a `StuckError`. The next
request starts a clean worker. The design follows Handy's `EngineSupervisor`
(`engine_supervisor/supervisor.rs`): isolate inference in a disposable process, kill it on a
deadline, and retry a hung GPU run on the CPU.

```text
deadline = max(floor, audio seconds × factor) × size scale          static, by hardware
           shortened to measured speed × 6 + 15 s on this device   adaptive, never extended
           × patience %                                            user setting, 50 to 500
loading  = max(120 s, model MB ÷ 8 MB/s) × patience %
```

- Hardware: GPU floor 45 s and 10×, CPU and automatic floor 120 s and 20×. The size scale is
  √(model MB ÷ 500) limited to 1 to 4.
- The measured speed is an exponential average of processing seconds per audio second per
  hardware class, kept in memory, so a fast GPU is judged by its own speed.
- In the last 20 s (or the second half of a shorter deadline) the overlay shows a countdown.
  After the kill it reports how long the engine was unresponsive and what was stopped.
- With the device set to automatic, a stuck transcription is retried once on the CPU and the
  worker stays on the CPU until the device setting changes. A pinned GPU or CPU is never
  overridden.
- `speech.watchdog.enabled` and `speech.watchdog.patience_percent` live in Settings, Advanced.

`smalltalkai-capture.exe` never links or imports the active native loader module. Static verification checks that `libloading` appears only in the engines under `src/infer/`. Capture control handlers read the child PID from an atomic tracker rather than waiting on the worker mutex, preserving responsiveness even when inference is blocked.

## Overlay state model

The capture service uses explicit primary states:

```text
Hidden
Recording
Transcribing
```

Transient notices are layered on top, including:

```text
Loading speech model…
No speech detected
Recording too short
Speech engine failed — see log
Audio service error — see log
```

Routine unload stays in logs unless diagnostic overlay is enabled.

Windows and Linux use the same overlay model for localized text, read-along
progress, shortcut reminders, and notice priority and expiry.
`overlay_panel.rs` holds the common layout, colours, icons and voice bars. The
Win32 window (`overlay_win32.rs`) and the Wayland layer surface
(`overlay_linux.rs`) handle placement and text shaping.

While recording, the voice bars are always shown. Notices, the running
transcript and shortcuts appear below them and never replace them. Both
platforms follow `general.ui_theme` (`light`, `dark`, `oled` or `auto`). Auto
follows the system between light and dark; `oled`, which is black, is only used
when it is chosen.

The Windows tooltip follows the pointer, flips at the edges of the work area and
uses the scale of the monitor under the pointer. It redraws at most about 30
times a second, and only when the bars, text or position change. While hidden
it waits without a timer, and it frees its bitmap after ten seconds.

## Waiting on Linux

The Linux shell, the clipboard buffer and the Reader's X11 clipboard listener
sleep until something happens. `reader_core::wait` waits for file descriptors,
the exit of a child process (`pidfd`), or a changed file (`inotify`, with a check
every second where that is missing). Add new background work the same way rather
than with a polling loop. `src/capture/pulse_input.rs` reads the microphone from
PulseAudio or PipeWire directly, and CPAL remains the fallback.

## Install-relative runtime paths

Relative runtime and model directories resolve against the runtime root. Checkout builds under `target\debug` or `target\release` walk back to the repository root. Packaged shortcuts target `SmallTalkAI.exe`, which launches `runtime\AutoHotkey64.exe` with `runtime\smalltalkai.ahk`. The shell resolves relative paths against the installed runtime directory. The bundled smoke fixture is `fixtures\parakeet-smoke.wav`.

## Window link

The shell passes its window to `smalltalkai-capture` with `--shell-window`. Capture answers with a message-only window, and both sides exchange `WM_COPYDATA` messages that carry the service token (`src/capture/shell_link.rs`, `ahk/lib/IpcClient.ahk`). Commands, answers, events, delivery phases and reading shortcuts travel this way, so a shortcut starts no process and nothing polls while the app is idle. Reading actions go from capture straight to a running Reader; `smalltalkai-readerctl` only starts one. When the link is missing, the shell launches `smalltalkai-ctl` as described below.

## Keyboard hook

Programs that register for raw keyboard input, including many Tauri apps, make Windows stop calling every keyboard hook while they have the focus. `KeyboardHookGuard` installs AutoHotkey's hook again after each window switch. A new hook believes that every key is up, which would end a held recording and type the repeats of its key, so the guard waits while the current hook knows about a held key. The one exception is a hook that has gone silent for 3 seconds after a switch: it will never see that key come up.

CapsLock and the other key of a shortcut can arrive in either order, a few milliseconds apart. If CapsLock comes first, `IsDown()` asks the hook itself, so the other key is never typed. If CapsLock comes last, Windows repeats only CapsLock and the other key's hotkey never runs again; `CapsArrived()` then starts the shortcut when the other key went down at most 100 ms earlier and both are still held 100 ms later. Where there is a text cursor, the letter that was typed is removed.

## Helper subprocess completion

The AHK shell does not trust helper PID disappearance alone. `smalltalkai-ctl` publishes its response file atomically; the shell timer accepts that file as completion, applies a bounded helper timeout, and terminates only the tracked helper PID on timeout. Readiness probes are de-duplicated.

## Structured log prefix

Every Rust log writer prefixes each emitted line with `component=<capture|infer> pid=<pid>`. Tracing supplies timestamps and per-event fields such as `session_id`; the AHK shell log uses the same component/PID/session convention. Transcript contents remain disabled unless `log_transcripts` is explicitly enabled; otherwise only character counts are recorded. Release builds force minimal logging, and each component log is truncated after seven days or 2 MiB so application logs remain bounded without accumulating rotated files.

## Retry and clipboard history

The shell remembers one final, transformed dictation (including trailing space) in memory before attempting delivery. Windows keeps it in the AHK shell; Linux sends it through authenticated IPC to a bounded 1 MiB capture-service cache. `RememberDelivery` accepts only a pending delivery session, and an older completion cannot replace newer cached text. Empty dictations and config reloads retain the previous cache. Closing/restarting the owning process clears it; no retry-cache file is written.

`Repeat last action` chooses the latest reader or dictation action using timestamps, without sharing its payload between processes. Dictation repeats the cached final transcript using current delivery settings, without recording, inference, cleanup, or applying text transforms again. Text-only reading reruns the saved source text with current reading settings. Screenshot reading and OCR copy recapture the saved window-relative region and run OCR again; they never reopen selection or send a page-advance key. Active read-along repeats its current sentence. Source text, transcript caches, and saved regions remain in memory only. Empty cache is a no-op. Unsupported region backends show a clear error instead of guessing coordinates. Windows defaults to CapsLock+V; Linux defaults to Meta+Ctrl+V. Wayland portal users assign Repeat through their desktop shortcut dialog; compositor bindings can run `smalltalkai-linux repeat`.

Linux portal and X11 retries arm on press and deliver once on release. A tooltip asks the user to release the keys, then reports progress, submission, clipboard fallback, empty cache, or failure. X11 additionally waits for shortcut modifiers to be released; Wayland allows a brief settling period because the portal does not expose global physical key state. X11 releases are matched to the pressed trigger even when a modifier is released first, and detectable autorepeat prevents a held chord from queuing retries. Submission feedback means the paste chord was sent, not that the target acknowledged insertion.

`output.preserve_clipboard` defaults to true and appears as **Keep clipboard clean**. Linux first attempts direct AT-SPI insertion. Otherwise, on compositors supporting `ext-data-control-v1`, the Linux shell owns a resident clipboard buffer while preservation is enabled. It prefetches all MIME formats for the current clipboard offer in memory (32 MiB per format, 64 MiB total), aborts unfinished reads and discards the previous generation when a newer copy arrives, and keeps no clipboard history. The same Wayland connection checks current offer identity before using the complete buffer for dictation publication. Failed or unfinished generations cannot be used as valid backups. A private per-user Unix socket carries bounded transaction commands and metadata, never backup payloads or payload files. A standalone cold owner remains the fallback when the buffer service is unavailable; PRIMARY selection keeps that existing path. The owner publishes dictation with the KDE history-exclusion hint and reports readiness before the configured paste shortcut is sent. It waits for successful text transfers to finish and become idle for 250 ms before restoring the full backup. A missing read within eight seconds or failed shortcut restores the backup and leaves dictation in the Retry cache. A new selection cancels the old source and prevents restoration over the newer copy. The restored owner remains alive until another copy replaces it. Backup failures occur before clipboard publication. Unsupported generic X11 targets retain dictation for Retry without changing the original clipboard.

Normal hotkey dictation waits for the recording shortcut to deactivate before final delivery, then allows the same bounded modifier settling as Retry. Fast transcription must not inject a paste chord into a still-held recording chord. CLI delivery has no pending shortcut gate.

`diagnostics.clipboard_buffer_notices` defaults to false. When enabled on Linux, the existing overlay shows copied/buffering, ready, cancelled, and failed phases. The buffer publishes at most 32 metadata-only events; an independent observer reads them without blocking Wayland transfers, coalesces obsolete generations, and skips historical events while the setting is off. The journal records phase, generation, format count, byte count and paste-stage timings, never copied payloads or portal restore tokens.

The transaction observes clipboard transfer completion, which does not prove an editor inserted the data. Applications or clipboard managers can read without inserting, and Wayland provides no atomic compare-and-swap selection operation. Isolated GTK and Kitty target tests therefore verify actual inserted bytes in addition to selection restoration. Native Unicode keysym injection was rejected after isolated KWin/Kitty tests showed modifier/keymap events reaching Kitty in the wrong order; it is not used by preservation.

Clipboard-only mode always makes an ordinary copy. Turning preservation off leaves a normal transcript copy and uses the configured paste chord. Linux restoration requires a completed clipboard text transfer; elapsed time after a shortcut alone does not count as success. Its KDE history-exclusion marker is a history hint, not clipboard restoration. Windows publishes the history/cloud exclusion formats with a delayed-rendered Unicode text promise and restores the previous full-format contents once the paste target has read the promise and gone quiet for 200 ms. A target that never reads is restored after 8 seconds. `WM_DESTROYCLIPBOARD` means a newer copy replaced the promise, so nothing is restored over it. AutoHotkey must never read its own unrendered promise through `A_Clipboard` or `ClipboardAll()`: that self-read hangs, so an outstanding promise is rendered before the next backup.

## Optional runtimes and integrated reader

The base Linux package contains no optional speech or OCR inference runtimes or model weights. It does include the compressed fastText language-identification model. Settings → Downloads installs selected assets under the installed user's `assets/` directory. `assets/catalog/downloads.json` is the pinned catalog: HTTPS URLs, exact byte counts, SHA-256 digests, archive type, required files and dependencies. Transfers are serialized, cancelable, verified before extraction, bounded during extraction and activated by rename. A failed/cancelled transfer cannot become an installed runtime. Archive traversal, absolute paths and special device entries are rejected; contained library aliases are materialized as files. Driver installation remains the distribution's responsibility.

Parakeet Vulkan and CUDA 13 are separate downloads. Runtime selection retains the existing `speech.runtime_dir` contract, previews in Settings and takes effect on Save. The native worker chooses a physical device exposed by that runtime (CUDA or Vulkan); explicit CPU remains available inside either runtime. The source checkout and sibling SmallTalkAI Reader checkout are never runtime dependencies.

Reader components live in `reader/crates/` and are built as workspace members. `reader-core` owns dependency-light settings and framed IPC. On-demand `smalltalkai-reader` owns bounded speech chunking, playback, replacement/cancellation generations, clipboard listening and optional authenticated APIs. Only `smalltalkai-tts` loads Kokoro/Supertonic; only `smalltalkai-ocr` loads PaddleOCR through ONNX Runtime or performs the independent vision-provider request. Both are disposable processes. The app has one tooltip, drawn by `smalltalkai-capture`. When the Reader has something to show it sends `show-reading` once; the service then asks for the Reader's status (`src/capture/reading_tooltip.rs`) until three seconds after the last thing to show. Dictation comes first: while it has the tooltip the reading is not shown, and a reading it paused stays away until it goes on. The embedded controller skips its standalone tray and shortcut registrations; the SmallTalkAI shell owns all ten actions. Reading controls and provider drafts share the existing Settings Save bar. Reading settings have their own revision-checked JSON file under the installed profile's `reader/` directory; credentials use the separate `smalltalkai-reader` vault namespace. Accessing Settings does not start a reader/audio device.

Read-aloud and OCR share the Sherpa ONNX processor/NVIDIA runtime downloads. Model weights are installed separately. Each Paddle text model declares its detector, recognizer, dictionary and decoding preset in the central registry; shared detector/dictionary files are verified once and hard-linked into each model bundle. Only the selected bundle loads in the disposable OCR worker. Legacy Arabic dictionaries opt into their required reversal rule; other dictionaries retain their own text order. PP-OCRv6 bundles use their matching detector size and detection defaults. The existing Arabic/English bundle remains recommended. No Python interpreter is required for downloads or runtime operation. The existing SmallTalkAI Reader installation/configuration is left untouched. Native Windows runtime/desktop qualification remains outstanding.

New installations start with no selected dictation model or native runtime. Assets
assigned in either the single-model or per-language settings remain protected
from deletion, including assignments saved in an inactive selection mode.
Dictation defaults to keyboard-language routing; reading defaults to automatic text-language routing, and OCR uses a single Paddle selection by default. Automatic reading detects each text unit with native fastText 0.7.8 and the bundled compressed `lid.176.ftz` model (CC BY-SA 3.0), then applies saved assignments and fallback. CLI and HTTP speech rendering use the same per-unit routing. Reader speech and OCR workers have independent warmth timeouts. Speech retains at most one active and one cached worker. The last successful speech route metadata is persisted as a hint, but does not load a model at startup. The resident controller and capture service remain separate from these disposable workers. Lifecycle notices identify the feature and model; reading phases reflect actual preparation, playback and completion.

Local TTS bindings own voice choices, optional Kokoro lowercasing, and Supertonic generation steps (5–12). These generation-time options do not recycle the model worker. Speech cleanup defaults on, runs after language/model routing, skips links, blocks of code and symbols without a name (also across chunks), keeps the words of inline code, and has a literal-input switch. Settings shows application-prepared text; the model frontend may still transform it. Normal tooltips identify the action, model and language; CPU/GPU verification remains in diagnostics. One shell-owned Abort chord cancels active dictation and reading/OCR work together.

The OCR worker rewrites a Paddle model while loading it (`smalltalkai-ocr/src/fold.rs`): constant scale and shift steps become part of the convolution next to them. The files on disk stay as downloaded, and a model it does not understand loads unchanged. On Linux, CPU recognition uses the ONNX Runtime that the package ships for WebGPU, because its processor code is faster than that of the Sherpa download. Kokoro on WebGPU keeps its recurrent layers on the processor. The worker names them in `SMALLTALKAI_SHERPA_WEBGPU_CPU_NODES`, which the patched Sherpa adapter reads.

Automatic local Paddle OCR uses CPU. Explicit GPU mode uses the selected CUDA or WebGPU runtime. After normal completion, each worker stays reusable until its configured idle timeout. Estimates do not cause immediate retirement; actual system memory pressure and explicit unload can release workers earlier.

KDE read-along binds the visible window from KWin stacking order, restricted to the current desktop/activity. Keyboard page turns use a persistent keyboard-only RemoteDesktop session with a private restore token; authorization happens before narration. Focus loss or minimization waits for the exact window to return without stealing focus, and explicit Pause blocks new key presses. Empty OCR frames are recaptured briefly before a final error; unchanged text retains bounded configured key retries. Region-click actions retain the guarded ydotool path.

The General page has one box for text, pictures and audio (`text_page` in `settings/src/pages/general.rs`). Files opened there go through the `reader-ocr` and `reader-transcribe` operations. Text and WAV files are written only by an explicit save, into Downloads, and never replace a file.

`reader_core::launch` decides which speech or OCR worker to start, with which arguments, and how text is cut into spoken units. `smalltalkai-tts --plan` answers the same questions as JSON for the Android app, which runs the same worker programs. Rules for cutting, joining and summarising live dictation chunks are in `src/infer/chunks.rs` and are shared too.

The headless STT media bridge receives stdin on a bounded queue and periodically runs the existing inference supervisor idle policy while no request is active. An idle bridge may remain resident, but its model worker exits; a later request reloads lazily. This uses the same shutdown policy as interactive dictation.

## Typing window

`smalltalkai-settings --say` is a window of its own (`settings/src/say.rs`) that asks the running Reader to speak. In the Reader, `say.rs` is a second reader with its own voice worker, output, queue and generations, made when it is first used. It runs the same `plan_text` and `run_session` as reading aloud, so splitting, preparing and playing text exists once.

The sounds of quick sentences are in the reader's `phrases/<voice>/<sentence>/`, one file for each spoken part (`reader-core/src/phrases.rs`). `<voice>` is a hash of all speech settings of the window. Every settings change deletes the folders of other voices and of sentences that are no longer in the list. An online voice that falls back to a local one is heard but not kept.

On Linux, `reader-core/src/pulse.rs` makes the microphone from two modules of the sound server: a null sink and a remapped source of its monitor. The shell makes and removes it with the setting, and the Reader makes it again before speaking if the sound server was restarted. Windows has no such thing without a driver, so people install a virtual cable.
