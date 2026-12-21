#!/usr/bin/env python3
"""Exercise a real Cohere model in the app's inference worker."""
import argparse
import importlib.util
from pathlib import Path
import struct
import subprocess
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    'inference_devices', ROOT / 'scripts/test-inference-devices.py'
)
wire = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wire)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--infer', type=Path, required=True)
    parser.add_argument('--runtime-dir', type=Path, required=True)
    parser.add_argument('--model-path', type=Path, required=True)
    parser.add_argument('--device', choices=['cpu', 'gpu'], required=True)
    parser.add_argument('--language', default='auto', help='Language given to the model')
    parser.add_argument('--expected-gpu', help='Physical GPU name reported by the runtime')
    parser.add_argument('--expected-backend', choices=['CPU', 'Vulkan0', 'CUDA0'])
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix='smalltalkai-cohere-test-') as temp:
        errors_path = Path(temp) / 'native.log'
        with errors_path.open('wb') as errors, subprocess.Popen(
            [str(args.infer), '--runtime-dir', str(args.runtime_dir),
             '--model-path', str(args.model_path), '--inference-device', args.device,
             '--language', args.language,
             '--log-path', str(Path(temp) / 'infer.log')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors,
        ) as worker:
            try:
                assert wire.request(worker, wire.HELLO)[0] == wire.HELLO_ACK
                assert wire.request(worker, 11)[0] == 12
                assert wire.read_frame(worker.stdout)[0] == 13

                english = ROOT / 'fixtures/asr/english.wav'
                kind, session, transcript = wire.request(worker, wire.TRANSCRIBE_WAV,
                                                         str(english).encode(), 41)
                assert (kind, session) == (wire.TRANSCRIPT, 41), transcript
                assert 'save the new model' in transcript.decode().lower(), transcript

                arabic = ROOT / 'fixtures/asr/arabic-eg.wav'
                with wave.open(str(arabic), 'rb') as audio:
                    assert audio.getparams()[:3] == (1, 2, 16000)
                    frames = audio.getnframes()
                    body = struct.pack('<II', 16000, frames) + audio.readframes(frames)
                kind, session, transcript = wire.request(worker, 3, body, 42)
                assert (kind, session) == (wire.TRANSCRIPT, 42), transcript
                assert 'الملف' in transcript.decode(), transcript
                # A cut-off fragment is ambiguous, so the chosen language decides.
                with wave.open(str(ROOT / 'fixtures/asr/arabic-gulf.wav'), 'rb') as audio:
                    assert audio.getparams()[:3] == (1, 2, 16000)
                    audio.setpos(16 * 2600)
                    body = struct.pack('<II', 16000, 16 * 800) + audio.readframes(16 * 800)
                kind, session, fragment = wire.request(worker, 3, body, 43)
                assert (kind, session) == (wire.TRANSCRIPT, 43), fragment
                arabic_letters = any('\u0600' <= letter <= '\u06ff' for letter in fragment.decode())
                if args.language in ('ar', 'en'):
                    assert arabic_letters == (args.language == 'ar'), fragment.decode()

                assert wire.request(worker, wire.SHUTDOWN)[0] == wire.SHUTDOWN_ACK
                assert worker.wait(timeout=10) == 0
                diagnostics = errors_path.read_text(errors='replace')
                if args.expected_gpu:
                    assert args.expected_gpu in diagnostics
                if args.expected_backend:
                    assert any(line.startswith('cohere_v2: encoder') and
                               line.endswith(f'backend {args.expected_backend}')
                               for line in diagnostics.splitlines()), diagnostics[-2000:]
                print(f'PASS {args.model_path.name} on {args.device}, language {args.language}: warm-up, English WAV, Arabic PCM, shutdown')
            finally:
                if worker.poll() is None:
                    worker.kill()
                    worker.wait(timeout=10)


if __name__ == '__main__':
    main()
