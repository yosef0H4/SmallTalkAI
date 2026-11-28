"""Play a local speech fixture through VB-CABLE between private shell recording actions."""

import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import sys
import time
import wave


class DeviceCaps(c.Structure):
    _fields_ = [("manufacturer", w.WORD), ("product", w.WORD), ("version", w.UINT),
                ("name", c.c_wchar * 32), ("formats", w.DWORD), ("channels", w.WORD),
                ("reserved", w.WORD), ("support", w.DWORD)]


class WaveFormat(c.Structure):
    _fields_ = [("tag", w.WORD), ("channels", w.WORD), ("rate", w.DWORD),
                ("bytes_per_second", w.DWORD), ("alignment", w.WORD),
                ("bits", w.WORD), ("extra", w.WORD)]


class WaveHeader(c.Structure):
    _fields_ = [("data", c.c_void_p), ("size", w.DWORD), ("recorded", w.DWORD),
                ("user", c.c_size_t), ("flags", w.DWORD), ("loops", w.DWORD),
                ("next", c.c_void_p), ("reserved", c.c_size_t)]


audio = c.WinDLL("winmm")
user = c.WinDLL("user32")
user.GetForegroundWindow.restype = w.HWND
user.GetWindowThreadProcessId.argtypes = (w.HWND, c.POINTER(w.DWORD))
user.PostMessageW.argtypes = (w.HWND, w.UINT, w.WPARAM, w.LPARAM)


def require_focus(pid, cancelled):
    window = user.GetForegroundWindow()
    focused = w.DWORD()
    user.GetWindowThreadProcessId(window, c.byref(focused))
    if focused.value != pid or cancelled.exists():
        raise RuntimeError("Private Tauri input lost focus. Aborted without sending further input.")
    return window


def check(status):
    if status:
        raise RuntimeError(f"VB-CABLE playback failed (MMRESULT {status})")


def main():
    action = sys.argv[1]
    pid, shell, shell_pid = map(int, sys.argv[2:5])
    cancelled = Path(sys.argv[5])
    owner = w.DWORD()
    user.GetWindowThreadProcessId(shell, c.byref(owner))
    if owner.value != shell_pid:
        raise RuntimeError("Private shell window no longer belongs to the test process")
    if action == "deliver":
        target = require_focus(pid, cancelled)
        released = time.time_ns() // 1_000_000
        if not user.PostMessageW(shell, 0x8036, 3, target):
            raise RuntimeError("Could not start private text delivery")
        print(json.dumps({"released": released}))
        return
    if action != "record":
        raise ValueError(f"Unknown test action: {action}")
    wav_path = sys.argv[6]
    candidates = []
    for device in range(audio.waveOutGetNumDevs()):
        caps = DeviceCaps()
        if audio.waveOutGetDevCapsW(c.c_size_t(device), c.byref(caps), c.sizeof(caps)) == 0:
            if caps.name.startswith("CABLE Input (VB-Audio Virtual"):
                candidates.append(device)
    if len(candidates) != 1:
        raise RuntimeError("Expected one VB-CABLE playback endpoint; system speakers were left alone.")
    with wave.open(wav_path, "rb") as source:
        channels, rate, width = source.getnchannels(), source.getframerate(), source.getsampwidth()
        data = c.create_string_buffer(source.readframes(source.getnframes()))
    fmt = WaveFormat(1, channels, rate, channels * rate * width, channels * width, width * 8, 0)
    waveout = c.c_void_p()
    check(audio.waveOutOpen(c.byref(waveout), candidates[0], c.byref(fmt), None, None, 0))
    header = WaveHeader(c.addressof(data), c.sizeof(data) - 1)
    try:
        check(audio.waveOutPrepareHeader(waveout, c.byref(header), c.sizeof(header)))
        require_focus(pid, cancelled)
        down = time.time_ns() // 1_000_000
        if not user.PostMessageW(shell, 0x8036, 1, 0):
            raise RuntimeError("Could not start private dictation")
        try:
            time.sleep(0.25)
            require_focus(pid, cancelled)
            check(audio.waveOutWrite(waveout, c.byref(header), c.sizeof(header)))
            deadline = time.monotonic() + 15
            while not header.flags & 1:
                require_focus(pid, cancelled)
                if time.monotonic() >= deadline:
                    raise RuntimeError("VB-CABLE fixture playback timed out")
                time.sleep(0.02)
            time.sleep(0.18)
            require_focus(pid, cancelled)
        except BaseException:
            cancelled.touch()
            user.PostMessageW(shell, 0x8036, 2, 0)
            raise
        released = time.time_ns() // 1_000_000
        if not user.PostMessageW(shell, 0x8036, 0, 0):
            raise RuntimeError("Could not stop private dictation")
        print(json.dumps({"pressed": down, "released": released}))
    finally:
        audio.waveOutReset(waveout)
        audio.waveOutUnprepareHeader(waveout, c.byref(header), c.sizeof(header))
        audio.waveOutClose(waveout)


if __name__ == "__main__":
    main()
