#!/usr/bin/env python3
"""Isolated KWin regression for the Linux overlay surviving output loss.

When a laptop lid closes, KWin disables the internal panel and sends the
layer-shell `closed` event to any overlay surface on it (it also sends `closed`
when a surface is created while no output is usable). The overlay must treat
that as "this surface is gone", not "shut the overlay down for the rest of the
process", or every later recording runs with no visible indicator.

This harness never touches the user's desktop. It starts a private D-Bus
session and a virtual two-output KWin, drives `overlay-e2e --scripted`, disables
the output under the visible overlay with kscreen-doctor, re-enables it, and
requires the overlay to map again for later recordings and notices.

Build first: cargo build --bin overlay-e2e
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_BINARY = ROOT / "target" / "debug" / "overlay-e2e"
SOCKET = "stt-overlay-output-loss"


def wait_for(predicate, what, timeout=15.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    raise RuntimeError(f"timed out waiting for {what}")


def isolated_env(root):
    env = os.environ.copy()
    for key in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY",
                "AT_SPI_BUS_ADDRESS", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
                "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "HOME"):
        env.pop(key, None)
    runtime = root / "runtime"
    for folder in ("home", "runtime", "config", "data", "cache", "state"):
        (root / folder).mkdir(parents=True, exist_ok=True)
    runtime.chmod(0o700)
    env.update({
        "HOME": str(root / "home"), "XDG_RUNTIME_DIR": str(runtime),
        "XDG_CONFIG_HOME": str(root / "config"), "XDG_DATA_HOME": str(root / "data"),
        "XDG_CACHE_HOME": str(root / "cache"), "XDG_STATE_HOME": str(root / "state"),
        "XDG_SESSION_TYPE": "wayland", "WAYLAND_DISPLAY": SOCKET,
        "QT_QPA_PLATFORM": "wayland", "LC_ALL": "C.UTF-8",
        "XDG_CURRENT_DESKTOP": "KDE", "KDE_SESSION_VERSION": "6",
    })
    return env


class Overlay:
    """`overlay-e2e --scripted` with its stderr (tracing) captured to a file."""

    def __init__(self, binary, env, log_path):
        self.log_path = log_path
        self.log = log_path.open("wb")
        self.proc = subprocess.Popen([str(binary), "--scripted"], env=env,
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=self.log, text=True, bufsize=1)

    def send(self, command):
        self.proc.stdin.write(command + "\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline().strip()
        if line != f"ack {command.split(' ', 1)[0]}":
            raise RuntimeError(f"overlay did not ack {command!r}: {line!r}")

    def text(self):
        self.log.flush()
        return self.log_path.read_text(errors="replace")

    def count(self, needle):
        return self.text().count(needle)

    def thread_alive(self):
        tasks = Path(f"/proc/{self.proc.pid}/task")
        names = [(task / "comm").read_text().strip() for task in tasks.iterdir()]
        # Thread names are truncated to 15 bytes: smalltalkai-linux-overlay.
        return "smalltalkai-lin" in names

    def close(self):
        try:
            self.send("quit")
        except Exception:
            pass
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        self.log.close()


def outputs(env):
    result = subprocess.run(["kscreen-doctor", "--json"], env=env, capture_output=True,
                            text=True, timeout=20, check=True)
    return json.loads(result.stdout)["outputs"]


def set_output(env, name, enabled):
    state = "enable" if enabled else "disable"
    subprocess.run(["kscreen-doctor", f"output.{name}.{state}"], env=env,
                   capture_output=True, timeout=20, check=True)
    wait_for(lambda: any(o["name"] == name and o["enabled"] == enabled for o in outputs(env)),
             f"output {name} to become {state}d")


def expect_mapped(overlay, before, what):
    """Each successful map logs exactly one `overlay: mapped` line."""
    wait_for(lambda: overlay.count("overlay: mapped") > before, what)
    return overlay.count("overlay: mapped")


def scenario(root, binary):
    env = isolated_env(root)
    kwin_env = env.copy()
    kwin_env.pop("QT_QPA_PLATFORM", None)
    kwin_env["KWIN_WAYLAND_NO_PERMISSION_CHECKS"] = "1"
    logs = root / "logs"
    logs.mkdir()
    kwin_log = (logs / "kwin.log").open("wb")
    kwin = subprocess.Popen([
        "kwin_wayland", "--virtual", "--socket", SOCKET, "--output-count", "2",
        "--width", "800", "--height", "600", "--no-global-shortcuts",
        "--no-kactivities", "--no-lockscreen",
    ], env=kwin_env, stdin=subprocess.DEVNULL, stdout=kwin_log, stderr=subprocess.STDOUT,
        start_new_session=True)
    overlay = None
    try:
        socket = Path(env["XDG_RUNTIME_DIR"]) / SOCKET
        wait_for(lambda: socket.exists() or kwin.poll() is not None, "private KWin socket")
        if kwin.poll() is not None:
            raise RuntimeError(f"private KWin exited; see {logs / 'kwin.log'}")
        wait_for(lambda: len(outputs(env)) == 2, "two virtual outputs")
        names = sorted(o["name"] for o in outputs(env))
        print(f"virtual outputs: {names}")

        overlay_env = dict(env, RUST_LOG="debug")
        overlay = Overlay(binary, overlay_env, logs / "overlay.log")
        mapped = 0

        print("step 1: recording overlay maps")
        overlay.send("record")
        mapped = expect_mapped(overlay, mapped, "initial overlay map")

        print("step 2: lid closes while the overlay is visible (outputs disabled)")
        # KWin keeps one output enabled, so close the overlay's output by
        # disabling each in turn; the overlay sits on whichever is active.
        closes = overlay.count("overlay: compositor closed")
        set_output(env, names[0], False)
        time.sleep(0.5)
        set_output(env, names[0], True)
        set_output(env, names[1], False)
        time.sleep(0.5)
        set_output(env, names[1], True)
        time.sleep(0.5)
        print(f"  overlay thread alive: {overlay.thread_alive()}")
        if not overlay.thread_alive():
            raise AssertionError("overlay thread exited after its output was disabled")
        if overlay.count("overlay: compositor closed") <= closes:
            raise AssertionError("KWin did not close the overlay surface; scenario is not exercising output loss")

        print("step 3: overlay recovers on the re-enabled output while still recording")
        mapped = expect_mapped(overlay, mapped, "overlay to remap after outputs return")

        print("step 4: hide and record again (the user's next dictation)")
        overlay.send("hide")
        time.sleep(0.3)
        overlay.send("record")
        mapped = expect_mapped(overlay, mapped, "overlay map for the next recording")

        print("step 5: notice after output loss while hidden")
        overlay.send("hide")
        set_output(env, names[0], False)
        set_output(env, names[0], True)
        overlay.send("notice Model unloaded")
        mapped = expect_mapped(overlay, mapped, "notice overlay map")
        overlay.send("hide")
        if not overlay.thread_alive():
            raise AssertionError("overlay thread exited")
        print("PASS: overlay survives output loss and keeps mapping")
    finally:
        if overlay is not None:
            overlay.close()
        kwin.terminate()
        try:
            kwin.wait(timeout=5)
        except subprocess.TimeoutExpired:
            kwin.kill()
        kwin_log.close()


def main():
    binary = Path(os.environ.get("SMALLTALKAI_OVERLAY_E2E", DEFAULT_BINARY))
    if not binary.is_file():
        sys.exit(f"missing {binary}; run: cargo build --bin overlay-e2e")
    for command in ("kwin_wayland", "kscreen-doctor", "dbus-run-session"):
        if shutil.which(command) is None:
            sys.exit(f"missing required command: {command}")
    if os.environ.get("SMALLTALKAI_OVERLAY_PRIVATE_BUS") != "1":
        env = dict(os.environ, SMALLTALKAI_OVERLAY_PRIVATE_BUS="1")
        env.pop("DBUS_SESSION_BUS_ADDRESS", None)
        os.execvpe("dbus-run-session", ["dbus-run-session", "--", sys.executable, "-I",
                                        str(Path(__file__).resolve()), *sys.argv[1:]], env)
    keep = "--keep" in sys.argv
    root = Path(tempfile.mkdtemp(prefix="stt-overlay-output-loss-"))
    try:
        scenario(root, binary)
    except Exception:
        print(f"FAIL: logs retained under {root / 'logs'}", file=sys.stderr)
        raise
    if keep:
        print(f"logs retained under {root / 'logs'}")
    else:
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    main()
