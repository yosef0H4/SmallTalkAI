"""Check the work so far, on Windows and Linux.

    python scripts/check.py            while working: formatting, Rust tests, facts about the source
    python scripts/check.py --commit   before a commit: also Clippy, the phone app and the tests that start the real programs
    python scripts/check.py --list     only show the commands

Everything runs even when something fails. Only failures print their output.
Old build versions are deleted at the end, so the build folder does not grow.
"""

import argparse
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY = [sys.executable, "-X", "utf8"]
QUICK = [["cargo", "fmt", "--all", "--check"], [*PY, "scripts/verify-static.py"], [*PY, "scripts/test-settings-used.py"]]
TESTS = ["cargo", "test", "--workspace", "--all-targets", "--no-fail-fast"]
CLIPPY = ["cargo", "clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings"]
PROGRAMS = ["cargo", "build", "-p", "smalltalkai", "-p", "smalltalkai-settings", "--bin", "smalltalkai-settings",
            "--bin", "smalltalkai-capture", "--bin", "smalltalkai-ctl", "--features", "smalltalkai-settings/look"]
# Each has its own profile folder and port, so they can run together.
REAL = [[*PY, "scripts/test-settings-selection-api.py"], [*PY, "scripts/test-cleanup-settings-e2e.py"], [*PY, "tools/ipc-poc/test_poc.py"],
        [*PY, "android/build-apk.py", "--check"]]
REAL += [[*PY, "scripts/test-windows-package-source.py"], [*PY, "scripts/test-settings-windows.py"],
         [*PY, "scripts/test-paste-clipboard.py"]] if sys.platform == "win32" else [
    [*PY, "scripts/test-linux-static.py"], [*PY, "scripts/test-linux-package-source.py"]]


def run(command: list[str]) -> bool:
    name = " ".join(command[len(PY):] if command[:len(PY)] == PY else command)
    began = time.monotonic()
    done = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    good = done.returncode == 0
    print(f"{'ok  ' if good else 'FAIL'} {time.monotonic() - began:6.1f}s  {name}" + ("" if good else "\n" + done.stdout[-8000:]), flush=True)
    return good


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--commit", action="store_true")
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()
    # Two Cargo builds wait for each other, so those go one after another.
    cargo = [TESTS, CLIPPY, PROGRAMS] if args.commit else [TESTS]
    real = REAL if args.commit else []
    if args.list:
        print("\n".join(" ".join(command) for command in [*QUICK, *cargo, *real]))
        return 0
    began = time.monotonic()
    with ThreadPoolExecutor(4) as pool:
        side = [pool.submit(run, command) for command in QUICK]
        good = [run(command) for command in cargo]
        # The programs these start must be this version, so a failed build skips them.
        if good[-1]:
            side += [pool.submit(run, command) for command in real]
        elif real:
            print("FAIL           not run, because the programs did not build: " + ", ".join(c[-1] for c in real))
        good += [job.result() for job in side]
    subprocess.run([*PY, "scripts/prune-target.py"], cwd=ROOT)
    print(f"{'PASS' if all(good) else 'FAILED'} in {time.monotonic() - began:.0f}s")
    return 0 if all(good) else 1


if __name__ == "__main__":
    sys.exit(main())
