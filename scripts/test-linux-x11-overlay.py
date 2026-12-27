#!/usr/bin/env python3
"""The dictation bar where there are no Wayland layers (X11, and GNOME through XWayland).

Runs on a private X server. A window below the bar counts clicks, so the test also
finds a bar that takes them away from the app the user talks to.
"""
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
OVERLAY = Path(os.environ.get("SMALLTALKAI_TEST_OVERLAY", ROOT / "target/debug/overlay-e2e")).resolve()
WIDTH, HEIGHT = 1280, 720
BELOW = """
import tkinter as tk
root = tk.Tk(); root.overrideredirect(True); root.geometry("1280x720+0+0"); root.configure(bg="#ff0000")
root.bind("<Button-1>", lambda event: print("click", event.x_root, event.y_root, flush=True))
root.update(); print("ready", flush=True); root.mainloop()
"""


def wait_for(check, label, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.05)
    raise SystemExit(f"FAIL: {label}")


def main():
    missing = [name for name in ("Xvfb", "xwininfo", "xwd", "xdotool") if not shutil.which(name)]
    if missing or not OVERLAY.is_file():
        raise SystemExit(f"Missing: {', '.join(missing) or OVERLAY}")
    children = []
    with tempfile.TemporaryDirectory(prefix="smalltalkai-x11-") as temporary:
        environment = {key: value for key, value in os.environ.items()
                       if key not in ("WAYLAND_DISPLAY", "DISPLAY", "XAUTHORITY")}
        environment.update(HOME=temporary, XDG_RUNTIME_DIR=temporary)
        read, write = os.pipe()
        try:
            children.append(subprocess.Popen(
                ["Xvfb", "-displayfd", str(write), "-screen", "0", f"{WIDTH}x{HEIGHT}x24", "-nolisten", "tcp"],
                env=environment, pass_fds=[write], stderr=subprocess.DEVNULL))
            os.close(write)
            environment["DISPLAY"] = ":" + os.read(read, 16).decode().strip()

            def bar():
                tree = subprocess.check_output(["xwininfo", "-root", "-tree"], env=environment, text=True)
                found = re.search(r'(0x[0-9a-f]+) "SmallTalkAI": \(\)\s+(\d+)x(\d+)\+(-?\d+)\+(-?\d+)', tree)
                if not found:
                    return None
                state = subprocess.check_output(["xwininfo", "-id", found[1]], env=environment, text=True)
                return tuple(map(int, found.groups()[1:])) if "IsViewable" in state else None

            def screen():
                """Rows of (red, green, blue)."""
                dump = subprocess.check_output(["xwd", "-root", "-silent"], env=environment)
                header = struct.unpack(">25I", dump[:100])
                start, row, size = header[0] + header[19] * 12, header[12], header[11] // 8
                return lambda x, y: tuple(dump[start + y * row + x * size + part] for part in (2, 1, 0))

            below = subprocess.Popen([sys.executable, "-c", BELOW], env=environment, text=True,
                                     stdout=subprocess.PIPE)
            children.append(below)
            assert below.stdout.readline() == "ready\n"
            overlay = subprocess.Popen([str(OVERLAY), "--scripted"], env=environment, text=True,
                                       stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL)
            children.append(overlay)

            def tell(command):
                overlay.stdin.write(command + "\n")
                overlay.stdin.flush()

            for attempt in ("first", "second"):
                tell("record")
                width, height, x, y = wait_for(bar, f"the {attempt} recording shows no bar")
                assert x + width == WIDTH and 0 < y < 60, f"the bar is at {x},{y}"
                time.sleep(0.2)
                pixel = screen()
                colors = {pixel(x + column, y + row) for column in range(width) for row in range(height)}
                assert (255, 0, 0) not in colors and len(colors) > 5, f"the bar is not drawn: {sorted(colors)[:4]}"
                assert pixel(x - 5, y) == (255, 0, 0), "the bar covers more than its own place"
                tell("notice The microphone was unplugged, so the usual one of this computer is in use now")
                wider = wait_for(lambda: (now := bar()) and now[0] > width and now, "a notice does not grow the bar")
                assert wider[0] + wider[2] == WIDTH, "the bar left the edge of the screen"
                place = (wider[2] + wider[0] // 2, wider[3] + wider[1] // 2)
                subprocess.run(["xdotool", "mousemove", *map(str, place), "click", "1"], env=environment, check=True)
                assert below.stdout.readline().split() == ["click", *map(str, place)]
                tell("hide")
                wait_for(lambda: bar() is None, f"the bar stays after the {attempt} recording")
            tell("quit")
        finally:
            for child in reversed(children):
                child.terminate()
                child.wait(timeout=5)
    print("PASS: the X11 bar shows, grows, lets clicks through and goes away")


if __name__ == "__main__":
    main()
