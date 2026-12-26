#!/usr/bin/env python3
"""Static checks for the Linux/Wayland overhaul.

These checks intentionally avoid Rust toolchain requirements so they can run in
minimal CI containers. They do not replace `cargo test --all-targets`.
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
errors: list[str] = []

def source(path: str, without: tuple[str, ...] = ()) -> str:
    """A file, or every Rust file of a folder."""
    p = ROOT / path
    files = [f for f in sorted(p.glob("*.rs")) if f.stem not in without] if p.is_dir() else [p]
    return "\n".join(f.read_text(encoding="utf-8") for f in files)


def need(path: str, *needles: str) -> str:
    p = ROOT / path
    if not p.exists():
        errors.append(f"missing {path}")
        return ""
    body = source(path)
    for needle in needles:
        if needle not in body:
            errors.append(f"{path} missing {needle!r}")
    return body


need("Cargo.toml", 'features = ["pipewire", "pulseaudio"]', 'libloading = "0.9"')
need(
    "src/capture/audio.rs",
    'cfg(any(windows, target_os = "linux"))',
    'reader_core::audio_devices::{default_host, picker_id}',
    'choose_input_device_id',
    '.filter(|device| device.id().is_ok_and',
    'cfg(target_os = "linux")',
)
need("src/infer/parakeet_native.rs", "select_native_gpu_device", "preferred_gpu_device", "ggml_backend_dev_type", "gpu_unavailable: the selected runtime requires an available physical GPU", 'libparakeet.so', 'parakeet.so', 'parakeet_capi_load')
need("src/capture/inference_supervisor.rs", 'native_paths::configure_worker_libraries')
need("reader/crates/reader-core/src/native_paths.rs", 'LD_LIBRARY_PATH', 'DYLD_LIBRARY_PATH',
     'asset_receipt', 'dependency.required')
need("src/config.rs", 'pub struct GeneralConfig', 'pub struct AudioConfig', 'language_runtimes', 'parakeet_native_library_candidates')
need("src/capture/input_language.rs", "org.kde.KeyboardLayouts", "getLayoutsList", "getLayout", "xkb::get_state", "_XKB_RULES_NAMES", "language_from_layout", "live_keyboard_language")
need("src/capture/process.rs", 'use anyhow::Context;', 'use anyhow::Result;', 'kill')
need("Cargo.toml", 'name = "smalltalkai-linux"', 'path = "src/bin/smalltalkai_linux/main.rs"')
linux_shell = need(
    "src/bin/smalltalkai_linux",
    'name = "smalltalkai-linux"',
    'Toggle',
    'InstallUserService',
    'ConfigureShortcuts',
    'GlobalShortcuts',
    'portal_shortcuts_loop',
    'wl-copy',
)
if 'smalltalkai-settings.desktop' in linux_shell:
    errors.append("The user service installer must expose Settings through the tray")
need("src/capture/overlay_model.rs", 'ascii_visualizer', 'render_overlay_text', 'OverlayPrimary', 'RecordingIndicators')
need("src/capture/overlay_win32.rs", 'windows_tooltip_text', 'overlay_panel')
# KWin closes layer surfaces when their output is disabled (laptop lid). That
# must only recreate the surface; exiting the overlay thread hides every later
# recording indicator for the rest of the process.
linux_overlay = need("src/capture/overlay_linux.rs", "recreate_after", "CLOSED_RETRY_MAX", "fn new_output")
closed_handler = linux_overlay.split("fn closed(", 1)[-1].split("\n    }\n", 1)[0]
if "self.exit = true" in closed_handler or "self.destroy_layer()" not in closed_handler:
    errors.append("Linux overlay must recreate, not exit, when the compositor closes its layer surface")
if not (ROOT / "scripts/test-linux-overlay-output-loss.py").is_file():
    errors.append("missing scripts/test-linux-overlay-output-loss.py")
need("resources/smalltalkai-paste.c", 'adapted from OpenWhispr', 'PASTE_MODE_SHIFT_INSERT', '--detect-terminal', '--active-app', 'active_app_atspi', 'RemoteDesktop', '--ctrl-v', 'force_ctrl_v ? PASTE_MODE_CTRL_V')
need("src/bin/smalltalkai_linux", 'desktop_input', 'send_paste_key', '"kind":"text"')
need("reader/crates/smalltalkai-reader/src/read_along_capture/kde_backend.rs", 'workspace.stackingOrder', 'crate::portal_input::run', 'fn input_ready', 'smalltalkai-kwin-query.lock', 'unload_script')
need("reader/crates/smalltalkai-reader/src/portal_input.rs", 'DeviceType::KEYBOARD', 'PersistMode::ExplicitlyRevoked', 'restore_token', 'KeyState::Released', 'connect_to_eis', 'canceled')
need("scripts/build-smalltalkai-paste.py", 'libx11 development packages missing', 'HAVE_GIO')
need("src/common/clipboard.rs", "output_bounded", "--foreground", "text/plain;charset=utf-8", "owner.verify()", "dictation superseded", "MAX_READ")
need("src/bin/smalltalkai_linux", "acquire_clipboard_lock", "file.try_lock()", "invalidate_delivery_session", "clipboard.verify()", "transcript retained in clipboard")
if "fn read_clipboard(" in linux_shell or "from_millis(80)" in linux_shell or 'Ok("pasted")' in linux_shell:
    errors.append("Linux paste must verify publication and must not restore previous text on a timer")
need("scripts/test-linux-paste.py", "-displayfd", "SMALLTALKAI_PASTE_X11_E2E", '"WAYLAND_DISPLAY", "WAYLAND_SOCKET", "AT_SPI_BUS_ADDRESS"', 'XDG_RUNTIME_DIR=str(runtime)', 'DBUS_SESSION_BUS_ADDRESS=', "x11_delayed_paste_end_to_end")
need("src/bin/smalltalkai_linux", "RetryShortcutGate", "wait_retry_modifiers", "ShellCommand::BeginDelivery", "notice.retryEmpty", "notice.retryFailed", "DETECTABLE_AUTO_REPEAT")
need("docs/linux-wayland.md", 'Shared shortcut fields remain in JSON', 'Same Parakeet backend model', 'smalltalkai configure-shortcuts')

need("src/common/clipboard.rs", 'publish_private', '--sensitive')
need("src/common/private_clipboard.rs", 'x-kde-passwordManagerHint', 'INCR', 'MAX_PAYLOAD')
need("src/bin/smalltalkai_linux", 'LinuxCommand::Repeat', 'shortcuts::ACTIONS', 'desktop_input', 'service_request')
need("src/shortcuts.rs", 'id: "retry"', 'retry_delivery_hotkey')
helper_source = need("resources/smalltalkai-paste.c", 'ATSPI_ROLE_PASSWORD_TEXT', 'g_dbus_connection_call_sync')
for obsolete in ['XTestFakeKeyEvent', 'paste_via_uinput', 'insert_text_direct', 'activate_window(']:
    if obsolete in helper_source:
        errors.append(f"Linux helper retains forbidden input path: {obsolete}")
for path in ['src/bin/smalltalkai_linux', 'reader/crates/smalltalkai-reader/src', 'reader/crates/smalltalkai-reader/src/read_along_capture/kde_backend.rs']:
    body = source(path, ("tests",)).split("#[cfg(test)]\nmod tests")[0]
    if re.search(r'(?:Command|ProcessCommand)::new\("(?:ydotool|wtype|xdotool)"\)', body):
        # xdotool may be used only for read-only active-window observation.
        if path != 'reader/crates/smalltalkai-reader/src':
            errors.append(f"{path} retains a legacy input executable")
need("scripts/test-linux-clean-clipboard.py", 'test_retry', 'application/x-smalltalkai-test', 'UTF8_STRING', 'empty retry cancelled work')
need("src/common/wayland_clipboard.rs", 'x-kde-passwordManagerHint', 'read_finished', 'state.cancelled.contains(&(epoch, true))', 'MAX_TOTAL', 'clipboard changed during backup', 'read_backups', 'BACKUP_LIMIT', 'BACKUP_STALL_LIMIT', 'pending formats:', 'serve_cache_daemon', 'proxy_stdio', 'read_bounded_line', 'SO_PEERCRED', 'cached_offer')
need("src/bin/smalltalkai_linux", 'preserving_paste', 'ClipboardTransaction', 'notice.clipboardPreserveUnavailable', 'retry_feedback_does_not_claim_clipboard_fallback_was_pasted', 'wayland_clipboard::BACKUP_LIMIT')
need("src/bin/smalltalkai_linux", "wait_record_release", "record_release_gate", "start_clipboard_notice_observer", "clipboard_buffer_notices", "paste stage=waiting-for-read")
need("src/common/wayland_clipboard.rs", "CachePhase", "publish_event", "status.events.len() == 32", "next.events = std::mem::take", "instance: std::process::id()")
need("scripts/test-linux-unicode-input.py", '--virtual', 'DBUS_SESSION_BUS_ADDRESS', 'application/x-smalltalkai-e2e', 'image/png', 'clipboard_cache_regression', '--cache-only', 'ready_latency_limit')

# Host Registry requires a desktop entry matching the registered app ID.
portal_app_id = re.search(
    r'const LINUX_DESKTOP_ID: &str = "([^"]+)";', (ROOT / "src/config.rs").read_text()
)
if not portal_app_id:
    errors.append("Linux portal app ID is missing")
else:
    desktop = f"packaging/linux/{portal_app_id[1]}.desktop"
    need(desktop, 'Exec=smalltalkai launch')
    need("packaging/linux/container-build.sh", desktop)
    need("packaging/linux/fedora/smalltalkai.spec", f"/usr/share/applications/{portal_app_id[1]}.desktop")

readerd_desktop = need(
    "packaging/linux/smalltalkai-reader.desktop",
    "Exec=/usr/lib/smalltalkai/smalltalkai-reader",
    "NoDisplay=true",
    "X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2",
)
need("packaging/linux/container-build.sh", "smalltalkai-reader.desktop")
need("packaging/linux/fedora/smalltalkai.spec", "/usr/share/applications/smalltalkai-reader.desktop")
reader_identity = need("reader/crates/smalltalkai-reader/src/portal_identity.rs", "io.github.yosef0H4.smalltalkai", "register_host_app")
need("packaging/linux/io.github.yosef0H4.smalltalkai.desktop", "Name=SmallTalkAI", "Icon=smalltalkai")
if portal_app_id and reader_identity and portal_app_id[1] not in reader_identity:
    errors.append("smalltalkai-reader and the Linux shell must register the same portal app ID")
readerd_main = need("reader/crates/smalltalkai-reader/src", "portal_identity::register()", "ensure_host_desktop_entry")
if "fn start_desktop_integrations" in readerd_main:
    desktop_setup = readerd_main.split("fn start_desktop_integrations", 1)[1].split("fn read_selection_hotkey", 1)[0]
    if "portal_identity::register()" not in desktop_setup:
        errors.append("smalltalkai-reader must register portal identity before starting desktop integrations")
if "ashpd::register_host_app(" in source("reader/crates/smalltalkai-reader/src", ("portal_identity",)):
    errors.append("smalltalkai-reader must not re-register the portal identity in a portal retry loop")
need("reader/crates/smalltalkai-reader/src/read_along_capture.rs", "kde_backend::KdeBackend")
need("reader/crates/smalltalkai-reader/src/read_along_capture/kde_backend.rs", "CaptureWindow", "slurp", "portal_input", "active_uuid")

# Installed packages must keep mutable data outside their read-only runtime.
need("src/config.rs", 'fn home(shared:', '.join("smalltalkai")', 'SMALLTALKAI_HOME')
need("packaging/linux/smalltalkai-linux.service", 'ExecStart=/usr/bin/smalltalkai daemon', 'WantedBy=graphical-session.target')
package_build = need("packaging/linux/container-build.sh", '--locked', 'linux-installation', 'assets/catalog/downloads.json', '-p smalltalkai-reader', 'atspi_', 'g_dbus_', 'XTestFakeKeyEvent', 'scripts/prepare-linux-package-source.py')
need("packaging/linux/container-build.sh", 'fixtures/parakeet-smoke.wav', 'fixtures/asr/arabic-sa.wav')
need("scripts/check.py", 'scripts/test-linux-package-source.py')
if '--bins' in package_build or 'smalltalkai_mock_infer' in package_build:
    errors.append("Linux packages must explicitly select production binaries")
need("scripts/test-linux-package.py", 'bundled-runtimes', 'smalltalkai/config.json', 'data/smalltalkai/models', 'Settings(env')

# Public source snapshots must exclude local agent permissions and coverage data.
need("scripts/package-linux-release.sh", "ls-files --cached --deduplicate", "':!.claude'", "':!lcov.info'", "':!.env'")


need("src/bin/smalltalkai_capture", "begin_delivery_session", "OverlayPrimary::WaitingForKeys")
need("src/common/shell_protocol.rs", 'DeliveryProgress', 'PreparingClipboard', 'WaitingForPaste')
need("src/bin/smalltalkai_linux", 'service_request(', 'config.output.delivery_for_app(identity.as_deref())', 'fn paste_key_uses_the_resolved_delivery_mode')
need("scripts/test-linux-unicode-input.py", 'zero PRIMARY transfers', 'Smart Paste displaced original PRIMARY owner')

need("src/infer/parakeet_native.rs", 'pcm_with_end_context', 'END_CONTEXT_SAMPLES', 'end_context_keeps_the_complete_original_audio')
need("src/bin/smalltalkai_linux", 'DeliveryPhase::Typing')
need("scripts/test-inference-end-context.py", 'expected_last_word', 'struct.pack')

need("src/assets.rs", "Sha256", "Unsafe archive path", "Download cancelled", "Activating verified asset")
need("src/reader.rs", "SMALLTALKAI_EMBEDDED_READER", "SMALLTALKAI_READER_DATA")

# rpmbuild stops at a listed file that nothing installs, after an hour of building.
spec = need("packaging/linux/fedora/smalltalkai.spec", "%files")
staging = need("packaging/linux/container-build.sh", "install ")
for path in re.findall(r"^%license (\S+)$", spec, re.MULTILINE):
    if path.rsplit("/", 1)[1] not in staging:
        errors.append(f"the Fedora package lists {path}, but the build never installs it")

if errors:
    for error in errors:
        print(f"FAIL: {error}")
    sys.exit(1)

print("PASS: Linux static overhaul checks")
