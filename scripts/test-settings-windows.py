"""Open every Settings dialog, and every list in one, as real windows, and check each one (Windows only).

    python scripts/test-settings-windows.py            every window, on a desktop nobody sees
    python scripts/test-settings-windows.py --focus    where the keyboard goes; uses the screen for some seconds

The first checks that each window opens, is filled by what it shows (no empty strip, nothing cut
off) and is inside the screen: in English, in Arabic, and enlarged. The second checks that closing
a dialog or list goes back to the window it belongs to, when another app was used before.
Build first: cargo build -p smalltalkai-settings --features look
A new dialog belongs in `dialogs()` in settings/src/window_check.rs.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from settings_api import bin_dir, private  # noqa: E402

LIMIT = 90
# Another app's window, used just before Settings.
OTHER = "import tkinter as t; r = t.Tk(); r.title('Other app'); r.geometry('500x400+60+60'); r.after(200, r.focus_force); r.mainloop()"


class StartupInfo(ctypes.Structure):
    _fields_ = [('cb', w.DWORD), ('reserved', w.LPWSTR), ('desktop', w.LPWSTR), ('title', w.LPWSTR)] + [
        (name, w.DWORD) for name in ('x', 'y', 'xs', 'ys', 'xc', 'yc', 'fill', 'flags')] + [
        ('show', w.WORD), ('cb2', w.WORD), ('more', ctypes.c_void_p), ('stdin', w.HANDLE), ('stdout', w.HANDLE), ('stderr', w.HANDLE)]


class ProcessInfo(ctypes.Structure):
    _fields_ = [('process', w.HANDLE), ('thread', w.HANDLE), ('pid', w.DWORD), ('tid', w.DWORD)]


kernel = ctypes.WinDLL('kernel32', use_last_error=True)
user = ctypes.WinDLL('user32', use_last_error=True)
user.CreateDesktopW.restype = w.HANDLE
user.CreateDesktopW.argtypes = [w.LPCWSTR, ctypes.c_void_p, ctypes.c_void_p, w.DWORD, w.DWORD, ctypes.c_void_p]
kernel.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
kernel.TerminateProcess.argtypes = [w.HANDLE, w.UINT]


def start(command, env, desktop, output):
    """`subprocess` cannot choose the desktop, so this starts the program itself."""
    import msvcrt
    handle = msvcrt.get_osfhandle(output.fileno())
    os.set_handle_inheritable(handle, True)
    info, made = StartupInfo(desktop=desktop, flags=0x100, stdout=handle, stderr=handle), ProcessInfo()
    info.cb = ctypes.sizeof(info)
    block = ctypes.create_unicode_buffer(''.join(f'{k}={v}\0' for k, v in env.items()) + '\0')
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline(map(str, command)))
    if not kernel.CreateProcessW(None, line, None, None, True, 0x08000400, block, None, ctypes.byref(info), ctypes.byref(made)):
        raise ctypes.WinError(ctypes.get_last_error())
    return made.process


def check(exe, what, language, desktop):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        (Path(folder) / 'config.json').write_text(json.dumps({'general': {'ui_language': language, 'setup_done': True}}), 'utf-8')
        log, running = Path(folder) / 'log.txt', []
        with log.open('wb') as output:
            if what == 'focus':
                running.append(start([sys.executable, '-c', OTHER], dict(os.environ), desktop, output))
                kernel.WaitForSingleObject(running[0], 1500)
            running.append(start([exe], private(folder, SMALLTALKAI_CHECK_WINDOWS=what), desktop, output))
            late = kernel.WaitForSingleObject(running[-1], LIMIT * 1000) != 0
            for process in running:
                kernel.TerminateProcess(process, 1)
                kernel.WaitForSingleObject(process, 3000)
        lines = log.read_text('utf-8', 'replace').splitlines()
    problems = [line for line in lines if line.startswith('PROBLEM')]
    done = [line for line in lines if line.startswith('DONE')]
    if problems or late or not done:
        ended = '' if done and not late else ', and it did not finish:\n' + '\n'.join(lines[-20:])
        print('\n'.join([f'FAILED {what} {language}: {len(problems)} problems', *problems]) + ended, flush=True)
        return False
    print(f'PASS {what} {language}: {done[0].split()[1]} windows', flush=True)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--focus', action='store_true')
    parser.add_argument('--exe', type=Path, default=bin_dir() / 'smalltalkai-settings.exe', help='built with --features look')
    args = parser.parse_args()
    if args.focus:
        return 0 if check(args.exe, 'focus', 'en', None) else 1
    desktop = f'SmallTalkAITest{os.getpid()}'
    if not user.CreateDesktopW(desktop, None, None, 0, 0x10000000, None):
        raise ctypes.WinError(ctypes.get_last_error())
    with ThreadPoolExecutor(3) as pool:
        jobs = [pool.submit(check, args.exe, *run, desktop) for run in (('size', 'en'), ('size', 'ar'), ('large', 'en'))]
        return 0 if all([job.result() for job in jobs]) else 1


if __name__ == '__main__':
    sys.exit(main())
