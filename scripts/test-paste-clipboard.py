"""Checks pasting while other programs read or hold the clipboard.

Windows only. Everything runs in a private window station, which has a clipboard of its
own, so the real clipboard, windows and keyboard are never touched. Windows gives one login
one such clipboard, so the cases run one after another.
"""
import ctypes as C
import ctypes.wintypes as W
import pathlib
import re
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "ahk/tests/paste-clipboard.ahk"
user = C.WinDLL("user32", use_last_error=True)
kernel = C.WinDLL("kernel32", use_last_error=True)
for function, result, arguments in (
    (user.CreateWindowStationW, W.HANDLE, [W.LPCWSTR, W.DWORD, W.DWORD, C.c_void_p]),
    (user.GetProcessWindowStation, W.HANDLE, []),
    (user.SetProcessWindowStation, W.BOOL, [W.HANDLE]),
    (user.CreateDesktopW, W.HANDLE, [W.LPCWSTR, W.LPCWSTR, C.c_void_p, W.DWORD, W.DWORD, C.c_void_p]),
    (user.GetUserObjectInformationW, W.BOOL, [W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.c_void_p]),
    (kernel.WaitForSingleObject, W.DWORD, [W.HANDLE, W.DWORD]),
    (kernel.TerminateProcess, W.BOOL, [W.HANDLE, W.UINT]),
):
    function.restype, function.argtypes = result, arguments


class Startup(C.Structure):
    _fields_ = [("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR), ("title", W.LPWSTR),
                *[(f"n{i}", W.DWORD) for i in range(8)], ("show", W.WORD), ("size2", W.WORD),
                ("reserved2", C.c_void_p), ("stdin", W.HANDLE), ("stdout", W.HANDLE), ("stderr", W.HANDLE)]


class Process(C.Structure):
    _fields_ = [("handle", W.HANDLE), ("thread", W.HANDLE), ("pid", W.DWORD), ("tid", W.DWORD)]


def private_desktop():
    own = user.GetProcessWindowStation()
    station = user.CreateWindowStationW(None, 0, 0x37F, None)
    name = C.create_unicode_buffer(256)
    assert station and user.GetUserObjectInformationW(station, 2, name, 512, None), C.get_last_error()
    assert user.SetProcessWindowStation(station), C.get_last_error()
    desktop = user.CreateDesktopW("paste", None, None, 0, 0x10000000, None)
    user.SetProcessWindowStation(own)
    assert desktop, C.get_last_error()
    return name.value + "\\paste"


def start(ahk, desktop, *arguments):
    startup, process = Startup(), Process()
    startup.cb, startup.desktop = C.sizeof(Startup), desktop
    line = C.create_unicode_buffer(subprocess.list2cmdline([str(ahk), "/ErrorStdOut", str(SCRIPT), *map(str, arguments)]))
    if not kernel.CreateProcessW(None, line, None, None, False, 0, None, None, C.byref(startup), C.byref(process)):
        raise C.WinError(C.get_last_error())
    return process


def run(ahk, folder, desktop, name, app=20, watcher=None, gap=0, count=1, hold=0, once=False):
    log, started = folder / f"{name}.log", []
    try:
        if watcher is not None:
            started.append(start(ahk, desktop, "watcher", log, watcher))
        target = start(ahk, desktop, "app", log, app, *(["once"] if once else [])) if app is not None else None
        if target:
            started.append(target)
        time.sleep(0.3)
        sender = start(ahk, desktop, "sender", log, target.pid if target else 0, gap, count, *(["held"] if hold else []))
        started.append(sender)
        if hold:
            wanted = pathlib.Path(f"{log}.go.hold")
            until = time.monotonic() + 10
            while not wanted.exists() and time.monotonic() < until:
                time.sleep(0.01)
            started.append(start(ahk, desktop, "holder", log, hold))
        late = kernel.WaitForSingleObject(sender.handle, 30000)
    finally:
        for process in started:
            kernel.TerminateProcess(process.handle, 0)
            kernel.WaitForSingleObject(process.handle, 5000)
    # Each program writes its own file. The lines start with the time.
    lines = [line for part in folder.glob(f"{log.name}.*.txt") for line in part.read_text(encoding="utf-8-sig").splitlines()]
    text = "\n".join(sorted(lines))
    return text + ("\nTIMEOUT" if late else "")


# name, how it is set up, longest delivery in ms, what the log must hold, what it must not
CASES = [
    ("alone", {}, 1000, ["app read=text1", "read_by_target"], []),
    ("watcher", dict(watcher=0), 1000, ["app read=text1"], []),
    ("watcher-loaded", dict(watcher=0, gap=120), 1000, ["app read=text1", "read_by_other_app"], []),
    ("watcher-slow-app", dict(watcher=0, app=2500), 1000, ["app read=text1"], []),
    ("watcher-loaded-slow-app", dict(watcher=0, gap=120, app=2500), 1000, ["app read=text1"], []),
    # Apps that try the clipboard once, while the programs that watch it are still reading.
    ("one-try", dict(watcher=0, app=0, once=True), 1000, ["app read=text1"], []),
    ("one-try-watcher-20", dict(watcher=20, app=0, once=True, count=3), 2000, ["app read=text1", "app read=text2", "app read=text3"], ["(busy)"]),
    ("one-try-watcher-90", dict(watcher=90, app=0, once=True, count=3), 2000, ["app read=text1", "app read=text2", "app read=text3"], ["(busy)"]),
    ("slow-app", dict(app=2000), 3000, ["phase=app-not-ready", "app read=text1", "read_by_target"], []),
    ("never-read", dict(app=None), 3600, ["phase=app-not-ready"], []),
    ("two-texts", dict(watcher=0, gap=120, count=2), 2000, ["app read=text1", "app read=text2"], []),
    ("held-shortly", dict(hold=1200), 2500, ["phase=clipboard-busy", "app read=text1"], ["typed="]),
    ("held-for-good", dict(hold=3600), 3500, ["phase=clipboard-busy", "typed=text1"], ["phase=pasting"]),
]


def main():
    ahk = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "artifacts/smalltalkai-portable/runtime/AutoHotkey64.exe"
    if not ahk.exists():
        sys.exit(f"AutoHotkey is missing: {ahk}")
    failed = False
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        desktop = private_desktop()
        logs = [run(ahk, folder, desktop, name, **options) for name, options, *_ in CASES]
    for (name, _, limit, needed, unwanted), log in zip(CASES, logs):
        problems = [f"missing {text!r}" for text in [*needed, "after=OLD"] if text not in log]
        problems += [f"unwanted {text!r}" for text in [*unwanted, "app read=OLD", "TIMEOUT"] if text in log]
        times = [int(value) for value in re.findall(r"done\d+=(\d+)", log)]
        if not times or max(times) > limit:
            problems.append(f"took {times} ms, limit {limit}")
        print("FAIL" if problems else "PASS", name, times, *problems)
        if problems:
            print(log)
            failed = True
    sys.exit(failed)


if __name__ == "__main__":
    main()
