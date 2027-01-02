# Testing matrix

## Pre-commit validation

Run `python scripts/check.py` while working and `python scripts/check.py --commit`
before committing, on Linux and Windows. `--list` shows the commands.

Linux uses `scripts/test-full.sh`. Desktop builds use
`scripts/package-linux-release.sh fedora`, `arch` or `ubuntu`; the legacy
`scripts/build-linux-release.sh` now forwards to that packaging workflow.
Install with DNF, Pacman or APT before any real desktop run or app restart. Checkout
binaries are allowed only in isolated tests.

Run the relevant real-device tests
below for keyboard routing or inference changes. Cross-compile and run Clippy
for Windows-specific changes when the Windows target toolchain is available.

On Windows, the authoritative native validation command is:

```bat
scripts\test-full.cmd
```

It runs `python scripts/check.py --commit` and then `scripts\test-ahk-full.cmd`.

The AutoHotkey portion rebuilds current release binaries first, so runtime smoke tests cannot accidentally validate stale executables.
Set `SMALLTALKAI_SKIP_MODEL_SMOKE=1` to skip only the AHK smoke that loads real speech models. The other Windows checks still run.

If a Windows host is unavailable, report native Windows runtime checks as
unvalidated. They do not block committing changes validated on Linux.

Linux and Windows packages build the same pinned Dawn-enabled ONNX Runtime
with `scripts/build-dawn-runtime.py`. Linux uses Vulkan and Windows uses D3D12
for Dawn. The build checks the native adapter query export before staging it. The Windows Dawn workflow verifies building and invoking that query on Windows. The script sizes `--jobs` from the CPU cores and RAM (about 2.5 GiB per compiler) unless
given, and records a stamp beside the build tree after a successful build. An unchanged
source revision, patch, generator and library skips configure and compile entirely;
pass `--rebuild` after a compiler update. An interrupted build leaves no stamp, and the
next run resumes it. A first build from scratch compiles ONNX Runtime and Dawn and takes
the longest; later runs take seconds. On Windows it needs Visual Studio 2022 or 2026 with the C++ ATL component
and picks an install that has it; Git long paths are enabled for its own Git calls only.

The cleanup E2E launches the real `smalltalkai-settings` process against a
deterministic OpenAI-compatible HTTP server, then exercises bootstrap and
**Test cleanup** across the authenticated browser API. Debug-only provider
values can be supplied through the ignored `.env` file documented by
`.env.example`.

## Full-suite coverage

The combined validation suite covers:

```text
Rust unit tests
real-child-process worker lifecycle integration tests
nested schema-v10 normalization and malformed-file preservation
AI cleanup provider response parsing, Unicode preservation, and raw-text fallback
AI credential separation from portable configuration
install-relative runtime path behavior
Windows Common Controls v6 manifest embedding
loopback authenticated IPC
Unicode transport and malformed protocol rejection
state-file reconnect after simulated service restart
AHK v2 load validation for all shell and test entry points
authenticated browser Settings load/save and external-edit conflict detection
typed delivery and foreground mismatch cancellation
punctuation removal and lowercase transcript transforms
Windows response-file sharing-violation retry handling
real Parakeet model-test transcription
worker unload and PID disappearance
recording-start model prewarm while recording remains active
capture-service restart and reconnect
Ctrl+V paste delivery
Ctrl+Shift+V paste delivery
restoration of a custom non-text clipboard format
```

The end-to-end smoke uses isolated temporary config and state files. It does not overwrite `%APPDATA%\smalltalkai\config.json` or reuse the live shell discovery file.

The Windows AHK full smoke also uses a controlled edit window to switch the foreground thread between installed English and Arabic keyboard layouts. It checks the recording-start language event, runs the Arabic model test, and restores the original layout. The native inference check runs both English and Arabic models on CPU and Vulkan:

```powershell
python scripts/test-inference-devices.py --mode both --language both
```

The saved Arabic fixtures include four synthetic prompts and three human FLEURS clips.

For experimental memory and latency comparisons across 50 alternating switches:

```powershell
python scripts/benchmark-language-switch.py --switches 50
```

On Linux, run `python scripts/test-linux-static.py` alongside the normal Rust tests. Follow-keyboard selection supports KDE Plasma Wayland and X11. Fixed English and Arabic modes work on all supported Linux desktops. Install the Linux Vulkan runtime and both models with `bash scripts/bootstrap-linux-vulkan.sh`, then run `python scripts/test-inference-devices.py --mode both --language both`. To check a live layout, run `SMALLTALKAI_TEST_KEYBOARD_LANGUAGE=english cargo test --lib live_keyboard_language` (or `arabic` after switching layouts).

## Run Rust tests only

```powershell
cargo test --all-targets
```

Included Rust unit coverage:

```text
audio mono/downmix/resampling/frame behavior
preferred microphone fallback/return, Windows endpoint-event retry policy, and default tracking
shell JSON Unicode and malformed JSON
escaped helper protocol Unicode/control-character round trip
worker framed protocol PCM and Unicode transcript framing
protocol-version and malformed-size rejection
partial, hand-edited and broken config.json files; a broken file is never overwritten
AI cleanup defaults and OpenAI-compatible responses
approved model-name restriction
lazy launch / warm reuse / model replacement / idle policy
install-relative runtime root behavior
worker logging-level propagation
stationary compact Unicode waveform behavior
tooltip layout with bars and status together, edge placement, and skipped repaints
new-recording supersession and delivery-completion acknowledgement
```

`src/bin/smalltalkai_mock_infer.rs` is a deterministic test-only worker. `tests/worker_lifecycle.rs` launches it as a real child process and covers:

```text
lazy worker launch
warm worker reuse before timeout
idle process exit
worker recycle after model switch
worker crash discard and recovery
blocked inference exact-PID termination fallback
stuck transcription and stuck startup ended by the watchdog, then recovery
automatic-device retry on the CPU, and no override of a chosen device
Unicode transcript transport across child pipes
```

The release build script names `smalltalkai-capture`, `smalltalkai-infer`, `smalltalkai-ctl`, and `smalltalkai-settings`, so the mock binary is not staged.

## Cohere dictation

The CrispASR CPU and Vulkan runtimes ship with the app; the shared NVIDIA download
adds CUDA. Install a Cohere Transcribe 2.0 Nano model from Settings → Models, then
choose a device and the GGUF variant for dictation. The device decides the runtime:
a CPU build on the processor and Vulkan on graphics cards. An NVIDIA card is listed
a second time with CUDA once that download is installed.
Q8 is recommended. Q4 uses less storage and F16 uses more.
The existing model selection continues to apply on upgrade.

Exercise the worker with real English and Arabic fixtures without capturing
microphone audio:

```sh
python3 scripts/test-cohere-inference.py --infer /usr/lib/smalltalkai/smalltalkai-infer \
  --runtime-dir /path/to/crispasr-cpu --model-path /path/to/cohere-transcribe-2-nano-q8_0.gguf \
  --device cpu
```

For GPU checks, use the CrispASR Vulkan or CUDA runtime, `--device gpu`,
and `--expected-backend Vulkan0` or `--expected-backend CUDA0`. For Vulkan, select a
physical adapter in Settings and check its name with `--expected-gpu`.

Run once each with `--language auto`, `--language ar`, and `--language en`. The
chosen language is a strong hint, not a filter: it decides short or unclear
speech, while clear speech in another language is still written as spoken. When
Settings follows the keyboard, the active keyboard language is used.

## Run source and IPC checks only

```powershell
.\scripts\test-static.ps1
```

If local PowerShell execution policy blocks unsigned scripts, invoke the underlying checks directly:

```bat
python scripts\verify-static.py
python tools\ipc-poc\test_poc.py
```

The static verifier checks architectural invariants that are easy to regress during refactors:

```text
AHK v2 directives on every executable entry point
split Rust binary structure
Parakeet DLL isolation in smalltalkai-infer
Common Controls v6 manifest embedding for modern tooltips
loopback-only versioned control IPC
framed Rust-to-Rust PCM protocol
clipboard-preserving paste implementation
response-file sharing-violation retry
recording-start worker warm-up
schema normalization, atomic writes, authenticated Settings, and download hygiene
mock-worker exclusion from release packaging
```

The IPC proof of concept validates:

```text
authenticated loopback PING/PONG
START_RECORDING / STOP_RECORDING
asynchronous polled Unicode TRANSCRIPT
state-file reconnect after simulated service restart
```

## Settings window

`python scripts/test-settings-selection-api.py` runs the real Settings operations
through `smalltalkai-ctl settings --stdio` in a private profile: reading, changing
and resetting settings, the first run, and refused changes. Other scripts can use
the same `Settings` class from `scripts/settings_api.py`.

`cargo test -p smalltalkai-settings` checks the window's own logic, and that every
setting a page or an area can reset exists. `settings/src/sweep.rs` also goes through every page
and dialog as it is on Windows, on Linux and on a phone, in English and Arabic and at several
sizes. It finds text that is cut, controls that are hidden or on top of each other, and presses
everything: nothing may crash, do nothing, save a value the app refuses, or fail without saying
so. It touches nothing on this computer. A new page or dialog only has to be in `SCENES`.

`scripts/test-settings-used.py` finds settings that are saved but that nothing reads.

Build with `--features look` to save a picture of any page without opening a window:

```sh
smalltalkai-settings --snap out.png --scene SCENE --size 900x640 --scale 1
```

`SMALLTALKAI_LOOK_AS=android` or `linux` shows it as it looks there. Check light and
dark, English and Arabic, and the phone size 412x860.

On Windows, `python scripts/test-settings-windows.py` opens every dialog and every list in one as
real windows, on a desktop nobody sees, in English, in Arabic and enlarged. It finds empty strips,
contents that are cut off and windows outside the screen. `--focus` checks that closing them goes
back to Settings; it uses the screen for some seconds, so `check.py` leaves it out. Add a new
dialog to `dialogs()` in `settings/src/window_check.rs`.

Provider tests use a local server and must never use a saved API key. For an opt-in
check against the provider in the ignored local `.env`, run
`python scripts/test-cleanup-live.py`. It prints each answer for review, and is not part of
the normal validation because answers vary.

## VR

`uv run scripts/vr-test.py` uses the VR keyboard and subtitles like a person, in a private SteamVR
with two pretend controllers and no headset. `--shots FOLDER` saves what the headset would show,
and `--game "PROGRAM|OPTION"` does it inside a game. See [VR](vr.md).

## Linux X11 shortcut E2E

Run `python3 scripts/test-linux-abort.py` after building `smalltalkai-linux`,
`smalltalkai-ctl`, and `smalltalkai-readerctl`. The test uses a private D-Bus
session and Xvfb with `busctl` and `xdotool`. It exercises tray Abort and the
Cancel shortcut against the same daemon PID, checks that dictation stops while
the Reader is slow, and verifies that Abort reaps its children and leaves an
absent Reader stopped. With the Fedora RPM installed, use
`--bin-dir /usr/lib/smalltalkai` to test the packaged binaries.

Clipboard delivery regression: `python scripts/test-linux-paste.py` creates a
disposable Xvfb server and controlled Tk editor, runs the production Linux paste
path with immediate, 800 ms and 2500 ms clipboard reads, and checks exactly one
Unicode insertion and retained clipboard content. It requires Xvfb, xclip,
xdotool and Python Tkinter, and never uses the live desktop clipboard. The Rust
clipboard tests also cover delayed publication, failure, cancellation, timeout,
stalled readers and user-copy changes. Windows full smoke covers delayed reads,
full-format restoration after verified insertion, new user copies and unknown
targets retaining the transcript; these checks require native Windows.

The native X11 shortcut listener has an opt-in end-to-end test. It needs `Xvfb`, `xdpyinfo`, and `xdotool`:

```bash
Xvfb :99 -screen 0 1024x768x24 -nolisten tcp
DISPLAY=:99 SMALLTALKAI_X11_E2E=1 cargo test --bin smalltalkai-linux x11_global_shortcut_end_to_end -- --nocapture
```

The test registers `Meta+Z` through the production X11 parser and passive-grab path, synthesizes the chord with `xdotool`, and requires the corresponding X11 key event. The ordinary test suite skips external X-server interaction unless `SMALLTALKAI_X11_E2E` is set.

## Run AutoHotkey validation and runtime smoke only

```bat
scripts\test-ahk-full.cmd
```

The runner resolves AutoHotkey v2 from:

```text
%ProgramFiles%\AutoHotkey\v2\AutoHotkey64.exe
%ProgramFiles%\AutoHotkey\v2\AutoHotkey.exe
```

It first runs load-time validation with:

```text
/ErrorStdOut=UTF-8 /Validate
```

That sends AHK load errors to stderr instead of opening modal GUI error dialogs.

Validated entry points:

```text
ahk\smalltalkai.ahk
ahk\tests\hotkeys-manual.ahk
ahk\tests\ipc-smoke.ahk
ahk\tests\typing-smoke.ahk
ahk\tests\notices-smoke.ahk
ahk\tests\tray-smoke.ahk
ahk\tests\text-transform-smoke.ahk
ahk\tests\tabprotocol-retry-smoke.ahk
ahk\tests\full-smoke.ahk
```

Runtime smoke scripts:

```text
hotkeys-manual.ahk
  parser and runtime binding smoke

typing-smoke.ahk
  typed queue behavior, foreground mismatch cancellation, and completion acknowledgement

notices-smoke.ahk
  messages without the capture service: the system tooltip stays as long as the app's own

tray-smoke.ahk
  menu pictures, and the tray icon and tip with and without a model in memory

text-transform-smoke.ahk
  punctuation removal, lowercase conversion, and combined transform

tabprotocol-retry-smoke.ahk
  reproduces an exclusive Windows file lock and verifies bounded read retry

ipc-smoke.ahk
  authenticated capture-service ping and graceful shutdown

full-smoke.ahk
  isolated capture service, microphone/model listing, real model test,
  unload verification, recording-start prewarm, restart/reconnect,
  one hello world typed check, Ctrl+V paste, Ctrl+Shift+V paste,
  and custom non-text clipboard-format restoration, a RichEdit target restored
  through the clipboard read receipt, and an unread paste restored after its timeout
```

The typing and paste checks intentionally use only `hello world` in controlled temporary edit boxes. Do not turn them into large keyboard simulations.

When investigating Windows typing latency, run `ahk/tests/instant-typing-latency.ahk` with AutoHotkey v2. It prints the character count and the milliseconds to first and last input in a private native Edit control. It also checks selection replacement, clipboard preservation, and that the text goes to the window that is active when it is sent.

`python scripts/test-paste-clipboard.py` checks pasting while other programs read the clipboard first, hold it for a moment or hold it for good, while the app reads late or never, and while an app that tries only once (as Notepad does) pastes next to programs that watch the clipboard. It uses a private window station with its own clipboard, so it never touches the desktop. It takes about a minute.

It takes the focus briefly and discards a trial if the test input loses it.

## Manual release checklist

`python scripts/test-recording-worker-reuse.py` uses the real capture service and
microphone with an isolated copy of the test-only worker (never delivered through
the desktop shell). Build `smalltalkai-capture` and `smalltalkai_mock_infer` in debug
first. It checks interruption of a blocked transcription, replacement warm-up
during the new recording, repeated ready-worker reuse without model notices,
rapid model switches with no obsolete transcript, and that the service says when a model
enters and leaves the memory (the green dot). The Rust lifecycle tests
also verify readiness resets after idle exit and warm-up stays skipped after a
successful real request. The KDE routing test checks real English/Arabic models
and shared-model reuse through `model_reused` events.

Automation does not replace a final desktop pass. Before publishing a release, manually verify:

```text
physical microphone capture and transcription
CapsLock+S hold and release
plain Caps Lock tap
extra modifiers, left/right Ctrl, left/right Alt, and AltGr layouts
rapid repeated dictations
runtime hotkey reassignment
disable and re-enable hotkey
switching windows before the text is ready: it goes to the active window
Unicode transcript delivery
capture-service restart and reconnect
AHK GUI responsiveness during model test/download/transcription
tray Reload App action
tray commands and stateful enable/disable label
startup shortcut creation and removal
microphone selection followed by audio-service restart
compact stationary waveform placement near the cursor on each monitor
model loading, loaded, and unloaded tooltip notices
RAM and VRAM cleanup after explicit unload and idle timeout
release packaging with build-distribution.cmd
```

For memory-specific measurements, see `docs/memory-cleanup-validation.md`.

Linux desktop regression: `python scripts/test-linux-language.py --switch-layouts` briefly switches configured KDE English/Arabic layouts, verifies recording-start selection through authenticated capture IPC, tests both real models, unloads the worker, and restores the layout. For NVIDIA verification use `python scripts/test-inference-devices.py --mode both --language both --expect-gpu "NVIDIA GeForce RTX 3050 Ti"`; it requires the native selected-device log and an exact worker PID with NVIDIA VRAM allocation.

The Linux language regression also checks silent skipped starts, real shell toggle/stop state and clipboard preservation, and worker PID reuse when English and Arabic share a model. The Windows full smoke checks skipped starts and explicitly selects its installed fixture models; run `scripts\test-full.cmd` when validating on Windows. Windows cross-compilation verifies build compatibility but does not replace native keyboard, AHK, or Vulkan desktop tests; report those checks as unvalidated when no Windows host is available.

### Retry and clean clipboard delivery

X11 and GNOME bar: `python3 scripts/test-linux-x11-overlay.py`, after `cargo build --bin overlay-e2e`. It starts its own X server and checks that the bar shows, moves, and lets clicks through to the window below.

X11 paste coverage: `scripts/test-linux-paste.py`, after `cargo build --workspace --bins`. It starts its own X server and accessibility bus, never the user's desktop, and runs `test-linux-clean-clipboard.py` inside, which must not be run alone. It checks a paste into programs that read the clipboard at once, after 0.8 s and after 2.5 s; a global shortcut; repeating the last dictation with the exact cached text into the current editor, without recording, inference or writing it to disk; large X11 INCR transfers, history-exclusion hints and yielding to user copies. For typing and pasting on KDE Wayland use `test-portal-input-e2e.py`. Under WSL, `/tmp/.X11-unix` is read-only: run these in `unshare -m` with an own `/tmp`.

The retry fixture holds Meta/Ctrl on that private display and requires the CLI to wait, then insert exactly once after release. It asserts progress, submission, empty-cache and failure notices. Rust tests also cover arming on press, quick release, duplicate press/release events, and accepting the next deliberate retry. The wrapper removes inherited Wayland/accessibility connections and uses a private runtime directory and D-Bus session. Render the English/Arabic retry notices with `overlay-e2e --offscreen`; live KDE portal timing still requires a user desktop pass.

Rust tests exercise bounded cache replacement, stale/cancelled/empty writes, and schema-10 defaults/explicit option-off. Settings browser regressions exercise shortcut capture and Save/reload of the clean option. Windows full smoke checks delayed Edit consumption, full-format restoration, single-character Unicode publication, marker DWORD values and option-off retention. Native Windows AHK checks require Windows; cross-builds do not replace them.

### Windows tooltip

`overlay-e2e --offscreen` also runs on Windows and writes every tooltip state in
both themes at 100%, 150% and 200% scale. After `cargo build --bin overlay-e2e`,
`python scripts/test-windows-tooltip.py --private` checks the real window on a
private desktop: it does not activate, notices extend the bars, the region
picker keeps it hidden, and a held shortcut shows the list. `--measure` reports
CPU time, private memory and GDI objects for each phase there.

### One tooltip

After `cargo build --workspace --bins`, `python scripts/test-one-tooltip.py` starts
the real service and Reader on a private Windows desktop or X server. It counts the
visible tooltips while a text is read and dictation begins, and fails when there are
ever two. Under WSL it needs the same `unshare -m` as the X11 tests above.

### Overlay output loss

Run `cargo build --bin overlay-e2e`, then `python scripts/test-linux-overlay-output-loss.py`.
It starts a private D-Bus session and a two-output virtual KWin and drives
`overlay-e2e --scripted`. It disables the output under the visible recording
overlay with `kscreen-doctor`, then re-enables it, as a laptop lid close does.
It requires the overlay thread to survive KWin's layer-shell `closed` event
and to map the overlay again for the current recording, the next recording,
and a later notice. Before this fix, `closed` ended the overlay thread silently.
Dictation kept working, but no indicator appeared until the service restarted.
The test never connects to the user's desktop.

## Isolated Wayland clipboard restoration

Build `smalltalkai-linux` and the native paste helper, then run:

```sh
python scripts/test-linux-unicode-input.py
```

The harness creates a private D-Bus session, XDG home/runtime and virtual KWin compositor. It never sends input or clipboard requests to the user's desktop. It exercises the production clipboard transaction and paste helper against real GTK and Kitty targets, compares original text, custom binary and PNG formats after restoration, and covers Retry routing and selection replacement. The earlier rejected native keysym experiment's Kitty wire-order evidence is retained under ignored `artifacts/linux-unicode-failure/`.

The Wayland harness also offers 37 image MIME types and three serialized slow
image conversions. It verifies paste completion and byte-exact restoration of
every format, plus failure before selection replacement for a stalled source.

### Resident current clipboard buffer

Run `python scripts/test-linux-unicode-input.py --cache-only` after building
`smalltalkai-linux` and the production paste helper. It starts the resident
buffer on a private KWin compositor, warms a slow multi-format image once, and
requires paste readiness within 1.5 seconds without rereading the original
image provider. It checks repeated warm reuse, exact full-format restoration,
cancellation of a stalled backup by newer text copies, replacement by a new
image with different bytes, sharing a transfer already in progress, rejection
of incomplete backups, copy races during paste, and an empty clipboard.
Disabling prefetch must retain the currently restored selection until the next
external copy, then exit without leaving its socket behind.
The fixture records MIME request names only, so a warm hit can be distinguished
from another full backup. The original cold-owner suite remains separate.

`python3 scripts/test-linux-clipboard-cache.py` checks the same buffer without a
keyboard: eight pastes, each followed by the original text or binary clipboard,
and an idle buffer that never wakes up. It needs a compositor with
ext-data-control. KWin 6.3 has none, so pass `--compositor sway` with Sway 1.12
or later there.

The GTK fixtures in the Wayland clipboard suite disable their own AT-SPI bridge:
Fedora GTK3 can crash in its key-snooper callback list with the private registry,
and the deliberately stalled image provider must not block unrelated foreground
accessibility queries. The real paste helper stays unchanged. Accessible-text
insertion is tested separately by the private X11 `test-linux-paste.py` suite.

## Clipboard buffer diagnostics

The private Wayland cache suite also checks ordered buffering/ready phase events; Rust tests check bounded event retention and fast-transcript delivery waiting for shortcut release. `overlay-e2e --offscreen` renders the buffer notices in English and Arabic without opening a host window.

### Shortcut reminders

`python scripts/test-shortcut-reminders.py` exercises the real Linux and control
CLIs and Settings HTTP action against an authenticated loopback capture fixture.
It asserts that showing shortcuts sends no recording, cancellation or delivery
commands. Native Windows smoke also covers shortcut registration and commands.

Retry delivery regressions hold the modifiers beyond the old two-second notice
timeout, require delivery registration before release, require each progress
update to name a registered session, and require completion after delivery.
Rust checks that registration rejects active/newer work. Windows native smoke
also exercises BeginDelivery and waiting/typing progress commands.

Keycap rendering checks cover standard emoji glyph availability, punctuation
and plus/bracket keys, exclusion of ordinary bracketed notices, intact keycaps
when wrapping, and bounding boxes in both English and Arabic. Offscreen renders
also capture the four assigned shortcut example at native tooltip dimensions.

## Integrated reading and optional assets

`cargo test --workspace --all-targets` includes the reader contracts, framed worker protocol, generation cancellation, provider/OCR validation and downloader fixture-server tests. The downloader tests exercise successful atomic activation, checksum rejection, cancellation and archive-path validation without public network or desktop access.

`python scripts/test-reader-service.py` exercises the real media CLI and a private reader controller; it requires built binaries and local model/runtime assets. `python scripts/test-reader-live.py` additionally requires PipeWire, WirePlumber, a private D-Bus session and GPU assets, and uses a private null sink rather than host playback. Consult each script's `--help` for asset paths and prerequisites. `python scripts/test-linux-selection-copy.py` uses a private Xvfb and D-Bus session to exercise selection reads; its source lists its desktop test dependencies and required built helper. These harnesses do not replace a manual installed-desktop pass. Native Windows runtime checks require a Windows host; cross-compilation alone does not validate them.

### Speech preparation and shared Abort

Run `python3 scripts/test-tts-pronunciation.py` for file-only GPU pronunciation probes when the documented local models are available. It never plays audio; recognizer output is diagnostic, especially for Arabic. The private live-reader harness also exercises capture/control Cancel against active reading and verifies Cancel does not start an absent reader. Rust coverage includes one shared tray Abort action and rejection of late OCR clipboard commits.

## RemoteDesktop default delivery

On the KDE Wayland desktop, after compiling `smalltalkai-linux`, `smalltalkai-ctl` and the native helper, run `/usr/bin/python3 scripts/test-linux-portal-input.py`. It creates a temporary editor and isolated settings, and may show the keyboard-control permission dialog. It exercises real default Unicode paste twice, including portal restoration; cached transcription is a fixture. Logs stay in its printed temporary artifacts directory.

Add `--typing` to the same live harness to exercise selectable Type mode instead. This checks exact repeated multilingual insertion and compares clipboard formats and bytes before/after. Current Type uses the shared EIS text broker. Historical AT-SPI results do not validate this path; use the private portal-input E2E above for unattended checks.

Read-along regression desktop pass: `/usr/bin/python3 scripts/test-read-along-desktop.py --overlap --focus-change --transient-empty --unchanged-once`, then repeat with `--no-prefetch`. The target window is created before a competing window, focus is moved away and back, the first Space is ignored, and the next page initially renders blank. Require exact bounded key behavior, no Space in the competitor, and actual second-page OCR/audio. A private test permission token is retained in the user runtime directory to exercise restoration across fresh test processes.

For a rendered dialogue box, run the desktop harness with `--game-dialogue --fullscreen` using Python with GTK3, Cairo and PyOpenGL installed. Its text is uploaded as an OpenGL texture and must survive window capture/OCR/page turning. It records the GL renderer. No commercial game assets are used.

For actual OpenAI interoperability, run `python scripts/test-openai-server-e2e.py` in an environment with the official `openai` SDK and Cairo. It uses installed local model assets with private headless host/client profiles, never OpenAI cloud. It checks SDK authentication/discovery, real WAV TTS, image OCR through chat completions and Responses, multipart STT, warm reuse, app-client TTS/OCR/STT with local fallback disabled, disconnected STT fallback, idle process exit and reload. Server/client logs stay in its printed private temporary directory.

### Portal input and privacy regression on Linux

```sh
python scripts/test-portal-input-e2e.py
python scripts/test-openai-server-e2e.py
python scripts/test-read-along-desktop.py --overlap --focus-change --transient-empty --unchanged-once
python scripts/test-read-along-desktop.py --overlap --focus-change --transient-empty --unchanged-once --no-prefetch
python scripts/test-read-along-desktop.py --game-dialogue --fullscreen
```

The portal-input harness provisions a private KWin compositor and D-Bus session;
it relays the private compositor's EIS FD and does not change user permissions.
The host read-along harness requires an already authorized test grant. The SDK
harness requires Python `openai` and verifies headless local server/client
interoperability, lazy worker reuse/unload, fallback, request deadlines,
temporary-file cleanup and content-free default logs. It makes no cloud calls.
The game fixture is an actual OpenGL-rendered fullscreen dialogue surface; it
does not establish compatibility with a specific commercial game or Proton.

### Repeat saved reading area

`python scripts/test-read-along-desktop.py --repeat-region` selects a region once in an isolated test profile, performs real OCR and speech, changes the dialogue manually, and repeats the saved area. It asserts new OCR output and audio frames without a second selection or a page-advance key. Reader unit tests cover stale completion protection; root tests cover choosing the newest reader or dictation action without transferring payloads.

`python scripts/test-read-along-desktop.py --hud-progress` verifies that real playback retains current text while independent next-page capture/OCR/TTS progress is available. HUD formatter tests cover stale activity metadata and suppressing shortcut hints only for read-along. `overlay-e2e --offscreen` includes English and Arabic current-sentence/next-page examples.

## Recorded actions

Before a desktop handoff, record a short repeated-key action and a modifier
chord, then test Stop and target focus changes in an isolated target window.
Check prefetch both enabled and disabled, including mixed local/remote OCR and
speech providers. Portal support depends on the compositor/backend; see
[recorded-action research](research/recorded-actions.md). Native Windows and
compositor playback are not established by browser or fake-backend tests.

Read-along streaming: `cargo test -p smalltalkai-reader chunk_stream::tests` verifies early
first-chunk delivery, FIFO metadata, and cancellation of a full producer queue.
`cargo test -p reader-core text_prep::tests` covers literal English/Arabic
exclusions, case folding, phrases and word boundaries.
The native desktop pass `python scripts/test-read-along-desktop.py --repeat-read-along`
repeats the saved area while audio is active and checks fresh text without input.

On Windows, run `python scripts/test-read-along-windows.py --read-screen` and
repeat with `--fullscreen` for a borderless fullscreen window. The test verifies
picker cancellation, startup latency, tooltip hiding, the dimmed preview, and
speech from the selected pixels even when the target changes after the picker
opens. It samples the preview during a drag and checks for black frames.
Use `--prewarm-assets <assets-directory>` with installed Kokoro, PaddleOCR,
and Sherpa CPU assets to check that both workers load while the picker is
open and that consecutive screen reads reuse them.
Add `--local-read-along` to check that those workers stay loaded through
first audio, a single next page is ready before current playback ends, and
Next plays the prepared page. Repeat with `--ocr-device cuda` and installed
CUDA runtime assets to exercise CUDA OCR with CPU Kokoro. Without local
assets, use `--advance space` for the native Windows Space advance path. The default recorded-action test checks that the page
settle delay starts after the final modifier release.

`python scripts/test-read-along-remote.py` builds real OCR/TTS helper binaries and
runs a private-profile HTTP integration test. It verifies client-sized speech
requests, excluded words, unit metadata, and OCR completing while a TTS request
is blocked. It uses generated PNG/PCM fixtures and no desktop or playback device.
A native desktop run is still required for region selection and hotkey input.

HUD regression: `cargo test --workspace normal_and_read_along_huds_share_visible_chunk_progress`
checks the same visible counter in both reading modes and locales.
`cargo test -p smalltalkai-reader failed_new_read_does_not_publish` checks stale-session
cleanup and saved-area retry eligibility after an initial OCR failure.

Portal session ownership: after `cargo build -p smalltalkai-reader`, run
`python scripts/test-portal-session-lifecycle.py` with `dbus-next` and
`dbus-run-session` installed. It uses a private bus and no desktop/input devices.
Ten setup attempts cover denied starts, granted sessions with failed EIS setup,
canceled consent and cancellation while CreateSession is pending. Require ten
explicit closes and zero live sessions. The unchanged installed binary provides
a differential baseline via `SMALLTALKAI_TEST_READERD=/usr/lib/smalltalkai/smalltalkai-reader`.
Run the existing `scripts/test-portal-input-e2e.py` private KWin pass to check
normal Unicode input, cancellation, macros, pointer use and clipboard recovery.
