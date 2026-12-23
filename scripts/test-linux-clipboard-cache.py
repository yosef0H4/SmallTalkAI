#!/usr/bin/env python3
"""Checks the resident Wayland clipboard cache in a private desktop session.

A paste publishes text and puts the user's clipboard back afterwards. This runs that exchange
several times with text and binary contents, times it, and checks that the cache is idle between
copies. It never touches the user's own clipboard. Build first: cargo build --bin smalltalkai-linux

  python3 scripts/test-linux-clipboard-cache.py [--binary target/release/smalltalkai-linux]
"""

import argparse
import json
import os
import re
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def wait_for(check, seconds, what):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(.02)
    raise TimeoutError(what)


def wakeups(pid):
    return sum(int(re.search(r"^voluntary_ctxt_switches:\s+(\d+)", (task / "status").read_text(), re.M)[1])
               for task in Path(f"/proc/{pid}/task").iterdir())


def session(binary, folder, compositor):
    folder.chmod(0o700)
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_SOCKET")}
    env.update(XDG_RUNTIME_DIR=str(folder), WAYLAND_DISPLAY="clipboard-cache-test", KWIN_WAYLAND_NO_PERMISSION_CHECKS="1",
               XDG_CONFIG_HOME=str(folder / "config"), XDG_DATA_HOME=str(folder / "data"), XDG_STATE_HOME=str(folder / "state"),
               XDG_CACHE_HOME=str(folder / "cache"))
    children = []

    def start(*command, **options):
        child = subprocess.Popen(list(map(str, command)), env=env, stderr=(folder / "log").open("ab"),
                                 start_new_session=True, **options)
        children.append(child)
        return child

    def paste(*kind):
        return subprocess.run(["wl-paste", "--no-newline", *kind], env=env, capture_output=True, timeout=10).stdout

    def copy(data, kind):
        source = start("wl-copy", "--foreground", "--type", kind, stdin=subprocess.PIPE)
        source.stdin.write(data)
        source.stdin.close()
        wait_for(lambda: paste("--type", kind) == data, 5, "copied data")

    try:
        if compositor:
            before = set(folder.glob("wayland-*"))
            env.update(WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
            (folder / "compositor.conf").write_text("")
            start(*compositor.split(), "-c", folder / "compositor.conf", stdout=subprocess.DEVNULL)
            sockets = lambda: [path for path in set(folder.glob("wayland-*")) - before if path.suffix != ".lock"]
            env["WAYLAND_DISPLAY"] = wait_for(sockets, 15, "compositor")[0].name
        else:
            start("kwin_wayland", "--virtual", "--socket", env["WAYLAND_DISPLAY"], "--no-lockscreen",
                  "--no-global-shortcuts", "--no-kactivities", stdout=subprocess.DEVNULL)
            wait_for(lambda: (folder / env["WAYLAND_DISPLAY"]).exists(), 15, "KWin")
        cache = start(binary, "clipboard-cache-daemon", stdout=subprocess.DEVNULL)
        time.sleep(1)
        if cache.poll() is not None:
            print("SKIP: this compositor has no ext-data-control: " + (folder / "log").read_text()[-300:])
            return 0
        times = []
        for round_number in range(8):
            kind = ("text/plain", "application/x-smalltalkai-test")[round_number % 2]
            original = f"original {round_number} مرحبا".encode() + (bytes(range(256)) * 400 if round_number % 2 else b"")
            copy(original, kind)
            text = f"dictated {round_number} السلام"
            began = time.perf_counter()
            transaction = start(binary, "clipboard-transaction", stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

            def tell(line, reply):
                transaction.stdin.write(line + "\n")
                transaction.stdin.flush()
                if reply:
                    answer = transaction.stdout.readline().strip()
                    assert answer == reply, (answer, reply, (folder / "log").read_text()[-600:])

            tell(json.dumps(text), "ready")
            tell("arm", "armed")
            times.append((time.perf_counter() - began) * 1000)
            tell("sent", None)
            assert paste().decode() == text, "the paste did not get the dictated text"
            assert transaction.stdout.readline().strip() == "restored"
            assert paste("--type", kind) == original, "the original clipboard did not come back"
        time.sleep(1)
        before = wakeups(cache.pid)
        time.sleep(5)
        rate = (wakeups(cache.pid) - before) / 5
        print(f"PASS {len(times)} pastes, each clipboard restored. Ready to paste after "
              f"{statistics.median(times):.0f} ms (longest {max(times):.0f}). Idle cache: {rate:.1f} wakeups/s")
        assert rate < 5, "the idle cache keeps waking up"
        return 0
    finally:
        for child in reversed(children):
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/smalltalkai-linux")
    parser.add_argument("--compositor", default="", help="Sway 1.12 or later instead of KWin, such as sway")
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.binary.resolve()
    if not args.inside:
        return subprocess.run(["dbus-run-session", "--", sys.executable, __file__, "--inside", "--binary", binary,
                               "--compositor", args.compositor]).returncode
    with tempfile.TemporaryDirectory(prefix="smalltalkai-clipboard-") as folder:
        return session(binary, Path(folder), args.compositor)


if __name__ == "__main__":
    sys.exit(main())
