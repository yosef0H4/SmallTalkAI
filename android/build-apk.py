"""Build the SmallTalkAI Android dictation APK.

Usage: python android/build-apk.py
Fetches the CrispASR Android runtime (same release as the desktop catalog),
builds the Rust bridge with cargo-ndk, copies the shared desktop locale files
and font, then runs Gradle. Output: artifacts/android/smalltalkai-android.apk
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.request
from pathlib import Path

ANDROID = Path(__file__).resolve().parent
ROOT = ANDROID.parent
CRISPASR_VERSION = "v0.8.61"
# The Sherpa-ONNX release of the desktop catalog.
SHERPA = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.8/sherpa-onnx-v1.13.8-android.tar.bz2"
SHERPA_SHA256 = "2ff63469a71cb6009aa2e3ed5f4a670f8abdcbe4bb9ffd23776afc792a6b4f44"
CRISPASR = f"https://github.com/CrispStrobe/CrispASR/releases/download/{CRISPASR_VERSION}/crispasr-android-arm64-v8a.tar.gz"
LOCAL = Path(os.environ.get("LOCALAPPDATA", Path.home()))
SDK = Path(os.environ.get("ANDROID_HOME") or LOCAL / "Android" / "Sdk")
JAVA = Path(os.environ.get("JAVA_HOME") or r"C:\Program Files\Android\Android Studio\jbr")
EXE = ".exe" if os.name == "nt" else ""
HOST = "windows-x86_64" if os.name == "nt" else "linux-x86_64"


def ndk() -> Path:
    versions = sorted((SDK / "ndk").iterdir(), key=lambda p: [int(x) for x in p.name.split(".") if x.isdigit()])
    return versions[-1]


def run(*args, **kw):
    print("+", " ".join(map(str, args)), flush=True)
    subprocess.run(list(map(str, args)), check=True, timeout=1800, **kw)


def package_dawn(runtime: Path, strip: Path, jni: Path, cache: Path) -> None:
    """The desktop's Dawn runtime, and Sherpa patched to use it. Both also serve the processor."""
    source, build = cache / "sherpa-onnx", cache / "sherpa-arm64"
    patch = ROOT / "scripts/sherpa-webgpu.patch"
    if not source.is_dir():
        run("git", "-c", "core.longpaths=true", "clone", "--quiet", "--depth", "1", "--branch", "v1.13.8",
            "https://github.com/k2-fsa/sherpa-onnx.git", source)
    head = subprocess.check_output(["git", "-C", str(source), "rev-parse", "HEAD"], text=True).strip()
    if head != "11afbd009a7f8c08f4bcf2fc1b265d0df4670fbf":
        sys.exit(f"Unexpected Sherpa-ONNX source: {head}")
    if subprocess.run(["git", "-C", str(source), "apply", "--reverse", "--check", "--ignore-whitespace", str(patch)], capture_output=True).returncode:
        # An older version of the patch may still be applied.
        run("git", "-C", source, "checkout", "--", ".")
        run("git", "-C", source, "apply", "--ignore-whitespace", patch)
    # The runtime's own headers, in one folder as Sherpa expects.
    headers = cache / "onnxruntime-include"
    shutil.rmtree(headers, ignore_errors=True)
    headers.mkdir()
    tree = next(path for path in runtime.parents if path.name.startswith("build-"))
    for header in (tree.with_name(tree.name.replace("build-", "src-", 1)) / "include/onnxruntime/core/session").glob("*.h"):
        shutil.copy2(header, headers / header.name)  # An unchanged time spares a full rebuild.
    env = dict(os.environ, SHERPA_ONNXRUNTIME_INCLUDE_DIR=headers.as_posix(), SHERPA_ONNXRUNTIME_LIB_DIR=runtime.parent.as_posix())
    # API 26 leaves out NNAPI, which Android has retired and this runtime does not contain.
    run("cmake", "-S", source, "-B", build, "-G", "Ninja", f"-DCMAKE_TOOLCHAIN_FILE={(ndk() / 'build/cmake/android.toolchain.cmake').as_posix()}",
        "-DANDROID_ABI=arm64-v8a", "-DANDROID_PLATFORM=android-26", "-DCMAKE_BUILD_TYPE=Release", "-DBUILD_SHARED_LIBS=ON",
        "-DSHERPA_ONNX_ENABLE_C_API=ON", "-DSHERPA_ONNX_ENABLE_JNI=OFF", "-DSHERPA_ONNX_ENABLE_BINARY=OFF",
        "-DSHERPA_ONNX_ENABLE_PORTAUDIO=OFF", "-DSHERPA_ONNX_ENABLE_WEBSOCKET=OFF", "-DSHERPA_ONNX_ENABLE_SPEAKER_DIARIZATION=OFF",
        "-DBUILD_ESPEAK_NG_EXE=OFF", "-DBUILD_ESPEAK_NG_TESTS=OFF", "-DBUILD_PIPER_PHONMIZE_EXE=OFF", "-DBUILD_PIPER_PHONMIZE_TESTS=OFF", env=env)
    run("cmake", "--build", build, "--parallel", os.environ.get("CARGO_BUILD_JOBS", "6"), "--target", "sherpa-onnx-c-api", env=env)
    run(strip, "--strip-unneeded", "-o", jni / "libonnxruntime.so", runtime)
    run(strip, "--strip-unneeded", "-o", jni / "libsherpa-onnx-c-api.so", build / "lib/libsherpa-onnx-c-api.so")


def package_workers(abi: str, env: dict, strip: Path, jni: Path, cache: Path) -> None:
    """The desktop speech and OCR workers with their runtime. Android installs only lib*.so, so they carry that name."""
    archive = cache / SHERPA.rsplit("/", 1)[1]
    if not archive.exists():
        print("downloading", SHERPA)
        urllib.request.urlretrieve(SHERPA, archive.with_suffix(".part"))
        archive.with_suffix(".part").rename(archive)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != SHERPA_SHA256:
        sys.exit(f"Wrong checksum: {archive}")
    with tarfile.open(archive) as tar:
        for member in tar.getmembers():
            name = Path(member.name).name
            if member.isfile() and f"/{abi}/" in member.name and name in {"libonnxruntime.so", "libsherpa-onnx-c-api.so"}:
                raw = cache / name
                with tar.extractfile(member) as source, open(raw, "wb") as target:
                    shutil.copyfileobj(source, target)
                run(strip, "--strip-unneeded", "-o", jni / name, raw)
                raw.unlink()
    triple = {"arm64-v8a": "aarch64-linux-android", "x86_64": "x86_64-linux-android"}[abi]
    target = cache / "workers"
    # One self-contained program each: the C++ runtime is linked in.
    env = dict(env, CARGO_TARGET_DIR=str(target), CXXSTDLIB="c++_static",
               CARGO_PROFILE_RELEASE_LTO="fat", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1", CARGO_PROFILE_RELEASE_PANIC="abort")
    env[f"CARGO_TARGET_{triple.upper().replace('-', '_')}_RUSTFLAGS"] = "-C link-arg=-lc++abi"
    run("cargo", "ndk", "-t", abi, "-P", "29", "build", "--release", "-p", "smalltalkai-tts", "-p", "smalltalkai-ocr", cwd=ROOT, env=env)
    for name in ("smalltalkai-tts", "smalltalkai-ocr"):
        run(strip, "--strip-all", "-o", jni / f"lib{name}.so", target / triple / "release" / name)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vulkan-build", type=Path, help="Path to a CrispASR Android Vulkan CMake build")
    parser.add_argument("--parakeet-build", type=Path, help="Path to a Parakeet Android CMake build")
    parser.add_argument("--dawn", type=Path, help="libonnxruntime.so from scripts/build-dawn-runtime.py --android: "
                        "read aloud and image text can then use the GPU")
    parser.add_argument("--worker-abi", default="arm64-v8a", choices=("arm64-v8a", "x86_64"),
                        help="x86_64 only for the emulator, whose ARM translation cannot run ONNX Runtime")
    args = parser.parse_args()
    tools = ndk() / "toolchains" / "llvm" / "prebuilt" / HOST
    strip = tools / "bin" / f"llvm-strip{EXE}"
    jni = ANDROID / "app" / "src" / "main" / "jniLibs" / "arm64-v8a"
    jni.mkdir(parents=True, exist_ok=True)

    cache = ANDROID / ".cache"
    cache.mkdir(exist_ok=True)
    libraries = {
        "libcrispasr.so": "src",
        "libggml.so": "ggml/src",
        "libggml-base.so": "ggml/src",
        "libggml-cpu.so": "ggml/src",
    }
    if args.vulkan_build:
        libraries["libggml-vulkan.so"] = "ggml/src/ggml-vulkan"
        sources = {name: args.vulkan_build / folder / name for name, folder in libraries.items()}
        for source in sources.values():
            if not source.is_file():
                parser.error(f"Missing Vulkan runtime library: {source}")
        for name, source in sources.items():
            run(strip, "--strip-unneeded", "-o", jni / name, source)
    else:
        (jni / "libggml-vulkan.so").unlink(missing_ok=True)
        archive = cache / f"crispasr-{CRISPASR_VERSION}-android-arm64-v8a.tar.gz"
        if not archive.exists():
            print("downloading", CRISPASR)
            urllib.request.urlretrieve(CRISPASR, archive.with_suffix(".part"))
            archive.with_suffix(".part").rename(archive)
        with tarfile.open(archive) as tar:
            for member in tar.getmembers():
                name = Path(member.name).name
                if member.isfile() and name in {"libcrispasr.so", "libggml.so", "libggml-base.so", "libggml-cpu.so"}:
                    raw = cache / name
                    with tar.extractfile(member) as source, open(raw, "wb") as target:
                        shutil.copyfileobj(source, target)
                    run(strip, "--strip-unneeded", "-o", jni / name, raw)
                    raw.unlink()
    for feature in ("dotprod", "i8mm"):
        name = f"libggml-cpu-{feature}.so"
        source = cache / f"cpu-{feature}-arm64/ggml/src/libggml-cpu.so"
        (jni / name).unlink(missing_ok=True)
        if args.vulkan_build and source.is_file():
            run(strip, "--strip-unneeded", "-o", jni / name, source)
        else:
            print(f"without {name}: speech on the processor is slower on newer phones")
    if args.parakeet_build:
        native = args.parakeet_build / "libparakeet.so"
        if not native.is_file():
            parser.error(f"Missing Android Parakeet library: {native}")
        run(strip, "--strip-unneeded", "-o", jni / native.name, native)
    else:
        (jni / "libparakeet.so").unlink(missing_ok=True)
    omp = next((tools / "lib").rglob("linux/aarch64/libomp.so"))
    run(strip, "--strip-unneeded", "-o", jni / "libomp.so", omp)

    env = dict(os.environ, ANDROID_NDK_HOME=str(ndk()))
    package_workers(args.worker_abi, env, strip, jni, cache)
    if args.dawn:
        package_dawn(args.dawn.resolve(), strip, jni, cache)
    run("cargo", "ndk", "-t", "arm64-v8a", "-P", "29", "-o", ANDROID / "app" / "src" / "main" / "jniLibs",
        "build", "--release", cwd=ANDROID / "rust", env=env)

    assets = ANDROID / "app" / "src" / "main" / "assets"
    (assets / "locales").mkdir(parents=True, exist_ok=True)
    (assets / "fonts").mkdir(parents=True, exist_ok=True)
    (assets / "catalog").mkdir(parents=True, exist_ok=True)
    for name in ("cohere-models.json", "crispasr-models.json", "parakeet-models.json"):
        shutil.copy(ROOT / "assets" / "catalog" / name, assets / "catalog" / name)
    # Voices and recognition models: the desktop catalog's own entries.
    import json
    modules = json.loads((ROOT / "assets/catalog/modules.json").read_text(encoding="utf-8"))["models"]
    downloads = {row["id"]: row for row in json.loads((ROOT / "assets/catalog/downloads.json").read_text(encoding="utf-8"))}
    features = {model["asset"]: model["feature"] for model in modules if model["feature"] in ("tts", "ocr")}
    rows = {part: dict(downloads[part]) for asset in features for part in downloads[asset]["dependencies"]}
    rows.update({asset: dict(downloads[asset], feature=feature) for asset, feature in features.items()})
    (assets / "catalog" / "reader-assets.json").write_text(json.dumps(list(rows.values()), ensure_ascii=False), encoding="utf-8")
    shutil.copy(ROOT / "assets/language/lid.176.ftz", assets / "lid.176.ftz")
    shutil.copy(ROOT / "icons/hicolor/256x256/apps/smalltalkai.png",
                ANDROID / "app/src/main/res/drawable/smalltalkai.png")
    locales = ROOT / "web" / "settings" / "src" / "lib" / "locales"
    for lang in ("en", "ar"):
        shutil.copy(locales / f"desktop.{lang}.json", assets / "locales" / f"desktop.{lang}.json")
        shutil.copy(ANDROID / "app" / "src" / "main" / "locales" / f"android.{lang}.json", assets / "locales" / f"android.{lang}.json")
    # Settings strings the keyboard setup reuses (toggle labels).
    for lang in ("en", "ar"):
        settings = json.loads((locales / f"{lang}.json").read_text(encoding="utf-8"))
        android = json.loads((assets / "locales" / f"android.{lang}.json").read_text(encoding="utf-8"))
        for key in ("reader.save_audio", "reader.share_audio", "reader.making_audio", "reader.cancel_audio", "reading.failed"):
            android.setdefault(key, settings[key])
        (assets / "locales" / f"android.{lang}.json").write_text(json.dumps(android, ensure_ascii=False, indent=1), encoding="utf-8")
    shutil.copy(ROOT / "assets" / "fonts" / "JetBrainsMono-Regular.ttf", assets / "fonts" / "JetBrainsMono-Regular.ttf")

    web = ROOT / "web" / "settings"
    npm = "npm.cmd" if os.name == "nt" else "npm"
    if not (web / "node_modules" / "vite").is_dir():
        run(npm, "ci", cwd=web)
    run(npm, "exec", "--", "vite", "build", "--config", "android/vite.config.ts",
        cwd=web)
    shutil.copy(ROOT / "icons/hicolor/64x64/apps/smalltalkai.png", assets / "settings/smalltalkai.png")

    (ANDROID / "local.properties").write_text(f"sdk.dir={SDK.as_posix()}\n", encoding="utf-8")
    env = dict(os.environ, JAVA_HOME=str(JAVA), ANDROID_HOME=str(SDK))
    gradle = ANDROID / ("gradlew.bat" if os.name == "nt" else "gradlew")
    run(gradle, "assembleRelease", f"-PversionCode={int(time.time() // 60)}", "--console=plain", cwd=ANDROID, env=env)

    apk = ANDROID / "app" / "build" / "outputs" / "apk" / "release" / "app-release.apk"
    out = ROOT / "artifacts" / "android"
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(apk, out / "smalltalkai-android.apk")
    print(f"APK: {out / 'smalltalkai-android.apk'} ({apk.stat().st_size / 1e6:.1f} MB)")


if __name__ == "__main__":
    sys.exit(main())
