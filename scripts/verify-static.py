#!/usr/bin/env python3
"""Dependency-free source audit for the split SmallTalkAI architecture.

This intentionally does not pretend to be a Rust compiler or an AutoHotkey runtime.
It checks facts that neither the compilers nor the tests can see. Do not add checks that a
source file contains some phrase: they break on every refactor and find no bugs. Write a test.
"""
from pathlib import Path
import hashlib
import json
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
errors: list[str] = []

language_model = root / "assets/language/lid.176.ftz"
if not language_model.is_file() or hashlib.sha256(language_model.read_bytes()).hexdigest() != "8f3472cfe8738a7b6099e8e999c3cbfae0dcd15696aac7d7738a8039db603e83":
    errors.append("bundled fastText language model is missing or differs from its pinned hash")
for license_file in ["assets/language/ATTRIBUTION.md", "assets/language/LICENSE-CC-BY-SA-3.0.txt"]:
    if not (root / license_file).is_file():
        errors.append(f"missing language-model license: {license_file}")

def text(path: str) -> str:
    p = root / path
    if not p.exists():
        errors.append(f"missing {path}")
        return ""
    return p.read_text(encoding="utf-8")


def need(path: str, *needles: str) -> str:
    body = text(path)
    for needle in needles:
        if needle not in body:
            errors.append(f"{path} missing {needle!r}")
    return body


def forbid(path: str, *needles: str) -> str:
    body = text(path)
    for needle in needles:
        if needle in body:
            errors.append(f"{path} unexpectedly contains {needle!r}")
    return body


required_files = [
    "ahk/smalltalkai.ahk",
    "ahk/lib/Config.ahk", "ahk/lib/Hotkeys.ahk", "ahk/lib/IpcClient.ahk",
    "ahk/lib/Logging.ahk", "ahk/lib/Notices.ahk", "ahk/lib/ProcessSupervisor.ahk",
    "ahk/lib/TabProtocol.ahk", "ahk/lib/Tray.ahk", "ahk/lib/Typist.ahk", "ahk/lib/Utils.ahk",
    "src/bin/smalltalkai_capture/main.rs", "src/bin/smalltalkai_infer.rs", "src/bin/smalltalkai_ctl.rs", "src/bin/smalltalkai_mock_infer.rs",
    "settings/Cargo.toml", "settings/src/main.rs", "settings/src/lib.rs", "settings/src/pages.rs", "settings/src/words.rs",
    "assets/locales/en.json", "assets/locales/ar.json", "scripts/locales.py",
    "src/capture/audio.rs", "src/capture/inference_supervisor.rs", "src/capture/ipc_server.rs", "src/capture/process.rs",
    "src/infer/parakeet_native.rs", "src/infer/protocol.rs", "src/common/shell_protocol.rs",
    "docs/ahk-v2-research.md", "docs/current-behavior-inventory.md", "docs/ipc-decision.md",
    "docs/architecture.md", "docs/configuration.md", "docs/packaging.md",
    "docs/memory-cleanup-validation.md", "docs/testing.md", "docs/change-manifest.md",
    "tools/ipc-poc/mock_service.py", "tools/ipc-poc/test_poc.py", "tools/ipc-poc/README.md",
    "scripts/build-release.ps1", "scripts/run-dev.ps1", "scripts/package-release.ps1",
    "scripts/memory-cleanup-validation.ps1",
    "build.rs", "resources/smalltalkai.exe.manifest", "resources/windows.rc",
    "tests/worker_lifecycle.rs",
]
for path in required_files:
    need(path)
for path in ["fixtures/parakeet-smoke.wav"]:
    if not (root / path).is_file():
        errors.append(f"missing {path}")

# Localization is shared across browser, Rust and generated AHK; speech routing stays separate.
locale_check = subprocess.run([sys.executable, "scripts/locales.py", "--check"], cwd=root, capture_output=True, text=True)
if locale_check.returncode:
    errors.append("localization catalogs or generated AHK translations are stale: " + (locale_check.stderr or locale_check.stdout).strip())
# One program and one language: no web interface may come back.
web = subprocess.run(["git", "ls-files", "-co", "--exclude-standard", "--", "*.js", "*.ts", "*.tsx", "*.cjs", "*.mjs", "*.svelte", "*.css", "*.html"], cwd=root, capture_output=True, text=True).stdout.split("\n")
web = [path for path in web if path and (root / path).is_file()]
if web:
    errors.append("web sources in a native app: " + ", ".join(web[:5]))

# OCR bundles declare their complete pipeline; the worker must not select one
# fixed recognizer/dictionary for every model shown in Settings.
download_catalog = {asset["id"]: asset for asset in json.loads(text("assets/catalog/downloads.json"))}
for model in json.loads(text("assets/catalog/modules.json"))["models"]:
    if model["feature"] != "ocr":
        continue
    profile = model.get("paddle", {})
    required = download_catalog.get(model["asset"], {}).get("required", [])
    for part in ("detector", "recognizer", "dictionary"):
        filename = profile.get(part, "")
        if not filename or Path(filename).name != filename or "\\" in filename or filename not in required:
            errors.append(f"{model['id']} has an invalid or missing OCR {part} bundle file")

# Application releases should commit a fresh lockfile after the first Windows build.
gitignore = text(".gitignore")
if any(line.strip() == "Cargo.lock" for line in gitignore.splitlines()):
    errors.append("Cargo.lock must not be ignored; generate and commit a fresh release lockfile on Windows")

# Every executable AHK entry point is v2-only.
directives = "#Requires AutoHotkey v2.0\n#SingleInstance Force"
for path in sorted((root / "ahk/tests").glob("*.ahk")):
    head = "\n".join(path.read_text(encoding="utf-8").lstrip("\ufeff").splitlines()[:2])
    if head != directives:
        errors.append(f"{path.relative_to(root)} missing mandatory v2 entry directives")

# The active Cargo graph is split; the archived monolith is not compiled.
cargo = forbid("Cargo.toml", "slint", "tray-icon", "global-hotkey")
need("Cargo.toml", '"Win32_System_Threading"')
lib = forbid("src/lib.rs", "pub mod parakeet_native;", "pub mod protocol;")
if (root / "src/main.rs").exists():
    errors.append("legacy src/main.rs is still active")
if (root / "ui/settings.slint").exists():
    errors.append("inactive Slint settings UI must not be kept in the active tree")
for stale_script in [
    "scripts/apply_perf_patch.py",
    "scripts/apply_remaining_patch.py",
    "scripts/fix_models_cache.py",
    "scripts/patch_refresh_models.py",
    "scripts/patch_settings_gui.py",
]:
    if (root / stale_script).exists():
        errors.append(f"stale one-off patch helper remains in active tree: {stale_script}")
for binary in ["smalltalkai_capture", "smalltalkai_infer", "smalltalkai_ctl"]:
    if not {f"src/bin/{binary}.rs", f"src/bin/{binary}/main.rs"} & set(required_files):
        errors.append(f"required split binary not registered in verifier: {binary}")

# Windows visual styles require an embedded Common Controls v6 manifest.
need("Cargo.toml", 'build = "build.rs"', 'embed-resource = "3"')
need("build.rs", 'resources/windows.rc', 'resources/smalltalkai.exe.manifest', 'manifest_required()')
need("resources/windows.rc", '1 24 "smalltalkai.exe.manifest"')
need("resources/smalltalkai.exe.manifest", 'Microsoft.Windows.Common-Controls', 'version="6.0.0.0"', 'PerMonitorV2', 'asInvoker')

# Capture is lightweight and must never load Parakeet.
active_capture = "\n".join(p.read_text(encoding="utf-8") for p in (root / "src/capture").glob("*.rs"))
capture_bin = "\n".join(p.read_text(encoding="utf-8") for p in (root / "src/bin/smalltalkai_capture").glob("*.rs"))
for needle in ["ParakeetNative", "parakeet_capi_"]:
    if needle in active_capture or needle in capture_bin:
        errors.append(f"capture service imports native Parakeet loader token {needle!r}")
all_active_rs = {p.relative_to(root).as_posix(): p.read_text(encoding="utf-8") for p in (root / "src").rglob("*.rs")}
loader_paths = [
    path
    for path, body in all_active_rs.items()
    if "use libloading::Library" in body or "libloading::Library" in body
]
allowed_loader_paths = {"src/infer/parakeet_native.rs", "src/infer/crispasr.rs", "src/capture/overlay_font.rs"}
if set(loader_paths) != allowed_loader_paths:
    errors.append(
        "libloading imports must be limited to the inference worker loaders and Linux font helper, "
        f"got {loader_paths}"
    )
# Windows regressions: LoadLibraryExW rejects forward slashes, device accessors
# live in ggml-base.dll, and unloading the OpenMP-backed CPU runtime crashes the
# worker on exit.
crispasr_body = text("src/infer/crispasr.rs")
if '.join("bin/' in crispasr_body or '.join("lib/' in crispasr_body:
    errors.append("src/infer/crispasr.rs must join runtime path components separately")
# A native inference library can hang forever, so every blocking exchange with the worker
# goes through the watchdog, which ends the worker process and reports why.
supervisor_body = text("src/capture/inference_supervisor.rs")
# Deadline math and transcript transforms are dependency-free so the Android bridge compiles the same files.
forbid("src/common/stuck_deadline.rs", "use crate::")
forbid("src/common/text_transform.rs", "use crate::")
# Four exchanges (language update, warm-up, transcription, WAV test) plus the startup
# handshake guard cover all six worker reads; a new unguarded read breaks this count.
if supervisor_body.count(".exchange(") != 4 or supervisor_body.count("let startup = self.watchdog.guard(") != 1 or supervisor_body.count("read_frame(&mut worker.stdout)") != 6:
    errors.append("src/capture/inference_supervisor.rs: every worker read must run inside exchange() or the startup watchdog guard")
need("scripts/onnxruntime-webgpu-adapters.patch", "SmallTalkAIWebGpuVisitAdaptersV1", "physical_info.adapterType != wgpu::AdapterType::CPU")
forbid("src/capture/overlay_model.rs", "fn recording_excerpt(")
forbid("resources/smalltalkai.iss", 'Source: "arabic-model\\')
forbid("resources/smalltalkai.iss", "parakeet-windows-cuda", "tdt_ctc-110m-f16.gguf")
need("src/cleanup/secrets.rs", "CredWriteW", "secret-tool", "SMALLTALKAI_AI_API_KEY")
forbid("src/config.rs", "pub api_key", "pub access_token", "pub refresh_token")
forbid("resources/smalltalkai.iss", "Invoke-WebRequest", "exit 0\"\"\"; StatusMsg: \"Downloading recommended speech model")
forbid("src/config.rs", "supports_vision")
forbid("src/bin/smalltalkai_capture/control.rs", "worker.lock().unwrap().worker_pid()", "worker.lock().unwrap().replace_config")

# AHK shell owns desktop behavior and supports safe typed or clipboard-backed delivery.
tray_ahk = text("ahk/lib/Tray.ahk")
for needle in ["SetColor", "SetPreferredAppMode", "FlushMenuThemes"]:
    if needle in tray_ahk:
        errors.append(f"tray menu must use the default Windows/AHK drawing path, but found {needle!r}")
for path in ["ahk/smalltalkai.ahk"]:
    body = text(path)
    for needle in ["GetProcAddress", "SetPreferredAppMode"]:
        if needle in body:
            errors.append(f"{path} must not set process-wide app theme state; found {needle!r}")
forbid("ahk/smalltalkai.ahk", "SettingsGui", "Gui(", "InputHook(")
hotkeys_ahk = text("ahk/lib/Hotkeys.ahk")
if '"*CapsLock & "' in hotkeys_ahk:
    errors.append("CapsLock custom combination must not prepend wildcard; combinations already wildcard-match")
need("ahk/hotkey-recorder.ahk", "#Requires AutoHotkey v2.0", "#SingleInstance Force", '#Include lib\\Utils.ahk', 'InputHook("L0")', 'input.KeyOpt("{CapsLock}", "S")', 'input.OnKeyDown := CaptureKeyDown', 'input.OnKeyUp := CaptureKeyUp', "HotkeySpec.Parse")
forbid("ahk/lib/Typist.ahk", "Sleep(60)", "SetTimer(this.timer, -400)")
need("assets/tray-menu.json", '"menu.copyRegion"', '"menu.abort"', '"menu.unloadAll"', '"reading.read_along_start"', '"menu.close"')
need(".env.example", "SMALLTALKAI_AI_API_KEY=", "SMALLTALKAI_AI_BASE_URL=", "SMALLTALKAI_AI_MODEL=")
forbid("src/config.rs", "typing_chunk_chars", "typing_interval_ms")

# The shell stays non-blocking for service calls and reconnects after a new capture PID.
ipc_ahk = text("ahk/lib/IpcClient.ahk")
if "RunWait(command" in ipc_ahk:
    errors.append("IpcClient.ahk service calls must be asynchronous")

# Public control IPC is loopback-only and versioned; Rust-to-Rust PCM stays framed.
need("src/capture/ipc_server.rs", 'TcpListener::bind("127.0.0.1:0")', "SHELL_PROTOCOL_VERSION", "protocol_mismatch", "unauthorized")

# Canonical schema-v2 config, partial downloads, and process-exit diagnostics are present.
need("scripts/build-distribution.ps1", "fixtures\\parakeet-smoke.wav", "AutoHotkey64.exe", "runtime\\smalltalkai.ahk", "runtime\\hotkey-recorder.ahk")
need("scripts/build-release.ps1", "--bin smalltalkai-capture --bin smalltalkai-infer --bin smalltalkai-ctl")

# Deterministic worker integration coverage exists but is intentionally not shipped.
if "--bins" in text("scripts/build-release.ps1"):
    errors.append("release build must not ship the mock inference binary via --bins")


need("ahk/action-replay.ahk", "#Requires AutoHotkey v2.0", "#SingleInstance Force", "OnExit(ReleaseHeld)", "CheckTarget()", "QueryPerformanceCounter", "SaveHeld()")

for overlay_adapter in ("src/capture/overlay_win32.rs", "src/capture/overlay_linux.rs"):
    forbid(overlay_adapter, "struct Notice", '"overlay.pasting"')
forbid("reader/crates/smalltalkai-readerctl/src/main.rs", "powershell")
forbid("ahk/smalltalkai.ahk", 'CallService("delivery-progress')
need("scripts/build-distribution.ps1", "'ahk\\action-replay.ahk'")

forbid("resources/smalltalkai.iss", "external download", "downloadmodel", "installarabic", '{app}\\models')
need("resources/smalltalkai.iss", "AppVersion={#SmallTalkAIVersion}", 'smalltalkai-infer.exe"; Parameters: "--help"')
need("scripts/build-distribution.ps1", "/DSmallTalkAIVersion=$PackageVersion", "Distribution payload unexpectedly contains an inference model")
# Compiled graphics programs survive a restart, and a loaded worker is warm before its first job.
need("scripts/sherpa-webgpu.patch", "dawnCacheInterface", "SMALLTALKAI_SHERPA_WEBGPU_CACHE")
# Cancel works in every busy state, and the one-handed side survives a restart.
need("scripts/sherpa-webgpu.patch", "SMALLTALKAI_SHERPA_WEBGPU_CPU_NODES", "forceCpuNodeNames")
need("android/build-engines.sh", "GGML_CPU_ARM_ARCH")
need("src/capture/state.rs", "authentication_token", "PublishedCaptureToken", "delete_capture_token")
need("src/capture_cli.rs", "state.authentication_token()")
# Subtitles: one engine, thin windows, plain choices.
# Locked subtitles are unlocked in the app or with the shortcut, and nowhere else.
forbid("assets/tray-menu.json", "subtitles_lock")
forbid("android/app/src/main/java/ai/smalltalk/android/Subtitles.kt", '"unlock"')
need("android/rust/src/lib.rs", "PARAKEET_THREADS")
# Waiting for the next piece of sound must not keep cores busy.
need("src/capture/inference_supervisor.rs", '"OMP_WAIT_POLICY", "PASSIVE"')
# Windows drops this sound after 30 ms, so it is read at every signal.
need("src/capture/computer_sound.rs", "app_process", "AUDCLNT_STREAMFLAGS_EVENTCALLBACK")
for path in ("src/subtitles/live.rs", "src/subtitles/service.rs", "src/subtitles/panel.rs"):
    forbid(path, "parakeet::", "crispasr")
# A person picks the CPU or the GPU; nothing picks for them later.
forbid("src/config.rs", "InferenceDevice::Auto", "auto_inference_device")
# The usual model for subtitles cannot start on a phone without Parakeet.
need("android/build-apk.py", "Missing Android Parakeet library", "libparakeet-{feature}.so")
if errors:
    print("STATIC VERIFY FAILED")
    print("\n".join(" - " + error for error in errors))
    sys.exit(1)
print("STATIC VERIFY PASSED")
