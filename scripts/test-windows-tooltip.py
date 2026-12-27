"""Probe the live Windows tooltip after cargo build --bin overlay-e2e.

Requires Pillow. Pass --arabic to inspect the shared Arabic content.
--private checks window behaviour on a private desktop, without Pillow and
without showing anything to the user. --measure reports CPU time and memory
there. SMALLTALKAI_OVERLAY_E2E overrides the binary.
"""
import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
CLASS_NAME = "SmallTalkAITooltip"
BINARY = os.environ.get("SMALLTALKAI_OVERLAY_E2E", str(ROOT / "target/debug/overlay-e2e.exe"))
OUTPUT = ROOT / "artifacts/windows-validation"
OUTPUT.mkdir(parents=True, exist_ok=True)
arabic = "--arabic" in sys.argv
reader = "--reader" in sys.argv
suffix = "-ar" if arabic else ""
u = C.WinDLL("user32", use_last_error=True)
u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
u.GetWindowRect.argtypes = [W.HWND, C.POINTER(W.RECT)]
u.IsWindowVisible.argtypes = [W.HWND]
u.GetWindowThreadProcessId.argtypes = [W.HWND, C.POINTER(W.DWORD)]
u.GetClassNameW.argtypes = [W.HWND, W.LPWSTR, C.c_int]
callback = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)


def private_desktop(mode):
    """Start the helper on a desktop nobody sees, and join it with this thread."""
    kernel = C.WinDLL("kernel32", use_last_error=True)
    kernel.CreateEventW.restype = W.HANDLE
    kernel.SetEvent.argtypes = [W.HANDLE]
    u.CreateDesktopW.restype = W.HANDLE
    u.CreateDesktopW.argtypes = [W.LPCWSTR, W.LPCWSTR, C.c_void_p, W.DWORD, W.DWORD, C.c_void_p]
    u.SetThreadDesktop.argtypes = [W.HANDLE]
    name = f"smalltalkai-tooltip-{os.getpid()}"
    desktop = u.CreateDesktopW(name, None, None, 0, 0x10000000, None)
    assert desktop and u.SetThreadDesktop(desktop), C.get_last_error()

    # subprocess cannot name a desktop, so call CreateProcess with its pipes.
    class Startup(C.Structure):
        _fields_ = [("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR), ("title", W.LPWSTR),
                    ("geometry", W.DWORD * 7), ("flags", W.DWORD), ("show", W.WORD), ("reserved2", W.WORD),
                    ("reserved3", C.c_void_p), ("stdin", W.HANDLE), ("stdout", W.HANDLE), ("stderr", W.HANDLE)]

    class Process(C.Structure):
        _fields_ = [("process", W.HANDLE), ("thread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD)]

    import msvcrt
    stdin_read, stdin_write = os.pipe()
    stdout_read, stdout_write = os.pipe()
    os.set_inheritable(stdin_read, True)
    os.set_inheritable(stdout_write, True)
    root = str(OUTPUT / "tooltip-profile")
    os.environ["SMALLTALKAI_RUNTIME_ROOT"] = root
    startup = Startup(cb=C.sizeof(Startup), desktop=name, flags=0x100, stdin=msvcrt.get_osfhandle(stdin_read),
                      stdout=msvcrt.get_osfhandle(stdout_write), stderr=msvcrt.get_osfhandle(stdout_write))
    process = Process()
    command = C.create_unicode_buffer(f'"{BINARY}" {mode}')
    assert kernel.CreateProcessW(None, command, None, None, True, 0x08000000, None, None,
                                 C.byref(startup), C.byref(process)), C.get_last_error()
    os.close(stdin_read)
    os.close(stdout_write)
    # The same per-installation name the shell and capture service derive.
    value = 0xCBF29CE484222325
    for byte in os.path.join(root, "home").encode():
        value = (value ^ byte) * 0x100000001B3 % 2**64
    instance = f"smalltalkai-{value:016x}"
    return kernel, process, os.fdopen(stdin_write, "w", encoding="utf-8", buffering=1), \
        os.fdopen(stdout_read, encoding="utf-8"), instance


def measure():
    kernel, process, _, output, _ = private_desktop("--measure")
    for line in output:
        print(line, end="", flush=True)


def private_checks():
    kernel, process, commands, output, instance = private_desktop("--scripted")
    u.GetWindowLongW.argtypes = [W.HWND, C.c_int]
    u.GetPropW.argtypes = u.RemovePropW.argtypes = [W.HWND, W.LPCWSTR]
    u.GetPropW.restype = u.RemovePropW.restype = W.HANDLE
    u.SetPropW.argtypes = [W.HWND, W.LPCWSTR, W.HANDLE]
    u.ShowWindowAsync.argtypes = [W.HWND, C.c_int]
    u.DestroyWindow.argtypes = [W.HWND]
    u.CreateWindowExW.restype = W.HWND
    u.CreateWindowExW.argtypes = [W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD, C.c_int, C.c_int, C.c_int, C.c_int,
                                  W.HWND, W.HMENU, W.HINSTANCE, W.LPVOID]
    windows = []

    def pump():
        message = W.MSG()
        while u.PeekMessageW(C.byref(message), None, 0, 0, 1):
            u.DispatchMessageW(C.byref(message))

    def until(visible, seconds):
        started = time.monotonic()
        while time.monotonic() - started < seconds:
            pump()
            if bool(u.IsWindowVisible(windows[0])) == visible:
                return time.monotonic() - started
            time.sleep(0.005)
        raise AssertionError(f"tooltip did not become {'visible' if visible else 'hidden'}")

    def send(command):
        commands.write(command + "\n")
        assert output.readline().strip() == "ack " + command.split()[0]

    def bounds():
        rect = W.RECT()
        u.GetWindowRect(windows[0], C.byref(rect))
        return rect.right - rect.left, rect.bottom - rect.top

    try:
        send("record")

        @callback
        def find(hwnd, _):
            name = C.create_unicode_buffer(64)
            u.GetClassNameW(hwnd, name, 64)
            if name.value == CLASS_NAME:
                windows.append(hwnd)
            return True

        u.EnumWindows(find, 0)
        assert len(windows) == 1, windows
        print(f"shown {until(True, 1) * 1000:.0f} ms after the acknowledgement")
        style = u.GetWindowLongW(windows[0], -20)
        # Layered, no activation, tool window, transparent to input, topmost.
        assert style & 0x080800A8 == 0x080800A8, hex(style)
        assert u.GetForegroundWindow() != windows[0]
        assert u.GetPropW(windows[0], "SmallTalkAIOverlay")
        compact = bounds()
        send("notice Loading speech model")
        time.sleep(0.15)
        assert bounds()[1] > compact[1], "a notice must extend the bars, not replace them"

        # The region picker hides tooltips from another process.
        u.ShowWindowAsync(windows[0], 0)
        until(False, 0.15)
        picker_class = type("WC", (C.Structure,), {"_fields_": [
            ("style", W.UINT), ("proc", C.c_void_p), ("a", C.c_int), ("b", C.c_int), ("instance", W.HINSTANCE),
            ("icon", W.HANDLE), ("cursor", W.HANDLE), ("brush", W.HANDLE), ("menu", W.LPCWSTR), ("name", W.LPCWSTR)]})(
            proc=C.cast(u.DefWindowProcW, C.c_void_p).value, name="SmallTalkAIScreenRegionPicker")
        assert u.RegisterClassW(C.byref(picker_class))
        picker = u.CreateWindowExW(0, picker_class.name, "", 0x80000000, 0, 0, 1, 1, None, None, None, None)
        send("notice Still selecting")
        time.sleep(1)
        assert not u.IsWindowVisible(windows[0]), "tooltip appeared over the region picker"
        u.DestroyWindow(picker)
        until(True, 0.5)
        send("hide")
        until(False, 0.2)

        # The shell's hold protocol: a deadline property and a wake event.
        holder = u.CreateWindowExW(0, "Static", f"SmallTalkAIShortcutHold-{instance}", 0x80000000,
                                   0, 0, 0, 0, None, None, None, None)
        event = kernel.CreateEventW(None, False, False, f"Local\\SmallTalkAIShortcutWake-{instance}")
        ticks = C.WinDLL("kernel32").GetTickCount
        ticks.restype = W.DWORD
        for release in (True, False):
            for _ in range(8):
                u.SetPropW(holder, "SmallTalkAIShortcutHold", (ticks() + 600) & 0xFFFFFFFF)
                kernel.SetEvent(event)
                pump()
                time.sleep(0.1)
            assert u.IsWindowVisible(windows[0]), "held shortcut list is missing"
            if release:
                u.RemovePropW(holder, "SmallTalkAIShortcutHold")
            elapsed = until(False, 0.2 if release else 0.8)
            print(f"{'released' if release else 'stalled'} hold closed after {elapsed * 1000:.0f} ms")
        commands.write("quit\n")
        commands.close()
        kernel.WaitForSingleObject.argtypes = [W.HANDLE, W.DWORD]
        assert kernel.WaitForSingleObject(process.process, 3000) == 0, "helper did not exit"
        print("PASS private desktop tooltip checks")
    finally:
        kernel.TerminateProcess.argtypes = [W.HANDLE, W.UINT]
        kernel.TerminateProcess(process.process, 1)


if "--measure" in sys.argv or "--private" in sys.argv:
    measure() if "--measure" in sys.argv else private_checks()
    sys.exit(0)

from PIL import ImageGrab  # noqa: E402

samples = {phase: [] for phase in ("recording", "hidden", "reopened")}
shot = False
shortcut_shot = False
all_shortcuts_shot = False
command = [BINARY]
if arabic:
    command.append("--arabic")
if reader:
    command.append("--reader")
log_path = OUTPUT / ("tooltip-live" + suffix + ".log")
with log_path.open("w", encoding="utf-8") as log, log_path.open(encoding="utf-8") as phase_log:
    with subprocess.Popen(command, stdout=log, cwd=ROOT) as process:
        started = time.monotonic()
        phase = ""
        phase_started = started
        try:
            while process.poll() is None and time.monotonic() - started < 20:
                found = []

                @callback
                def enum(hwnd, _):
                    pid = W.DWORD()
                    u.GetWindowThreadProcessId(hwnd, C.byref(pid))
                    name = C.create_unicode_buffer(128)
                    u.GetClassNameW(hwnd, name, 128)
                    if pid.value == process.pid and name.value == CLASS_NAME and u.IsWindowVisible(hwnd):
                        rect = W.RECT()
                        u.GetWindowRect(hwnd, C.byref(rect))
                        found.append((rect.left, rect.top, rect.right, rect.bottom))
                    return True

                u.EnumWindows(enum, 0)
                elapsed = time.monotonic() - started
                if not reader:
                    for line in phase_log.readlines():
                        phase = line.strip()
                        phase_started = started + elapsed
                    if phase in samples and started + elapsed - phase_started >= 0.15:
                        samples[phase].append(bool(found))
                if found and (1 < elapsed < 3 if reader else phase == "recording") and not shot:
                    name = "tooltip-reader" if reader else "tooltip-fixed"
                    ImageGrab.grab(bbox=found[0]).save(OUTPUT / (name + suffix + ".png"))
                    shot = True
                if reader and found and 3.5 < elapsed < 5 and not shortcut_shot:
                    picture = ImageGrab.grab(bbox=found[0])
                    assert picture.width > 3 * picture.height, "shortcut tooltip lost its two-column layout"
                    picture.save(OUTPUT / ("tooltip-shortcuts" + suffix + ".png"))
                    shortcut_shot = True
                if reader and found and 6.5 < elapsed < 8 and not all_shortcuts_shot:
                    ImageGrab.grab(bbox=found[0]).save(OUTPUT / ("tooltip-all-shortcuts" + suffix + ".png"))
                    all_shortcuts_shot = True
                time.sleep(0.03)
            assert process.poll() is not None, "tooltip helper timed out"
            assert process.returncode == 0, "tooltip helper failed"
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)
if reader:
    assert shot and shortcut_shot and all_shortcuts_shot, "reader passage or shortcut tooltip was missing"
    print("PASS native reader and shortcut tooltip screenshots")
    sys.exit(0)
active = samples["recording"]
assert active and all(active), "tooltip disappeared while recording"
assert samples["hidden"] and not any(samples["hidden"]), "tooltip did not hide"
assert samples["reopened"] and all(samples["reopened"]), "tooltip did not reopen"
print(json.dumps({"result": "PASS", "visible_recording_samples": len(active), "unexpected_hidden_samples": sum(not value for value in active), "screenshot": shot}))
