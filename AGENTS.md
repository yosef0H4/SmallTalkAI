# Agent notes

## Installed Linux desktop workflow

For this user's desktop, always build a native package and install it through
the distribution's package manager before testing or restarting the app.
On Fedora, use `scripts/package-linux-release.sh fedora` and install the RPM
with DNF. On Arch/Omarchy, build the Arch package and install it with Pacman. On
Ubuntu and Debian, build `ubuntu` and install the `.deb` with APT.
Launch the installed `smalltalkai` command or packaged user service. Do not
register services, launchers, or desktop shortcuts pointing at `target/`,
`dist/`, or another checkout build directory.

Build outputs may still be used for isolated Rust, API, offscreen,
and private-desktop tests. Preserve user settings and models during package
upgrades. Building a package does not authorize publishing a GitHub release.

Read these files before editing:

```text
docs/architecture.md
docs/ahk-v2-research.md
docs/current-behavior-inventory.md
docs/testing.md
docs/memory-cleanup-validation.md
```

## Fast builds

Keep the build folder. The next build reuses it and takes seconds; without it,
every build starts over and takes minutes. Do not run `cargo clean`, and do not
make extra target directories (`CARGO_TARGET_DIR`, `C:\tmp\...`): each starts
from nothing and grows by gigabytes.

Cargo never deletes the old versions it replaces. `scripts/prune-target.py`
does, and keeps the newest ones. `scripts/check.py`, `android/build-apk.py` and
`scripts/build-distribution.ps1` run it at the end. In the package output
directory, keep only the latest package for each platform and format.

While working, use the smallest command that answers the question:

| To | Run |
|---|---|
| see whether it compiles | `cargo check -p smalltalkai -p smalltalkai-settings` |
| test the core | `cargo test -p smalltalkai --lib [name]` |
| see Settings | `cargo build -p smalltalkai-settings` |
| check everything so far | `python scripts/check.py` |
| try it on a phone | `python android/build-apk.py --quick` |
| try the Windows installer | `scripts\build-distribution.ps1 -SkipTests -Quick` |

Group edits and build once. Build the phone app or the installer when there is
something to try, not after every edit. Leave out `--quick` and `-Quick` for a
version to share: those builds are smaller and faster to run, but take minutes.
When a long build runs in the background, wait for its notification instead of
polling with `sleep`.

Tests must be able to find a bug. Do not write one that checks that a source
file contains some text, and delete a test that only fails when code is moved.

## Finding your way

| To change | Look in |
|---|---|
| Voice typing: recording, commands to the service, results | `src/bin/smalltalkai_capture/` |
| The Linux tray, shortcuts and pasting | `src/bin/smalltalkai_linux/` |
| The Windows tray, shortcuts and pasting | `ahk/` |
| Settings and what is allowed in them | `src/config.rs`, `src/config/` |
| The Settings window, one file for each page | `settings/src/pages/`, `models.rs`, `subtitles.rs`, `vr.rs` |
| What the Settings window asks for | `src/settings.rs` |
| Reading aloud, reading along, text in pictures, the HTTP server | `reader/crates/smalltalkai-reader/src/` |
| The voices | `reader/crates/smalltalkai-tts/` |
| Subtitles | `src/subtitles/`, see `docs/subtitles.md` |
| The keyboard and subtitles in VR | `vr/`, see `docs/vr.md` |
| Shared by several of them: the colours, the voice bars, sound file headers, the clipboard | `src/common/` |
| The Android keyboard and app | `android/` |

Each file begins with a line that says what it is for. Give a new topic a file of its own instead
of adding it to `main.rs`; about 1000 lines is a good time to split one. In the programs that were
split this way, a file begins with `use super::*;` and `main.rs` keeps the shared types.

`cargo crap --workspace --exclude "vendor/**" --top 20` lists the functions that are hardest to
change safely (`cargo install cargo-crap`). It is a hint for what to simplify next, not a rule.
Before you change one of them, look for a test that covers it, or write one.

## Hard architecture boundaries

Share feature logic, action identifiers, state transitions, and English and
Arabic strings across Windows, Linux, and Android wherever the feature applies.
Fix shared engine and dictation bugs at their source. Look in `src/common/`
before writing a helper, and move one there as soon as a second program needs it. Kotlin keeps its own copy only of what it draws, with
a test that compares the two (see `src/common/colors.rs`). After a fix, check every affected
platform. Use the same audio chunking, transcript assembly, text transforms,
and worker timeout rules across platforms. Keep platform-specific delivery in
its adapter, including Android's native text insertion and the desktop typing
and paste modes.

Settings is one Rust window (`settings/`, drawn with Rune) for Windows, Linux
and Android. A new setting shows on every platform; `settings/src/platform.rs`
lists what a platform leaves out. Do not write lists of what a platform may show.
Kotlin is only for what Android requires: the keyboard, services and tiles.
There is no JavaScript in this project, and no web page.

Settings conventions:

- Give each `section` its keys in `AREAS`, so its own "Reset" works. A test checks them.
- Build elements with `crate::still`, not directly with `rune`: nothing fades.
- On a phone, controls are taller and pages are reached from the bottom.
- Name things with the words most people already know from other apps, in English and Arabic: CPU, GPU,
  clipboard, log, screenshot, OCR, "Delivery mode", "Caps Lock mode". Do not replace a known word with a
  description ("processor", "what I copied", "how the text is written"). A choice is a short name with
  short values, such as "Caps Lock mode: Normal / Always off". Show the device's name.
- Language detection may be automatic. Devices, engines and models are chosen by the user;
  a phone starts with the CPU.

Strings are in `assets/locales/`: `{en,ar}.json` for Settings and
`desktop.{en,ar}.json` for the desktop shell. After changing them, run
`python scripts/locales.py`, which regenerates the AHK adapter. Check both entry
points when changing a shortcut, tray action, Settings workflow, or status message.
Keep OS-specific windowing, input, and packaging in their existing adapters.

```text
AHK owns tray, hotkeys, startup registration, target-window safety,
text transforms, final typing, clipboard-preserving paste delivery, and app reload.

smalltalkai-capture owns CPAL audio, the fast Win32 overlay, shell IPC, downloads,
recording-start model prewarm, lifecycle tooltip notices, and worker supervision.

smalltalkai-infer is the only active process allowed to load parakeet.dll or GGUF models.
```

Do not reintroduce in-process Parakeet loading under `src/capture/`.

Do not remove the Windows resource build pipeline:

```text
build.rs
resources\windows.rc
resources\smalltalkai.exe.manifest
```

The manifest activates Common Controls v6 so Win32 tooltips use modern Windows visual styles.

## AutoHotkey v2 rules

Do not copy AHK v1 syntax into `ahk/`. Every executable AHK entry point starts with:

```ahk
#Requires AutoHotkey v2.0
#SingleInstance Force
```

Be careful with AHK v2 name shadowing. Do not name locals after constructors or classes on the same assignment line. For example, avoid:

```ahk
gui := Gui(...)
typist := Typist(...)
```

Use names such as:

```ahk
window := Gui(...)
typistInstance := Typist(...)
```

AHK helper response files can briefly produce Windows sharing violation error 32. Keep the bounded retry in `ahk\lib\TabProtocol.ahk` and its regression smoke test.

Paste delivery must preserve the complete clipboard, not only text. Keep the `ClipboardAll()` backup, guarded restore, clipboard sequence-number check, and the non-text clipboard-format E2E assertion.

## Required pre-commit validation

Before committing code changes, run this on the current platform:

```sh
python scripts/check.py --commit
```

It runs formatting, Clippy, the Rust tests, the source checks and the tests that
start the real programs. `--list` shows the commands.

For keyboard routing or inference changes, run the applicable real-device tests
documented in `docs/testing.md`.

When AHK, capture, inference or packaging changed on Windows, run the complete
native suite. It is `check.py --commit` followed by `scripts\test-ahk-full.cmd`:

```bat
scripts\test-full.cmd
```

`scripts\test-ahk-full.cmd` rebuilds the current release binaries before executing AHK smoke tests. This is intentional: do not validate AHK behavior against stale `target\release` binaries.

When Windows-specific code changes on Linux, also cross-compile and run Clippy
for the Windows target when its toolchain is available. Report native Windows
runtime checks as unvalidated when no Windows host is available; their absence
does not block a commit after the current platform's validation passes.

## Targeted test commands

Run only Rust tests:

```powershell
cargo test --all-targets
```

Run only source and IPC checks:

```powershell
.\scripts\test-static.ps1
```

If PowerShell execution policy blocks unsigned scripts, use:

```bat
python scripts\verify-static.py
python tools\ipc-poc\test_poc.py
```

Run only AHK validation and runtime smoke tests:

```bat
scripts\test-ahk-full.cmd
```

## AutoHotkey suite coverage

The AHK runner validates every entry point with:

```text
/ErrorStdOut=UTF-8 /Validate
```

This catches load-time AHK errors without modal GUI error dialogs.

It then runs:

```text
ahk\tests\hotkeys-manual.ahk
ahk\tests\typing-smoke.ahk
ahk\tests\notices-smoke.ahk
ahk\tests\tray-smoke.ahk
ahk\tests\text-transform-smoke.ahk
ahk\tests\tabprotocol-retry-smoke.ahk
ahk\tests\ipc-smoke.ahk
ahk\tests\full-smoke.ahk
```

The full AHK smoke uses an isolated temporary config and state file and covers:

```text
capture-service startup and authenticated ping
microphone and model listing
real model-test transcription
worker unload and PID disappearance
recording-start model prewarm before transcription
capture-service restart and reconnect
one controlled hello world typed-delivery check
Ctrl+V paste delivery
Ctrl+Shift+V paste delivery
restoration of a custom non-text clipboard object format
```

Do not expand the typing test into a large keyboard simulation. `hello world` is deliberately enough to exercise the normal path without causing unnecessary input activity.

For Settings layout work, save pictures without opening a window; see `docs/testing.md`.

## Rust suite coverage

`cargo test --all-targets` includes unit tests and the real-child-process lifecycle suite in `tests\worker_lifecycle.rs`.

The lifecycle tests cover:

```text
lazy worker launch
warm reuse
idle exit
model-switch recycle
crash recovery
blocked inference exact-PID forced termination
Unicode transcript transport
```

The mock worker is test-only. Do not ship `smalltalkai_mock_infer` in release packaging.

## Static verifier responsibilities

`scripts\verify-static.py` protects invariants that are easy to regress during refactors, including:

```text
AHK v2 entry directives
split Rust binary architecture
Parakeet isolation in smalltalkai-infer
Common Controls v6 manifest embedding
loopback authenticated IPC boundaries
clipboard-preserving paste implementation
TabProtocol sharing-violation retry
recording-start worker warm-up
release lockfile hygiene
mock-worker exclusion from release packaging
```

When adding an architectural feature, extend the static verifier and the relevant runtime smoke test together.

## Manual release checks

Automation is not a substitute for a final desktop pass. Before publishing a release, manually verify:

```text
physical microphone dictation
configured hold-to-record chord and Caps Lock tap behavior
compact stationary waveform appearance
model loaded and unloaded tooltip notices, and the green dot on the tooltip and tray icon
tray Reload App action
startup shortcut creation/removal
microphone switch followed by audio-service restart
typing and paste delivery into representative applications
RAM and VRAM cleanup after unload and idle timeout
release packaging
```

Use git history as the reference for old monolith behavior; the archived monolith tree is no longer present in the working tree.
