# Linux packages

The Linux release builds produce three x86_64 packages:

- Fedora 44: `smalltalkai-0.3.1-80.fc44.x86_64.rpm`
- Arch Linux / Omarchy: `smalltalkai-0.3.1-41-x86_64.pkg.tar.zst`
- Ubuntu 24.04 and 26.04, Debian 13: `smalltalkai_0.3.1-1_amd64.deb`

These packages include the app, Settings, reading/OCR workers, paste helper and Arabic fonts.
Native runtimes and models are optional downloads in Settings → Models.
Choose Parakeet CUDA or Vulkan for dictation and assign a runtime, model and device
for each keyboard language. Reading offers Kokoro for English, Spanish, French, Italian, Portuguese, Hindi and Chinese, and Supertonic 3
for 31 languages, including Arabic. Automatic text-language routing has a general
fallback and optional language overrides. Local OCR uses the bilingual Arabic/
English PaddleOCR model with a CPU or CUDA ONNX runtime. These inference runtimes and models are optional downloads; the package includes the compressed fastText language-identification model (CC BY-SA 3.0) for automatic text routing. No Python interpreter is needed.
No source checkout, Cargo, Node.js or Python is needed to run the installed app.
Settings opens in its own window. A working ALSA/PipeWire audio setup is needed for dictation and playback. GPU inference uses the selected runtime and a compatible installed graphics driver. CPU inference is also available inside the runtimes.

## Install

From the directory containing your downloaded package:

```sh
# Fedora 44
sudo dnf install ./smalltalkai-0.3.1-80.fc44.x86_64.rpm

# Arch / Omarchy (update the system first, as usual for Arch packages)
sudo pacman -Syu
sudo pacman -U ./smalltalkai-0.3.1-41-x86_64.pkg.tar.zst

# Ubuntu / Debian
sudo apt install ./smalltalkai_0.3.1-1_amd64.deb
```

After installing or upgrading, reload the user service definitions from your
desktop session:

```sh
systemctl --user daemon-reload
```

Open **SmallTalkAI** from the application menu or run `smalltalkai` to start the
service and open Settings. Opening the app again reuses the running service.

On Wayland, the first launch requests desktop shortcut permission. Use
Settings → Shortcuts → **Set up shortcuts** to reopen the portal configuration.
KDE and GNOME keep the keys themselves, so Settings only shows which ones they have;
**Refresh** reads them again. Previously approved shortcuts may be restored without another permission dialog.
Typing, paste/copy shortcuts and read-along advancement separately use the XDG
RemoteDesktop portal. Its private restore tokens remember approved sessions
until revoked by the compositor. The Dictation page selects actions, not injection
tools. Where the desktop cannot type text for an app, as on Fedora 44, Type pastes
instead and puts your clipboard back.

Hyprland, which Omarchy uses, has no RemoteDesktop portal. There the app uses the
desktop's virtual keyboard, and no permission is asked. It also binds its own
shortcuts while it runs, without changing your Hyprland files.
See [Linux and Wayland](linux-wayland.md#sending-text).

New installations start without a selected model or downloaded runtime. Open
Settings → Models to install the required runtime and model, then select
them in Settings → Models. Then try a short recording in an ordinary text editor.

## Start at login and quit for the current session

The package leaves automatic startup off until you enable it for your account.
Turn on **Start with my computer** in Settings while SmallTalkAI is running to
start it in the tray at each graphical login. The same from a terminal, as your
regular user:

```sh
systemctl --user enable smalltalkai-linux.service
```

Choose **Exit SmallTalkAI** in the tray to stop the app. It stays closed until
you open it again or log in to a new desktop session. Closing the Settings
window leaves the tray and dictation running.

After quitting, check that login startup is enabled and the service is stopped:

```sh
systemctl --user is-enabled smalltalkai-linux.service  # enabled
systemctl --user is-active smalltalkai-linux.service   # inactive
```

## Settings and models

Settings and state use the stable `installed` profile under
`~/.config/smalltalkai/` and
`~/.local/share/smalltalkai/`. Downloaded optional assets default to
`~/.local/share/smalltalkai/assets/`. XDG directory overrides
are respected. The binaries are installed under `/usr/lib/smalltalkai/`.

This rebrand starts with a fresh profile. Uninstall the previous app before
installing SmallTalkAI. Set up your models and credentials again, and use
**Set up shortcuts** in Settings to register the new KDE portal identity.

## Switching from a checkout installation

A service created with `install-user-service` overrides the packaged service.
Stop the old service and keep a backup of that override before trying the RPM:

```sh
systemctl --user disable --now smalltalkai-linux.service
mv ~/.config/systemd/user/smalltalkai-linux.service \
   ~/.config/systemd/user/smalltalkai-linux.service.checkout-backup
systemctl --user daemon-reload
systemctl --user start smalltalkai-linux.service
```

Run these commands only if that user service file exists. Verify the service now
uses `/usr/bin/smalltalkai`, rather than a checkout's `target/release` directory:

```sh
systemctl --user show smalltalkai-linux.service -p FragmentPath -p ExecStart
```

The installed profile starts independently; the checkout profile is preserved.
Install and select the required optional assets in installed Settings.
Old manually installed application-menu entries may still launch the checkout;
use `smalltalkai launch` during testing. If the menu starts a standalone reader
instead, check whether
`~/.local/share/applications/io.github.yosef0H4.smalltalkai.desktop` runs
`smalltalkai-readerctl read-selection`. Move that old entry outside the applications
directory to restore the packaged launcher. Rebind any desktop shortcuts that contain
a checkout path to `smalltalkai toggle`, `smalltalkai cancel`, etc.; the app's
built-in shortcuts can also be configured in Settings.

To go back to the checkout, stop the packaged service, restore the backed-up
user service file, reload systemd and start the service again. Do not delete
user settings or model folders when uninstalling a package.

## Build locally with Podman

Every desktop build must be installed through DNF, Pacman or APT before launching it.
Do not run the app from `target/` or the frontend `dist/` directory. Isolated
automated tests may still use build outputs.

From a checkout with rootless Podman available:

```sh
scripts/package-linux-release.sh fedora
scripts/package-linux-release.sh arch
scripts/package-linux-release.sh ubuntu
# or build all of them
scripts/package-linux-release.sh all
```

The containers install their own build dependencies, build with the locked Cargo
dependencies and compile the full paste helper. Optional runtime downloads are verified when installed. Each package is built against its own
distribution's libraries. Output goes to the ignored
`artifacts/linux-release/` directory; nothing is installed on the host and
nothing is uploaded to GitHub. The matching source archive, build information
and checksums are retained beside the packages.

`python3 scripts/test-linux-package.py` is an installed-package smoke test for
an isolated container. It checks the Settings operations, shared-library
closure, an empty optional-runtime state, paste-helper features and writable user model paths
without accessing a microphone, clipboard or graphical session. Container
smoke tests do not replace a real desktop dictation test on each distribution.

Fedora 44 packages are for Fedora 44; Arch packages are for a current Arch-based
system. The `.deb` is built on Ubuntu 24.04, and its smoke test runs on Ubuntu 24.04,
Ubuntu 26.04 and Debian 13. They are not universal Linux binaries. Windows packaging remains separate.

## Inspect clipboard buffering

Enable Settings → System → Diagnostics → **Clipboard buffer notices**, then Save. This developer option is off by default. Each current copy shows a buffering notice followed by ready or failed in the existing overlay. New copies replace unfinished buffers. For metadata-only troubleshooting logs, run `journalctl --user -u smalltalkai-linux.service --since "5 minutes ago"`; copied content is never included in buffer logs.

A build uses two CPU cores and 4 GB of memory. Set `SMALLTALKAI_BUILD_CPUS=8` and
`SMALLTALKAI_BUILD_MEMORY=14g` for a faster one.

For repeated local test builds, `SMALLTALKAI_REUSE_BUILDER=1` reuses an existing
Podman builder instead of refreshing its base image and toolchain. Omit this
flag to rebuild the builder. Package installation smoke tests still run.
