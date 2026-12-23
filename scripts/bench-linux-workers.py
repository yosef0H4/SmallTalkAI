#!/usr/bin/env python3
"""Time the Linux speech, reading and OCR workers alone, and keep what they produced.

Compare builds by running this once per build and looking at both the times and the output:
the text for dictation and OCR, and a hash of the sound for reading aloud.
"""

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("speech", ROOT / "scripts/bench-speech-devices.py")
speech = importlib.util.module_from_spec(spec)
spec.loader.exec_module(speech)

SENTENCES = [
    "Hello world.",
    "SmallTalk reads this paragraph aloud while I keep working in another window.",
    "The quick brown fox jumps over the lazy dog, and then it rests under a wide old tree "
    "until the evening comes and the birds begin to sing again.",
]


def status(pid):
    values = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        key, _, value = line.partition(":")
        if key in ("VmHWM", "VmRSS", "Threads"):
            values[key] = int(value.split()[0]) / (1 if key == "Threads" else 1024)
    return values


def cpu_seconds(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def vram(pid):
    try:
        rows = subprocess.run(
            ["nvidia-smi", "--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"],
            capture_output=True, text=True, timeout=5).stdout.splitlines()
        rows += [f"{row[1]},{row[7]}" for row in (line.split() for line in subprocess.run(
            ["nvidia-smi", "pmon", "-c", "1", "-s", "m"],
            capture_output=True, text=True, timeout=5).stdout.splitlines())
            if len(row) > 7 and row[1].isdigit()] if not rows else []
        return next((int(row.split(",")[1]) for row in rows if int(row.split(",")[0]) == pid), None)
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


class Case:
    """Starts one worker and sends it requests."""

    def __init__(self, args):
        self.args = args
        self.items = args.item
        self.count = 0

    def start(self, folder):
        args = self.args
        binary = {"stt": "infer", "tts": "tts", "ocr": "ocr"}[args.feature]
        command = [str(args.bin_dir / f"smalltalkai-{binary}"), "--runtime-dir", str(args.runtime)]
        if args.feature == "stt":
            command += ["--model-path", str(args.model), "--language", args.language,
                        "--inference-device", args.device, "--log-path", str(folder / "log")]
        else:
            command += ["--model-dir", str(args.model), "--device", args.device]
        command += args.worker_arg
        env = speech.env_for(args.runtime, folder)
        env.update(VK_LOADER_LAYERS_DISABLE="~implicit~", VK_LOADER_LAYERS_ALLOW="",
                   SMALLTALKAI_READER_CAPTURE_DIR=str(args.capture_dir or folder))
        if not args.first_ever:
            for name in ("XDG_CACHE_HOME", "HOME"):
                env[name] = os.environ.get(name) or str(Path.home() / ".cache")
        env.update(value.split("=", 1) for value in args.env)
        began = time.perf_counter()
        protocol = "stt" if args.feature == "stt" else "reader"
        nice, speech.shutil.which = speech.shutil.which, lambda _: None
        try:
            worker = speech.Worker(command, env, args.log, protocol)
        finally:
            speech.shutil.which = nice
        if protocol == "stt":
            worker.stt_send(1)
            worker.receive(30)
        else:
            worker.reader_send({"type": "hello", "protocol": 1, "incarnation": "bench"})
            worker.receive(30)
        return worker, began

    def request(self, worker, item):
        """Returns first-result and total milliseconds with the output."""
        self.count += 1
        args, job = self.args, str(self.count)
        began = time.perf_counter()
        now = lambda: (time.perf_counter() - began) * 1000
        if args.feature == "stt":
            pcm = self.pcm(item)
            began = time.perf_counter()
            worker.stt_send(3, self.count, speech.struct.pack("<II", 16000, len(pcm) // 2) + pcm)
            kind, _, body = worker.receive(300)
            text = body.decode()
            if kind != 5:
                raise RuntimeError(text)
            return now(), now(), text
        if args.feature == "tts":
            worker.reader_send({
                "type": "synthesize", "job_id": job, "generation": 1, "sentence": 0, "unit": 0,
                "text": item, "voice": args.voice, "steps": 5, "language": args.language,
                "speed": 1.0, "device": args.device})
        else:
            worker.reader_send({"type": "recognize", "job_id": job, "generation": 1,
                                "image_path": item, "language": args.language})
        first, output, sound, samples, rate = None, [], hashlib.sha256(), 0, 1
        while True:
            kind, event, pcm = worker.receive(300)
            if kind == "pcm":
                first = first or now()
                sound.update(pcm)
                samples += len(pcm) // 2
                rate = event["sample_rate"]
            elif event["type"] == "error":
                raise RuntimeError(str(event))
            elif event["type"] == "text":
                first = first or now()
                output.append(event["text"])
            elif event["type"] == "finished":
                break
        total = now()
        if args.feature == "tts":
            return first, total, f"{sound.hexdigest()[:16]} {samples / rate:.2f}s"
        return first or total, total, "\n".join(output)

    def pcm(self, item):
        cache = self.__dict__.setdefault("sounds", {})
        if item not in cache:
            cache[item] = speech.pcm_source(item)
        return cache[item]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("feature", choices=["stt", "tts", "ocr"])
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--device", default="cpu")
    parser.add_argument("--language", default="en")
    parser.add_argument("--voice", default="af_heart")
    parser.add_argument("--item", action="append", default=[], help="clip, image or sentence")
    parser.add_argument("--cold", type=int, default=3)
    parser.add_argument("--warm", type=int, default=5)
    parser.add_argument("--env", action="append", default=[], metavar="NAME=VALUE")
    parser.add_argument("--worker-arg", action="append", default=[])
    parser.add_argument("--capture-dir", type=Path)
    parser.add_argument("--log", default="/dev/null")
    parser.add_argument("--first-ever", action="store_true",
                        help="start each cold run without the graphics driver's saved shaders")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not args.item:
        args.item = SENTENCES if args.feature == "tts" else [str(ROOT / "fixtures/asr/english.wav")]
    case = Case(args)
    result = {"cold": [], "items": {}}
    for run in range(args.cold):
        with tempfile.TemporaryDirectory() as folder:
            for item in args.item if args.feature == "stt" else []:
                case.pcm(item)
            worker, began = case.start(Path(folder))
            pid = worker.child.pid
            try:
                case.request(worker, args.item[0])
                result["cold"].append(round((time.perf_counter() - began) * 1000))
                if run < args.cold - 1:
                    continue
                for item in args.item:
                    runs, used = [], cpu_seconds(pid)
                    for _ in range(args.warm):
                        runs.append(case.request(worker, item))
                    outputs = sorted({text for _, _, text in runs})
                    result["items"][item] = {
                        "first_ms": round(statistics.median(run[0] for run in runs)),
                        "total_ms": round(statistics.median(run[1] for run in runs)),
                        "best_ms": round(min(run[1] for run in runs)),
                        "cpu_ms": round((cpu_seconds(pid) - used) * 1000 / args.warm),
                        "output": outputs[0] if len(outputs) == 1 else outputs,
                    }
                memory = status(pid)
                result.update(peak_mib=round(memory["VmHWM"]), rss_mib=round(memory["VmRSS"]),
                              threads=round(memory["Threads"]), vram_mib=vram(pid))
            finally:
                worker.close()
    result["cold_ms"] = round(statistics.median(result["cold"]))
    if args.output:
        args.output.write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n")
    print(f"cold {result['cold_ms']} {result['cold']} peak {result['peak_mib']} MiB "
          f"rss {result['rss_mib']} vram {result['vram_mib']} threads {result['threads']}")
    for item, row in result["items"].items():
        print(f"{row['first_ms']:6} first {row['total_ms']:6} ms (best {row['best_ms']}) "
              f"cpu {row['cpu_ms']:6}  {Path(item).name[:28]:28} {str(row['output'])[:150]!r}")


if __name__ == "__main__":
    main()
