#!/usr/bin/env python3
"""Exercise real paste delivery on an isolated X server; never the user desktop."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    for command in ("Xvfb", "xclip", "xdotool", "python3"):
        if not shutil.which(command):
            raise SystemExit(f"Missing paste regression dependency: {command}")
    with tempfile.TemporaryDirectory(prefix="smalltalkai-paste-x11-") as folder:
        display_file = Path(folder) / "display"
        with display_file.open("w+") as display:
            server = subprocess.Popen(
                ["Xvfb", "-displayfd", str(display.fileno()), "-screen", "0", "1024x768x24", "-nolisten", "tcp"],
                pass_fds=(display.fileno(),), stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
            )
            tests = None
            try:
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline:
                    number = display_file.read_text().strip()
                    if number:
                        break
                    if server.poll() is not None:
                        raise RuntimeError("Isolated X server exited")
                    time.sleep(0.02)
                else:
                    raise RuntimeError("Isolated X server did not become ready")
                env = os.environ.copy()
                for key in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "AT_SPI_BUS_ADDRESS"):
                    env.pop(key, None)
                runtime = Path(folder) / "desktop-runtime"
                runtime.mkdir(mode=0o700)
                env.update(DISPLAY=f":{number}", XDG_SESSION_TYPE="x11", SMALLTALKAI_PASTE_X11_E2E="1",
                           XDG_RUNTIME_DIR=str(runtime), GDK_BACKEND="x11", QT_QPA_PLATFORM="xcb",
                           DBUS_SESSION_BUS_ADDRESS=f"unix:path={runtime}/no-session-bus")
                # Keys are sent by the reader program, which is looked for next to the running one.
                built = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
                subprocess.run(["cargo", "build", "-p", "smalltalkai-reader"], cwd=ROOT, check=True, timeout=300)
                listed = subprocess.run(
                    ["cargo", "test", "--bin", "smalltalkai-linux", "--no-run", "--message-format=json"],
                    cwd=ROOT, check=True, timeout=300, stdout=subprocess.PIPE, text=True).stdout
                tests = next(path for path in (json.loads(line).get("executable") for line in listed.splitlines()) if path)
                for name in ("smalltalkai-reader", "smalltalkai-readerctl"):
                    beside = Path(tests).with_name(name)
                    beside.unlink(missing_ok=True)
                    shutil.copy2(built / name, beside)
                env["SMALLTALKAI_HOME"] = str(Path(folder) / "home")
                subprocess.run(
                    ["cargo", "test", "--bin", "smalltalkai-linux", "x11_delayed_paste_end_to_end", "--", "--nocapture"],
                    cwd=ROOT, env=env, check=True, timeout=120,
                )
                subprocess.run(
                    ["cargo", "test", "--bin", "smalltalkai-linux", "x11_global_shortcut_end_to_end", "--", "--nocapture"],
                    cwd=ROOT, env=dict(env, SMALLTALKAI_X11_E2E="1"), check=True, timeout=30,
                )
                subprocess.run(
                    ["dbus-run-session", "--", "/usr/bin/python3", "scripts/test-linux-clean-clipboard.py"],
                    cwd=ROOT, env=env, check=True, timeout=60,
                )
                print("PASS: real isolated X11 paste, Unicode, delayed target reads and single insertion")
            finally:
                if tests:
                    subprocess.run(["pkill", "-f", str(Path(tests).with_name("smalltalkai-reader"))])
                server.terminate()
                server.communicate(timeout=5)


if __name__ == "__main__":
    main()
