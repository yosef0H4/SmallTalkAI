#!/usr/bin/env python3
"""Reading aloud and dictation share one tooltip, on Windows and Linux.

Build first: cargo build --workspace --bins
Starts the real capture service and the real Reader with a profile of their own, on a desktop
nobody sees. The voice server never answers, so nothing is played, and nothing is recorded.
"""
import http.server
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = sys.platform == "win32"
BINARIES = Path(os.environ.get("SMALLTALKAI_TEST_BINARIES", ROOT / "target/debug")).resolve()
QUIET = {"creationflags": 0x08000000} if WINDOWS else {}


def on_private_desktop():
    """Runs this script again on its own Windows desktop and returns its exit code."""
    import ctypes as C
    import ctypes.wintypes as W

    class Startup(C.Structure):
        _fields_ = [("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR), ("title", W.LPWSTR),
                    ("geometry", W.DWORD * 7), ("flags", W.DWORD), ("show", W.WORD), ("reserved2", W.WORD),
                    ("reserved3", C.c_void_p), ("handles", W.HANDLE * 3)]

    class Process(C.Structure):
        _fields_ = [("process", W.HANDLE), ("thread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD)]

    user, kernel = C.WinDLL("user32", use_last_error=True), C.WinDLL("kernel32", use_last_error=True)
    user.CreateDesktopW.restype = W.HANDLE
    user.CreateDesktopW.argtypes = [W.LPCWSTR, W.LPCWSTR, C.c_void_p, W.DWORD, W.DWORD, C.c_void_p]
    kernel.WaitForSingleObject.argtypes = kernel.TerminateProcess.argtypes = [W.HANDLE, W.DWORD]
    kernel.GetExitCodeProcess.argtypes = [W.HANDLE, C.POINTER(W.DWORD)]
    name = f"smalltalkai-one-tooltip-{os.getpid()}"
    assert user.CreateDesktopW(name, None, None, 0, 0x10000000, None), C.get_last_error()
    with tempfile.TemporaryDirectory() as folder:
        log = Path(folder) / "output.txt"
        os.environ["SMALLTALKAI_TEST_OUTPUT"] = str(log)
        startup, process = Startup(cb=C.sizeof(Startup), desktop=name), Process()
        command = C.create_unicode_buffer(f'"{sys.executable}" -X utf8 "{__file__}" --here')
        assert kernel.CreateProcessW(None, command, None, None, False, 0x08000000, None, None,
                                     C.byref(startup), C.byref(process)), C.get_last_error()
        if kernel.WaitForSingleObject(process.process, 90_000):
            kernel.TerminateProcess(process.process, 1)
        code = W.DWORD(1)
        kernel.GetExitCodeProcess(process.process, C.byref(code))
        print(log.read_text(encoding="utf-8") if log.exists() else "no output", end="")
        return code.value


def windows_tooltips():
    """The size of every tooltip that is visible, of whichever program."""
    import ctypes as C
    import ctypes.wintypes as W
    user = C.WinDLL("user32")
    found = []

    @C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
    def visit(window, _):
        name, rect = C.create_unicode_buffer(64), W.RECT()
        user.GetClassNameW(W.HWND(window), name, 64)
        if name.value == "SmallTalkAITooltip" and user.IsWindowVisible(W.HWND(window)):
            user.GetWindowRect(W.HWND(window), C.byref(rect))
            found.append((rect.right - rect.left, rect.bottom - rect.top))
        return True

    user.EnumWindows(visit, 0)
    return found


def linux_tooltips(env):
    tree = subprocess.check_output(["xwininfo", "-root", "-tree"], env=env, text=True)
    found = re.findall(r'(0x[0-9a-f]+) "SmallTalkAI": \(\)\s+(\d+)x(\d+)', tree)
    return [(int(width), int(height)) for window, width, height in found
            if "IsViewable" in subprocess.check_output(["xwininfo", "-id", window], env=env, text=True)]


class SilentVoice(http.server.BaseHTTPRequestHandler):
    """Takes the text and never sends the sound."""
    released = threading.Event()

    def do_POST(self):
        self.released.wait(60)

    def log_message(self, *_):
        pass


def check(folder, env, tooltips):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), SilentVoice)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    config = folder / "config.json"
    voice = {"kind": "open_ai_compatible", "base_url": f"http://127.0.0.1:{server.server_port}/v1",
             "model": "silent", "voice": "silent", "format": "wav"}
    # The list of shortcuts would make every state the same width.
    config.write_text(json.dumps({"general": {"shortcut_reminders": False}, "reading": {"speech": {"provider": voice, "fallback_to_local": False}}}),
                      encoding="utf-8")
    (folder / "linux-token").write_text("one-tooltip-test")
    env.update(SMALLTALKAI_HOME=str(folder), SMALLTALKAI_CONFIG=str(config), SMALLTALKAI_READER_CONFIG=str(config),
               SMALLTALKAI_EMBEDDED_READER="1", SMALLTALKAI_SPEECH_API_KEY="fixture")
    # The app sets this for the Reader. Without it the Reader takes the profile of the user.
    env["SMALLTALKAI_READER_DATA"] = str(folder / "reader")
    for name in ("SMALLTALKAI_RUNTIME_ROOT", "SMALLTALKAI_NO_DESKTOP"):
        env.pop(name, None)

    def run(program, *args, text=None):
        # The Reader stays behind and would hold a pipe open.
        with open(folder / "commands.log", "ab") as log:
            subprocess.run([BINARIES / program, *args], input=text, env=env, stdout=log, stderr=log,
                           timeout=15, check=True, **QUIET)

    most = 0

    def until(wanted, label, seconds=5):
        nonlocal most
        started = time.monotonic()
        while time.monotonic() - started < seconds:
            shown = tooltips()
            most = max(most, len(shown))
            assert len(shown) <= 1, f"{label}: {len(shown)} tooltips at once: {shown}"
            if wanted(shown):
                print(f"ok  {label}, {1000 * (time.monotonic() - started):.0f} ms, {shown}")
                return shown
            time.sleep(0.02)
        raise AssertionError(f"{label}: not after {seconds} s, but {tooltips()}")

    def hold(shown, label, seconds=1.0):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            assert tooltips() == shown, f"{label}: {tooltips()} instead of {shown}"
            time.sleep(0.02)

    with open(folder / "capture.log", "wb") as log:
        capture = subprocess.Popen([BINARIES / "smalltalkai-capture", "--token", "one-tooltip-test", "--config", config],
                                   env=env, stdout=log, stderr=log, **QUIET)
        try:
            state = folder / "state" / ("capture-state.json" if WINDOWS else "linux-capture-state.json")
            deadline = time.monotonic() + 15
            while not state.exists():
                assert time.monotonic() < deadline and capture.poll() is None, "the service did not start"
                time.sleep(0.05)
            until(lambda shown: not shown, "nothing at the start", 8)

            for turn in ("first", "second"):
                run("smalltalkai-readerctl", "read-text", text=b"A passage that is read aloud.")
                until(len, f"{turn} reading is shown")
                time.sleep(0.6)
                reading = tooltips()
                assert len(reading) == 1, reading
                run("smalltalkai-ctl", "begin-delivery", "--session-id", "7")
                run("smalltalkai-ctl", "delivery-progress", "--session-id", "7", "--phase", "typing")
                typing = until(lambda shown: shown and shown != reading, "dictation takes it over")
                hold(typing, "reading must stay away")
                run("smalltalkai-ctl", "delivery-complete", "--session-id", "7")
                until(lambda shown: shown == reading, "reading has it again")
                run("smalltalkai-readerctl", "stop")
                until(lambda shown: not shown, "it closes with the reading")
                # Now nobody asks the Reader any more, so the next one must call the app again.
                time.sleep(4)
            assert most == 1
            print("PASS one tooltip for reading and dictation")
        except (AssertionError, subprocess.SubprocessError):
            for name in ("capture.log", "commands.log"):
                if not (folder / name).exists():
                    continue
                print(name, (folder / name).read_text(encoding="utf-8", errors="replace")[-3000:], sep="\n")
            raise
        finally:
            SilentVoice.released.set()
            for program, command in (("smalltalkai-readerctl", "shutdown"), ("smalltalkai-ctl", "shutdown")):
                try:
                    run(program, command)
                except subprocess.SubprocessError as error:
                    print(error)
            try:
                capture.wait(10)
            except subprocess.TimeoutExpired:
                capture.kill()


def main():
    if WINDOWS and "--here" not in sys.argv:
        return on_private_desktop()
    if WINDOWS:
        sys.stdout = sys.stderr = open(os.environ["SMALLTALKAI_TEST_OUTPUT"], "w", encoding="utf-8", buffering=1)
    env = dict(os.environ)
    with tempfile.TemporaryDirectory(prefix="smalltalkai-one-tooltip-", ignore_cleanup_errors=True) as temporary:
        folder = Path(temporary)
        if WINDOWS:
            check(folder, env, windows_tooltips)
            return 0
        for name in ("WAYLAND_DISPLAY", "DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(name, None)
        env.update(HOME=temporary, XDG_RUNTIME_DIR=temporary)
        read, write = os.pipe()
        server = subprocess.Popen(["Xvfb", "-displayfd", str(write), "-screen", "0", "1280x720x24", "-nolisten", "tcp"],
                                  env=env, pass_fds=[write], stderr=subprocess.DEVNULL)
        try:
            os.close(write)
            env["DISPLAY"] = ":" + os.read(read, 16).decode().strip()
            check(folder, env, lambda: linux_tooltips(env))
        finally:
            server.terminate()
            server.wait()
    return 0


if __name__ == "__main__":
    sys.exit(main())
