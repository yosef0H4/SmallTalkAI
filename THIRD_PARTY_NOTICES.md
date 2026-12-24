# Third-party notices

SmallTalkAI source does not vendor Parakeet runtime binaries, GGUF model files, AutoHotkey, or other external source trees. Third-party components used by developers or included in a separate packaged build remain under their upstream licenses.

The Windows installer packages the two Windows x64 libraries from the pinned
Microsoft ONNX Runtime npm package for WebGPU acceleration. It also contains a
Sherpa-ONNX C API build with WebGPU enabled, its build script, and the Sherpa-ONNX
and eSpeak NG licenses. Windows and Linux packages include the official Parakeet
Vulkan and Sherpa-ONNX CPU shared-library releases.
[ONNX Runtime license and third-party notices](https://github.com/microsoft/onnxruntime/tree/v1.31.1)

## Optional packaged runtime components

- AutoHotkey v2 runtime (GPL-2.0), an unmodified separate program that runs the tray and shortcut scripts, when included in a packaged build.
- eSpeak NG (GPL-3.0-or-later), built into the Sherpa-ONNX library that the separate read-aloud program loads.
- [Rune](https://github.com/anomalyco/rune) (MIT), the window toolkit of Settings.
- [Symphonia](https://github.com/pdeljanov/Symphonia) (MPL-2.0), which opens audio files.
- Parakeet runtime files under `runtime/external/parakeet-runtime/`, when included in a packaged build.
- Parakeet/GGUF speech model files under `runtime/external/parakeet-runtime/.../models/`, when included in a packaged build.
- Rust crate dependencies compiled into the SmallTalkAI binaries, as recorded in `Cargo.lock`.

SmallTalkAI includes [CrispASR v0.8.61](https://github.com/CrispStrobe/CrispASR/releases/tag/v0.8.61)
CPU and Vulkan runtimes, and can download its CUDA runtime, under the MIT license. The Linux
runtimes carry OpenBLAS and reference BLAS (BSD 3-Clause) and the GCC runtime libraries libgomp and
libgfortran (GPL-3.0 with the GCC Runtime Library Exception) and libquadmath (LGPL-2.1-or-later).
The optional Cohere transcription weights are Apache 2.0 GGUF conversions
from the CrispASR maintainer, derived from the Cohere Labs models.

- [Transcribe 2.0 Nano GGUF](https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF)
- [Transcribe 2.0 GGUF](https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF)
- [Transcribe 03-2026 GGUF](https://huggingface.co/cstr/cohere-transcribe-03-2026-GGUF)
- [Transcribe Arabic GGUF](https://huggingface.co/cstr/cohere-transcribe-arabic-07-2026-GGUF)

The optional subtitles model [X-ASR](https://github.com/Gilgamesh-J/X-ASR) is licensed under
Apache 2.0. It is downloaded as converted by the
[Sherpa-ONNX project](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models).

Other optional CrispASR model downloads retain their upstream model licenses.
The pinned GGUF model cards are linked from the download URLs in
`assets/catalog/crispasr-models.json`. Whisper weights use the
[whisper.cpp project’s GGML conversions](https://huggingface.co/ggerganov/whisper.cpp).


The optional Arabic model `lemura-arabic-asr-lite-q8_0.gguf` is converted from
[`lemuralabs/lemura-arabic-asr-lite`](https://huggingface.co/lemuralabs/lemura-arabic-asr-lite)
by Lemura AI Labs. The source model is licensed under Creative Commons
Attribution 4.0 International (CC BY 4.0). The GGUF is a format and
quantization conversion; it retains the source model's license and attribution.
Conversion used the `mudler/parakeet.cpp` v0.5.0 converter.
The finished Q8 GGUF is distributed at
https://huggingface.co/yosef0H4/lemura-arabic-asr-lite-GGUF.

The English Q8 model comes from
[`mudler/parakeet-cpp-gguf`](https://huggingface.co/mudler/parakeet-cpp-gguf).
The Windows Vulkan runtime is the official `mudler/parakeet.cpp` v0.5.0
shared-library release.

The three `fixtures/asr/real-fleurs-ar-eg-*.wav` recordings are resampled
from the `ar_eg/test` split of [Google FLEURS](https://huggingface.co/datasets/google/fleurs),
licensed under CC BY 4.0. They remain test fixtures and are not training data.

See the upstream projects and bundled files for detailed license terms. Do not publish packaged runtime/model artifacts unless you have reviewed and satisfied the applicable upstream redistribution and attribution requirements.
# Phosphor Icons

The Settings UI includes a small bundled subset of Phosphor Icons Core 2.1.1.
Copyright (c) 2023 Phosphor Icons. Licensed under the MIT License.
https://github.com/phosphor-icons/core

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

# Bundled fonts

JetBrains Mono is used for waveform glyphs; Noto Sans Arabic is used for Arabic UI text. Both are licensed under SIL Open Font License 1.1. The font license texts are in `assets/fonts/LICENSE-JetBrainsMono.txt` and `assets/fonts/LICENSE-NotoSansArabic.txt`, and Windows packages include them in `licenses/`. Noto Sans Arabic's Regular face and browser WOFF2 are derived from the upstream variable face at weight 400.

The English Settings typeface, SmallTalkAI Paper Sans, is a subset of Adobe Source Sans 3. The SIL Open Font License 1.1 and Adobe copyright notice ship with the font in `web/settings/public/settings-sans-license.txt` and in distribution packages.

SmallTalkAI Overlay Icons is a renamed 12-glyph subset of Font Awesome Free Solid 6.7.2 (Copyright 2024 Fonticons, Inc.). The Linux tooltip uses it for the microphone and shortcut symbols. The SIL Open Font License 1.1 and upstream notices ship in `assets/fonts/LICENSE-FontAwesomeFree.txt` and in Linux distribution packages.

## fastText language identification

The unmodified Facebook AI Research `lid.176.ftz` model is distributed under CC BY-SA 3.0. See `assets/language/ATTRIBUTION.md` and `LICENSE-CC-BY-SA-3.0.txt` (also installed with the package licenses). The fastText library is MIT licensed.

## Linux emulated input transport

The Rust EIS client uses [reis](https://github.com/ids1024/reis) 0.7.1,
licensed under the MIT license. It carries compositor-authorized RemoteDesktop
input over the EI protocol; no libei binaries are bundled.

