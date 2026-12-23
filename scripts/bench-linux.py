#!/usr/bin/env python3
"""Measure the whole Linux app the way a user feels it, on a private desktop.

Starts its own X server, window manager, D-Bus session and PipeWire graph, so no real
microphone, speaker, clipboard or window is used. The microphone is a virtual one that
plays a recorded clip. Run it once per build and compare the JSON files:

  python3 scripts/bench-linux.py --bin-dir OLD --output old.json
  python3 scripts/bench-linux.py --bin-dir NEW --output new.json

--bin-dir is an installed or staged program folder (with bundled-runtimes). Nothing in
the user's own profile is changed; models and assets are only linked.
Requires Xvfb, kwin_x11, xdotool, PipeWire, WirePlumber and python3-gi (GTK 3).
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import uuid
import wave

ROOT = Path(__file__).resolve().parents[1]
HERTZ = os.sysconf("SC_CLK_TCK")
# No service files: portals, wallets and other desktop services must not start.
DBUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>
"""
PW_CONFIG = """
context.properties = { core.daemon = true core.name = pipewire-0 default.clock.rate = 48000 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert audio.adapt = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
 { name = libpipewire-module-protocol-native }
 { name = libpipewire-module-metadata }
 { name = libpipewire-module-spa-node-factory }
 { name = libpipewire-module-client-node }
 { name = libpipewire-module-access }
 { name = libpipewire-module-adapter }
 { name = libpipewire-module-link-factory }
 { name = libpipewire-module-session-manager }
]
context.objects = [
 { factory = spa-node-factory args = { factory.name = support.node.driver node.name = Dummy-Driver priority.driver = 200000 } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = bench-speaker node.description = BenchSpeaker media.class = Audio/Sink audio.position = [ FL FR ] object.linger = true } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = bench-mic node.description = BenchMic media.class = Audio/Source/Virtual audio.position = [ MONO ] object.linger = true } }
]
"""
# Desktop input needs a permission portal, so the bench ends where the text reaches the clipboard.
WATCHER = """
import time, gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gtk, Gdk
window = Gtk.Window(title='bench window')
window.set_default_size(600, 300)
clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
def received(_, text, at):
    print(at, repr(text or ''), flush=True)
clipboard.connect('owner-change', lambda *_: clipboard.request_text(received, time.monotonic()))
window.show_all(); Gtk.main()
"""


def wait_for(check, timeout, what):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.01)
    raise TimeoutError(what)


def tree(root):
    """The process and everything it started, including workers that were re-parented."""
    parents, found = {}, [root]
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                stat = (entry / "stat").read_text()
                parents[int(entry.name)] = int(stat.rsplit(")", 1)[1].split()[1])
            except (OSError, ValueError):
                pass
    for pid in found:
        found += [child for child, parent in parents.items() if parent == pid]
    return found


def sample(pid):
    """CPU ticks, context switches (wakeups) and private memory of one process."""
    base = Path(f"/proc/{pid}")
    fields = (base / "stat").read_text().rsplit(")", 1)[1].split()
    switches = 0
    for task in (base / "task").iterdir():
        try:
            status = (task / "status").read_text()
        except OSError:
            continue
        switches += int(re.search(r"^voluntary_ctxt_switches:\s+(\d+)", status, re.M)[1])
    try:
        rollup = (base / "smaps_rollup").read_text()
        pss = int(re.search(r"^Pss:\s+(\d+)", rollup, re.M)[1])
        private = sum(map(int, re.findall(r"^Private_\w+:\s+(\d+)", rollup, re.M)))
    except (OSError, TypeError):
        pss = private = 0
    return {"cpu": (int(fields[11]) + int(fields[12])) / HERTZ, "wakeups": switches,
            "pss_mib": pss / 1024, "private_mib": private / 1024, "threads": len(list((base / "task").iterdir()))}


def name(pid):
    try:
        argv = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
        label = Path(argv[0].decode()).name
        return label + (" " + argv[1].decode() if label == "smalltalkai-linux" and argv[1:] else "")
    except (OSError, IndexError):
        return "?"


class Desktop:
    def __init__(self, bin_dir, assets, models, folder, device, stt_model, extra):
        self.bin, self.folder, self.children, self.model = bin_dir, folder, [], stt_model
        env = {k: v for k, v in os.environ.items() if k not in (
            "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "PULSE_SERVER", "PIPEWIRE_REMOTE", "XAUTHORITY", "DISPLAY")
            and not k.startswith("SMALLTALKAI_")}
        runtime = folder / "run"
        runtime.mkdir(mode=0o700)
        env.update(XDG_RUNTIME_DIR=str(runtime), XDG_DATA_HOME=str(folder / "data"),
                   XDG_CONFIG_HOME=str(folder / "config"), XDG_CACHE_HOME=str(folder / "cache"),
                   XDG_STATE_HOME=str(folder / "state"), XDG_SESSION_TYPE="x11",
                   PIPEWIRE_REMOTE="pipewire-0", ALSA_CONFIG_PATH=str(folder / "asound.conf"),
                   XDG_CURRENT_DESKTOP="KDE", DISPLAY=extra["display"])
        (folder / "asound.conf").write_text("pcm.!default { type null }\nctl.!default { type hw card -1 }\n")
        self.env = env
        self.speech_config = {"inference_device": device}
        if extra.get("runtime"):
            self.speech_config["runtime_dir"] = str(extra["runtime"])
        instance = folder / "data/smalltalkai/instances/installed"
        instance.mkdir(parents=True)
        (instance / "assets").mkdir()
        for asset in sorted(assets.iterdir()):
            if not asset.name.startswith("."):
                (instance / "assets" / asset.name).symlink_to(asset)
        self.instance = instance
        self.models = models

    def start(self, command, log, **kwargs):
        output = (self.folder / f"{log}.log").open("ab")
        child = subprocess.Popen(list(map(str, command)), env=kwargs.pop("env", self.env), stdin=subprocess.DEVNULL,
                                 stdout=output, stderr=output, start_new_session=True, **kwargs)
        self.children.append(child)
        return child

    def run(self, *command, timeout=60):
        return subprocess.run(list(map(str, command)), env=self.env, capture_output=True, text=True, timeout=timeout)

    def ctl(self, *command, **kwargs):
        return self.run(self.bin / "smalltalkai-linux", *command, **kwargs)

    def open(self):
        self.start(["Xvfb", self.env["DISPLAY"], "-screen", "0", "1600x900x24", "-nolisten", "tcp"], "xvfb")
        wait_for(lambda: self.run("xdotool", "getmouselocation").returncode == 0, 10, "X server")
        conf = self.folder / "pw"
        conf.mkdir()
        (conf / "private.conf").write_text(PW_CONFIG)
        self.start(["pipewire", "-c", "private.conf"], "pipewire", env={**self.env, "PIPEWIRE_CONFIG_DIR": str(conf)})
        wait_for(lambda: (self.folder / "run/pipewire-0").exists(), 10, "PipeWire")
        self.start(["wireplumber", "-p", "policy"], "wireplumber")
        self.start(["pipewire-pulse"], "pipewire-pulse")
        wait_for(lambda: "bench-mic" in self.run("pactl", "list", "short", "sources").stdout, 10, "virtual microphone")
        self.run("pactl", "set-default-source", "bench-mic")
        settings = self.folder / "config/kwinrc"
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text("[Compositing]\nEnabled=false\n")
        self.start(["kwin_x11"], "kwin")
        wait_for(lambda: self.run("xprop", "-root", "_NET_SUPPORTING_WM_CHECK").stdout.count("0x"), 15, "window manager")
        self.write_config()
        self.editor()

    def write_config(self, **general):
        path = self.folder / "config/smalltalkai/instances/installed/config.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({
            "schema_version": 10,
            "general": {"recording_mode": "hold", "record_hotkey": "Meta+Z", "shortcut_reminders": False, **general},
            "output": {"delivery_mode": "clipboard"},
            "speech": {"selection_mode": "single_model", "single_model_filename": self.model,
                       "model_dir": str(self.models), **self.speech_config},
        }))

    def editor(self):
        script = self.folder / "editor.py"
        script.write_text(WATCHER)
        self.start([sys.executable, script], "editor")
        self.window = wait_for(lambda: self.run("xdotool", "search", "--name", "bench window").stdout.split(), 15, "editor")[-1]
        time.sleep(.5)
        self.run("xdotool", "windowactivate", "--sync", self.window)

    def daemon(self):
        started = time.monotonic()
        self.app = self.start([self.bin / "smalltalkai-linux", "daemon"], "daemon")
        wait_for(lambda: self.app.poll() is not None or self.ctl("status").returncode == 0
                 and (self.instance / "linux-hotkey-backend.json").exists() | bool(list(self.instance.rglob("*hotkey*"))), 20, "daemon")
        assert self.app.poll() is None, (self.folder / "daemon.log").read_text()[-3000:]
        return time.monotonic() - started

    def copied(self):
        lines = (self.folder / "editor.log").read_text().splitlines()
        return [(float(line.split(" ", 1)[0]), eval(line.split(" ", 1)[1])) for line in lines if line[:1].isdigit()]

    def dictate(self, clip, tail=0.0, timeout=60):
        """Hold the shortcut while the clip plays into the microphone."""
        with wave.open(str(clip)) as source:
            seconds = source.getnframes() / source.getframerate()
        count = len(self.copied())
        self.run("xdotool", "keydown", "super", "keydown", "z")
        time.sleep(.25)
        player = subprocess.Popen(["pw-play", "--target", "0", str(clip)], env=self.env)
        # Playback starts once it is linked, so nothing of the clip is lost.
        wait_for(lambda: "bench-mic" in self.run("pw-link", "-i").stdout and self.run(
            "pw-link", "pw-play:output_MONO", "bench-mic:input_MONO").returncode == 0, 5, "microphone link")
        time.sleep(seconds + .12 + tail)
        released = time.monotonic()
        self.run("xdotool", "keyup", "z", "keyup", "super")
        events = wait_for(lambda: self.copied()[count:], timeout, "dictated text")
        player.wait()
        time.sleep(.5)
        return {"text_ms": 1000 * (events[0][0] - released), "text": self.copied()[-1][1]}

    def workers(self, label):
        return [pid for pid in tree(self.app.pid) if name(pid) == label]

    def idle(self, seconds):
        pids = {pid: name(pid) for pid in tree(self.app.pid)}
        # The sound server works for the open microphone too.
        pids.update({child.pid: name(child.pid) for child in self.children if name(child.pid).startswith("pipewire")})
        before = {pid: sample(pid) for pid in pids}
        time.sleep(seconds)
        result = {}
        for pid, label in pids.items():
            try:
                after = sample(pid)
            except OSError:
                continue
            result[label] = {
                "cpu_percent": round(100 * (after["cpu"] - before[pid]["cpu"]) / seconds, 3),
                "wakeups_per_s": round((after["wakeups"] - before[pid]["wakeups"]) / seconds, 1),
                "pss_mib": round(after["pss_mib"], 1), "private_mib": round(after["private_mib"], 1),
                "threads": after["threads"]}
        return result

    def close(self):
        if getattr(self, "app", None):
            self.ctl("shutdown")
        for child in reversed(self.children):
            if child.poll() is None:
                try:
                    os.killpg(child.pid, signal.SIGTERM)
                    child.wait(timeout=4)
                except (subprocess.TimeoutExpired, ProcessLookupError):
                    os.killpg(child.pid, signal.SIGKILL)


def median(values):
    return round(statistics.median(values), 1) if values else None


def inside(args):
    folder = Path(args.folder)
    desktop = Desktop(args.bin_dir, args.assets, args.models, folder, args.device, args.model,
                      {"display": args.display, "runtime": args.runtime})
    result = {"bin_dir": str(args.bin_dir), "device": args.device, "model": args.model}
    clips = [Path(clip) for clip in args.clip]
    try:
        desktop.open()
        result["daemon_ready_ms"] = round(1000 * desktop.daemon())
        time.sleep(4)
        if "idle" in args.only:
            result["idle"] = desktop.idle(args.idle_seconds)
            print(json.dumps(result["idle"], indent=1), flush=True)
        if "dictation" in args.only:
            cold, warm, texts = [], [], []
            for _ in range(args.cold):
                desktop.ctl("unload-model")
                wait_for(lambda: not desktop.workers("smalltalkai-infer"), 15, "worker exit")
                time.sleep(.5)
                cold.append(desktop.dictate(clips[0], timeout=120))
            for _ in range(args.warm):
                for clip in clips:
                    warm.append({"clip": clip.name, **desktop.dictate(clip)})
            result["cold"], result["warm"] = cold, warm
            result["cold_ms"] = median([run["text_ms"] for run in cold])
            result["warm_ms"] = {clip.name: median([run["text_ms"] for run in warm if run["clip"] == clip.name]) for clip in clips}
            result["loaded"] = desktop.idle(min(20, args.idle_seconds))
            print(json.dumps({k: v for k, v in result.items() if k in ("cold_ms", "warm_ms", "loaded")}, indent=1), flush=True)
            for run in cold[:1] + warm[:len(clips)]:
                print(run, flush=True)
    finally:
        try:
            desktop.close()
        finally:
            args.output.write_text(json.dumps(result, ensure_ascii=False, indent=1) + "\n")
            shutil.copytree(folder, args.output.with_suffix(".logs"), dirs_exist_ok=True, symlinks=True,
                            ignore=shutil.ignore_patterns("run", "models", "assets"))


def main():
    home = Path.home() / ".local/share"
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin-dir", type=Path, default=Path("/usr/lib/smalltalkai"))
    parser.add_argument("--assets", type=Path, default=home / "smalltalkai/instances/installed/assets")
    parser.add_argument("--models", type=Path, default=home / "smalltalkai/models")
    parser.add_argument("--model", default="tdt_ctc-110m-q8_0.gguf")
    parser.add_argument("--runtime", type=Path, help="speech runtime folder, when the model is not a Parakeet one")
    parser.add_argument("--device", default="gpu", choices=["cpu", "gpu"])
    parser.add_argument("--clip", action="append", default=[])
    parser.add_argument("--only", action="append", default=[], choices=["idle", "dictation"])
    parser.add_argument("--cold", type=int, default=5)
    parser.add_argument("--warm", type=int, default=5)
    parser.add_argument("--idle-seconds", type=int, default=60)
    parser.add_argument("--display", default=":77")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--folder", help=argparse.SUPPRESS)
    args = parser.parse_args()
    args.clip = args.clip or [str(ROOT / "fixtures/parakeet-smoke.wav")]
    args.only = args.only or ["idle", "dictation"]
    args.bin_dir, args.output = args.bin_dir.resolve(), args.output.resolve()
    if args.folder:
        return inside(args)
    with tempfile.TemporaryDirectory(prefix="stk-") as folder:
        config = Path(folder) / "dbus.conf"
        config.write_text(DBUS_CONFIG)
        command = ["dbus-run-session", "--config-file", str(config), "--", sys.executable, str(Path(__file__).resolve()), *sys.argv[1:], "--folder", folder]
        return subprocess.run(command, check=False).returncode


if __name__ == "__main__":
    sys.exit(main())
