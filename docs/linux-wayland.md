# SmallTalkAI Linux / Wayland overhaul

This branch keeps the original SmallTalkAI memory model but replaces the Windows
AutoHotkey shell with a Rust Linux shell.

## What changed

- **No AutoHotkey on Linux.** The Linux entry point is the Rust binary `smalltalkai-linux`.
- **Shared shortcut fields remain in JSON.** On KDE, and on GNOME since 48, the
  desktop owns the actual keys, so Settings shows those and cannot change them. On Hyprland,
  X11 and older GNOME the app binds the keys from Settings itself.
- **Shared Settings UI.** Run `smalltalkai-linux settings`; it launches the same
  native Settings window used on Windows.
- **Same Parakeet backend model.** `smalltalkai-infer` loads the Parakeet C API
  from `parakeet.dll` on Windows or `libparakeet.so` / `parakeet.so` on Linux.
- **Same RAM-saving design.** Only the disposable inference worker loads the
  GGUF model. The capture daemon records audio and supervises the worker. When
  the worker idles out, process exit releases RAM/VRAM.
- **Linux audio via CPAL.** The microphone capture path now builds on Linux too.
- **Persistent microphone preference.** An empty `audio_device_contains` follows
  ALSA's `default` capture PCM. A saved CPAL/ALSA device ID is preferred when
  present and falls back to the system default while absent. Linux polls input
  topology changes, switches back as soon as the preferred device returns, and
  shows the same fallback/restored overlay notices as Windows.
  Linux device labels include the ALSA PCM name so duplicate hardware/plugin
  entries remain distinguishable.
- **One input path, chosen by what the desktop offers.** The local reader
  controller sends typing, paste/copy shortcuts and read-along keys/clicks. See
  [Sending text](#sending-text). The OpenWhispr-derived helper retains read-only
  app/selection observation and portal shortcuts; it never sends input.

## Installation

For Ubuntu, Fedora and Arch/Omarchy, use the installable packages described in
[Linux packages](linux-installation.md). The commands below are for checkout
development, whose settings and runtime paths stay isolated from installed apps.

## Build

For desktop use, build and install the native package:

```bash
scripts/package-linux-release.sh fedora  # or arch, or ubuntu
```

Cargo build outputs are for isolated tests only. See the installation guide for
DNF, Pacman and APT installation; do not launch the desktop app from a build directory.

The optional read-only app/selection helper needs X11, GIO and AT-SPI
headers. Clipboard transport uses wl-clipboard on Wayland.

## Runtime layout

Settings downloads the engine and the models. To use your own files, set
`speech.runtime_dir` and `speech.model_dir` in `~/.config/smalltalkai/config.json`.
The complete canonical nested schema is documented in `docs/configuration.md`.
Desktop settings still own Linux shortcut assignment.

CPAL uses ALSA as this build's Linux host. On PipeWire or PulseAudio desktops,
ensure the ALSA `default`, `pipewire`, or `pulse` PCM is configured and usable.
Prefer symbolic card PCM IDs (for example `plughw:CARD=Snowball,DEV=0`) over
numeric card-order IDs such as `plughw:CARD=1,DEV=0`, because numeric ALSA card
ordering can change after reconnects or reboots.

## Start the daemon

After installing the package:

```bash
smalltalkai daemon
```

The package already supplies the systemd user service:

```bash
systemctl --user daemon-reload
systemctl --user enable --now smalltalkai-linux.service
```

## Bind desktop shortcuts

Wayland automatically binds shortcuts through the portal when the app starts.
Use Settings → Shortcuts → **Set up shortcuts**, or request configuration again:

```bash
smalltalkai configure-shortcuts
```

On Wayland this requests the active portal session’s configuration UI. The app
must be running; portal failures appear in Settings instead of opening an
unrelated desktop panel. Previously approved bindings may skip the first-run
dialog. Desktop-managed shortcuts open the detected desktop settings instead.
If no compatible settings application is detected in that mode, the command
prints the manual commands below. The same happens with version 1 of the portal, which
has no window for the keys.

A quick sentence gets a shortcut with its **Shortcut…** button. The app then asks the
desktop for one more shortcut, and the desktop asks for its keys. **Refresh** in Settings,
or `smalltalkai refresh-shortcuts`, reads all keys from the desktop again.

### Hyprland and Omarchy

Hyprland's portal registers the names of shortcuts but never gives them keys. The
app binds the keys itself over Hyprland's socket while it runs, and binds them
again after a configuration reload. Your Hyprland files are not changed. A key
that is already in use is never taken: Alt, Ctrl or Shift is added to the
suggested key instead, so Cancel is `Super+Alt+X` on Omarchy.

### GNOME and Ubuntu

GNOME's portal has shortcuts since version 48, so Ubuntu 26.04 asks for them once like
KDE does. Ubuntu 24.04 has GNOME 46. There the app adds its keys to GNOME's own custom
shortcuts while it runs and takes them away when it closes. It never takes a key that is
already in use: Alt, Ctrl or Shift is added instead. GNOME tells nothing about letting go
of such a key, so recording always starts and stops with a press.

GNOME has no Wayland layers. The dictation bar and the subtitles are small X11 windows
there, shown through XWayland, as they are on an X11 desktop.

### When the portal restarts

An update or a crash can restart the desktop portal while the app runs. The app
notices this and asks for its shortcuts again, so nothing has to be reopened.

### Other desktops

Print the commands:

```bash
smalltalkai print-shortcut-commands
```

Bind these in your desktop's shortcut settings:

```text
Toggle dictation: smalltalkai toggle
Cancel dictation: smalltalkai cancel
Retry last action: smalltalkai repeat
Show shortcuts:   smalltalkai show-shortcuts
Switch delivery:  smalltalkai cycle-delivery
Toggle AI cleanup: smalltalkai toggle-cleanup
Read selection:   smalltalkai read-selection
Listen to copies: smalltalkai listen-clipboard
Read along:       smalltalkai read-along
Read screen:      smalltalkai read-region
Copy screen text: smalltalkai copy-region
Unload model:     smalltalkai unload-model
Stop daemon:      smalltalkai shutdown
```

Recommended first shortcut: `Super+Alt+Space` for toggle. Caps Lock and true
hold-to-record are intentionally not required for the Linux MVP.

## Sending text

The app asks for each way in this order and uses the first one the desktop has.
It never decides by the name of the distribution.

| Way | Desktops | Permission |
|---|---|---|
| RemoteDesktop portal with EIS | KDE Plasma, GNOME | Asked once, then remembered |
| Wayland virtual keyboard and pointer | Hyprland, Sway and other wlroots-style desktops | None |
| XTEST | X11 | None |
| Copy to the clipboard, with a notice | Anything else | None |

The next way is tried only when the desktop does not have the one before. A
portal permission that was refused stays refused: the app does not go around it.

**Type** sends the characters themselves:

- Through the portal it needs EIS text, which came with libei 1.6. Without it, as
  on Fedora 44, the text is pasted and the clipboard is put back.
- The virtual keyboard gets a layout holding the characters of the text, so any
  language works. Text with emoji is pasted, as Chromium cannot take them as keys.

Typing honors pacing, stops when canceled, and stops when another window comes to
the front. It does not replay uncertain partial text.

**Pasting** keeps the clipboard: it is put back once the window has read the text.
On X11 this goes through the X11 clipboard. So does GNOME, which lets only the
focused window use the Wayland clipboard but keeps both in step. GNOME also does
not say which app has the focus, so there the app presses Shift+Insert, which
pastes in terminals and in other windows.

## Paste behavior

Settings offers actions: Type, Smart Paste, Ctrl+V, Ctrl+Shift+V, Shift+Insert
and Clipboard. Legacy backend names in JSON are accepted and normalized to
`auto`; the delivery cycle deduplicates by action. Hotkey registration,
screenshot capture, clipboard transport and read-only selection access remain
separate operations.

The compositor grants portal keyboard control once and may restore it using the
private rotating restore token. Pointer control is requested only for a click
action. Revoked grants can require consent again. Remote HTTP inference endpoints
cannot access the local input broker.

Page-turn shortcuts use physical key events, with modifiers joined by `+`, for
example `Ctrl+PageDown`. Input always acts on the foreground window; read-along
waits for its selected window to return instead of changing focus. Clicks use
compositor logical input regions and fail when coordinates cannot be safely
mapped.

Smart Paste looks up the focused application in **Smart Paste rules**. The
terminal defaults send Ctrl+Shift+V. Exact app IDs take priority over `*name*`
substring rules. With no match, Smart Paste sends Ctrl+V. Pick an open window
to use its app ID, or enter one yourself. Remove rules individually or use
the group reset button to restore the defaults. Rules apply only while Smart
Paste is selected. Type uses the configured typing speed.

With **Keep clipboard clean** enabled, Wayland clipboard transactions save all
formats in memory, publish dictation privately, and send the selected paste
shortcut. They restore the original formats after a completed text transfer and
a quiet period; Shift+Insert also preserves PRIMARY. New copies cancel restore.
Failed backup or unconfirmed transfer keeps the original clipboard and leaves
Retry available. A transfer proves a client read the bytes, not universal editor
insertion. X11 preservation remains unavailable. Clipboard mode explicitly
copies, and preservation-disabled paste retains the dictation for manual paste.

## System tray

The daemon publishes a freedesktop StatusNotifierItem used natively by KDE.
Left-click opens Settings. The context menu can start or stop recording, open
Settings, unload the speech model, or close SmallTalkAI. Closing shuts down the
capture service cleanly, so systemd's `Restart=on-failure` does not reopen it.

With clipboard preservation disabled, publish the text and send the configured
paste shortcut. A failed shortcut leaves the text available for manual paste.

For terminals, use:

```bash
smalltalkai toggle --shift-insert
```

or bind the stop/toggle shortcut with `--shift-insert` if your terminal drops
`Ctrl+V`.

## Process model

```text
smalltalkai-linux daemon
  └── smalltalkai-capture        # always-running, lightweight audio + IPC
        └── smalltalkai-infer    # disposable Parakeet worker, model lives here
```

The capture process checks for an idle worker every 250 ms. Once the configured
`idle_worker_timeout_secs` passes, it asks the worker to exit. If the worker is
blocked, the supervisor terminates the exact child PID. This is the memory
cleanup guarantee: the OS reclaims model RAM/VRAM when the worker process exits.
