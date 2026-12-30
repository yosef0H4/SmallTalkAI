"""Build the SmallTalkAI Android dictation APK.

Usage: python android/build-apk.py [--quick | --check]
Fetches the CrispASR Android runtime (same release as the desktop catalog),
builds the shared Rust code with cargo-ndk, copies the desktop's strings,
then runs Gradle. Output: artifacts/android/smalltalkai-android.apk
Use --quick while trying things out: a larger app that builds in a fraction of the time.
"""

import argparse
import contextlib
import hashlib
import json
import os
import re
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


@contextlib.contextmanager
def fresh_if_moved(build: Path):
    """CMake refuses a build folder that was made at another place, as after moving the project. The old one is
    kept until the new one works."""
    cache, old = build / "CMakeCache.txt", build.with_name(build.name + "-moved")
    made = re.search(r"^CMAKE_CACHEFILE_DIR:INTERNAL=(.*)$", cache.read_text(encoding="utf-8"), re.M) if cache.is_file() else None
    if not made or (os.path.exists(made[1]) and os.path.samefile(made[1], build)):
        yield
        return
    print(f"{build} was made in {made[1]}: building it again")
    shutil.rmtree(old, ignore_errors=True)
    build.rename(old)
    try:
        yield
    except BaseException:
        shutil.rmtree(build, ignore_errors=True)
        old.rename(build)
        raise
    shutil.rmtree(old)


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
    with fresh_if_moved(build):
        run("cmake", "-S", source, "-B", build, "-G", "Ninja", f"-DCMAKE_TOOLCHAIN_FILE={(ndk() / 'build/cmake/android.toolchain.cmake').as_posix()}",
            "-DANDROID_ABI=arm64-v8a", "-DANDROID_PLATFORM=android-26", "-DCMAKE_BUILD_TYPE=Release", "-DBUILD_SHARED_LIBS=ON",
            "-DSHERPA_ONNX_ENABLE_C_API=ON", "-DSHERPA_ONNX_ENABLE_JNI=OFF", "-DSHERPA_ONNX_ENABLE_BINARY=OFF",
            "-DSHERPA_ONNX_ENABLE_PORTAUDIO=OFF", "-DSHERPA_ONNX_ENABLE_WEBSOCKET=OFF", "-DSHERPA_ONNX_ENABLE_SPEAKER_DIARIZATION=OFF",
            "-DBUILD_ESPEAK_NG_EXE=OFF", "-DBUILD_ESPEAK_NG_TESTS=OFF", "-DBUILD_PIPER_PHONMIZE_EXE=OFF", "-DBUILD_PIPER_PHONMIZE_TESTS=OFF", env=env)
        run("cmake", "--build", build, "--parallel", os.environ.get("CARGO_BUILD_JOBS", "6"), "--target", "sherpa-onnx-c-api", env=env)
    run(strip, "--strip-unneeded", "-o", jni / "libonnxruntime.so", runtime)
    run(strip, "--strip-unneeded", "-o", jni / "libsherpa-onnx-c-api.so", build / "lib/libsherpa-onnx-c-api.so")


def package_workers(abi: str, env: dict, strip: Path, jni: Path, cache: Path, quick: bool) -> None:
    """The shared library, and the desktop's speech and OCR workers with their runtime.
    Android installs only lib*.so, so the workers carry that name."""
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
    env = dict(env, CARGO_TARGET_DIR=str(target),
               CARGO_PROFILE_RELEASE_LTO="fat", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1", CARGO_PROFILE_RELEASE_PANIC="abort")
    if quick:
        # Joining and optimizing the whole program again takes minutes for any edit.
        env.update(CARGO_PROFILE_RELEASE_LTO="off", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16", CARGO_PROFILE_RELEASE_INCREMENTAL="true")
    for name in {triple, "aarch64-linux-android"}:
        name = name.replace("-", "_")
        env[f"CXXSTDLIB_{name}"] = "c++_static"
        env[f"CARGO_TARGET_{name.upper()}_RUSTFLAGS"] = "-C link-arg=-lc++abi"
    run("cargo", "ndk", "-t", abi, "-P", "29", "build", "--release", "--locked", "-p", "smalltalkai-tts", "-p", "smalltalkai-ocr", cwd=ROOT, env=env)
    for name in ("smalltalkai-tts", "smalltalkai-ocr"):
        run(strip, "--strip-all", "-o", jni / f"lib{name}.so", target / triple / "release" / name)
    triple = "aarch64-linux-android"
    # The engines are C++ libraries of their own, so this one can be built small: a third less to download.
    # But not our own code: Earlybird is in it, which is five times as slow when built small. The last
    # crate decides how all of it is put together, and only that step makes vector instructions.
    target = cache / "small"
    env.update(CARGO_TARGET_DIR=str(target), CARGO_PROFILE_RELEASE_OPT_LEVEL="s")
    run("cargo", "ndk", "-t", "arm64-v8a", "-P", "29", "build", "--release", "--locked", "-p", "smalltalkai-android",
        "--config", "profile.release.package.smalltalkai.opt-level=3",
        "--config", "profile.release.package.smalltalkai-android.opt-level=3", cwd=ROOT, env=env)
    library = target / triple / "release/libsmalltalkai_android.so"
    check_sums(strip.with_name(strip.name.replace("strip", "objdump")), library)
    run(strip, "--strip-unneeded", "-o", jni / "libsmalltalkai_android.so", library)


def check_sums(objdump: Path, library: Path) -> None:
    """Without vector instructions Earlybird still works, but far too slowly for live text."""
    names = subprocess.check_output([str(objdump.with_name(objdump.name.replace("objdump", "nm"))), str(library)], text=True)
    names = [line.split()[-1] for line in names.splitlines() if re.search(r"5infer4sums(6attend|15multiply_packed|16multiply_exactly|4silu)5newer$", line)]
    if len(names) != 4:
        sys.exit(f"Earlybird's sums are not in {library}: {names}")
    for name in names:
        code = subprocess.check_output([str(objdump), "-d", f"--disassemble-symbols={name}", str(library)], text=True)
        if len(re.findall(r"\bfml[as]\s+v\d+\.4s", code)) < 2:
            sys.exit(f"{name} has no vector instructions, so Earlybird would be slow on phones")


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")


def check_strings(lang: str, texts: dict) -> None:
    """The shared strings change with the desktop. A missing one would show its name in the app."""
    code = "\n".join(path.read_text(encoding="utf-8") for path in (ANDROID / "app/src/main/java").rglob("*.kt"))
    used = set(re.findall(r'\b(?:t|say)\((?:if \([^"\n]*\) )?"([a-z]+\.[\w.]+)"', code)) | set(re.findall(r'"((?:ui|module|setup|assets|api|menu)\.[\w.]+)"', code))
    missing = sorted(used - texts.keys())
    if missing:
        sys.exit(f"Missing in the {lang} strings: {', '.join(missing)}")


def copy_assets() -> None:
    """What the keyboard and the reader need. Settings has everything else inside its library."""
    assets = ANDROID / "app/src/main/assets"
    shutil.rmtree(assets, ignore_errors=True)  # Nothing here is a source.
    (assets / "locales").mkdir(parents=True)
    locales = ROOT / "assets/locales"
    for lang in ("en", "ar"):
        settings = read_json(locales / f"{lang}.json")
        desktop = read_json(locales / f"desktop.{lang}.json")
        android = read_json(ANDROID / f"app/src/main/locales/android.{lang}.json")
        for key in ("reader.save_audio", "reader.share_audio", "reader.making_audio", "reader.cancel_audio", "reading.failed", "assets.cancelled",
                    "win.say", "say.text", "say.failed", "say.speak", "say.save_phrase", "win.sentence_change", "win.remove"):
            android.setdefault(key, settings[key])
        write_json(assets / f"locales/desktop.{lang}.json", desktop)
        write_json(assets / f"locales/android.{lang}.json", android)
        check_strings(lang, {**desktop, **android})
    shutil.copy(ROOT / "assets/language/lid.176.ftz", assets / "lid.176.ftz")
    # What "Test" transcribes, 16 kHz mono like a recording.
    shutil.copy(ROOT / "fixtures/parakeet-smoke.wav", assets / "sample.wav")
    shutil.copy(ROOT / "icons/hicolor/256x256/apps/smalltalkai.png", ANDROID / "app/src/main/res/drawable/smalltalkai.png")


def rune_sources() -> Path:
    """The Kotlin half of the window toolkit, in the copy that Cargo downloaded for its Rust half."""
    found = subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT)
    rune = next(package for package in json.loads(found)["packages"] if package["name"] == "rune")
    copy = ANDROID / ".cache/rune"  # Kotlin compiles incrementally only on its own drive.
    shutil.copytree(Path(rune["manifest_path"]).parent / "android/src/main/java", copy, dirs_exist_ok=True)
    return copy


def gradle(*tasks: str) -> None:
    (ANDROID / "local.properties").write_text(f"sdk.dir={SDK.as_posix()}\n", encoding="utf-8")
    env = dict(os.environ, JAVA_HOME=str(JAVA), ANDROID_HOME=str(SDK))
    program = ANDROID / ("gradlew.bat" if os.name == "nt" else "gradlew")
    run(program, *tasks, f"-PruneSources={rune_sources().as_posix()}", "--console=plain", cwd=ANDROID, env=env)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    engines = ANDROID / ".cache"
    parser.add_argument("--vulkan-build", type=Path, default=engines / "vulkan-arm64",
                        help="Path to a CrispASR Android Vulkan CMake build")
    parser.add_argument("--parakeet-build", type=Path, default=engines / "parakeet-arm64",
                        help="Path to a Parakeet Android CMake build")
    parser.add_argument("--quick", action="store_true", help="For trying things out, not for sharing: skips the slow size and speed optimizations")
    parser.add_argument("--processor-only", action="store_true",
                        help="Download a CrispASR release without GPU support instead of using --vulkan-build")
    parser.add_argument("--dawn", type=Path, help="libonnxruntime.so from scripts/build-dawn-runtime.py --android: "
                        "read aloud and image text can then use the GPU")
    parser.add_argument("--worker-abi", default="arm64-v8a", choices=("arm64-v8a", "x86_64"),
                        help="x86_64 only for the emulator, whose ARM translation cannot run ONNX Runtime")
    parser.add_argument("--check", action="store_true", help="Build no app: only compile its Rust and Kotlin and run the keyboard's tests")
    args = parser.parse_args()
    if args.check:
        if not SDK.is_dir() or not JAVA.is_dir():
            print("skipped: no Android SDK or Java here")
            return
        # The shared Rust code too: some of it is left out on phones, which only shows when it is compiled for one.
        if shutil.which("cargo-ndk") and (SDK / "ndk").is_dir():
            env = dict(os.environ, ANDROID_NDK_HOME=str(ndk()), CARGO_TARGET_DIR=str(ANDROID / ".cache" / "small"),
                       CARGO_PROFILE_RELEASE_OPT_LEVEL="s")
            run("cargo", "ndk", "-t", "arm64-v8a", "-P", "29", "check", "--release", "--locked", "-p", "smalltalkai-android", cwd=ROOT, env=env)
        else:
            print("skipped the Rust code: no NDK or cargo-ndk here")
        copy_assets()
        gradle(":app:compileReleaseKotlin", ":keyboard:testDebugUnitTest", "--max-workers=2", "--priority=low")
        return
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
    if not args.processor_only:
        libraries["libggml-vulkan.so"] = "ggml/src/ggml-vulkan"
        sources = {name: args.vulkan_build / folder / name for name, folder in libraries.items()}
        for source in sources.values():
            if not source.is_file():
                parser.error(f"Missing Vulkan runtime library: {source}. Run android/build-engines.sh first.")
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
        if not args.processor_only and source.is_file():
            run(strip, "--strip-unneeded", "-o", jni / name, source)
        else:
            print(f"without {name}: speech on the processor is slower on newer phones")
    # The usual model for subtitles needs Parakeet, so there is no app without it.
    native = args.parakeet_build / "libparakeet.so"
    if not native.is_file():
        parser.error(f"Missing Android Parakeet library: {native}. Run android/build-engines.sh first.")
    run(strip, "--strip-unneeded", "-o", jni / native.name, native)
    for feature in ("dotprod", "i8mm"):
        name = f"libparakeet-{feature}.so"
        source = cache / f"parakeet-{feature}-arm64/libparakeet.so"
        (jni / name).unlink(missing_ok=True)
        if source.is_file():
            run(strip, "--strip-unneeded", "-o", jni / name, source)
        else:
            print(f"without {name}: subtitles are slower on newer phones")
    omp = next((tools / "lib").rglob("linux/aarch64/libomp.so"))
    run(strip, "--strip-unneeded", "-o", jni / "libomp.so", omp)

    env = dict(os.environ, ANDROID_NDK_HOME=str(ndk()))
    package_workers(args.worker_abi, env, strip, jni, cache, args.quick)
    if args.dawn:
        package_dawn(args.dawn.resolve(), strip, jni, cache)

    copy_assets()
    gradle("assembleRelease", f"-PversionCode={int(time.time() // 60)}")

    apk = ANDROID / "app" / "build" / "outputs" / "apk" / "release" / "app-release.apk"
    out = ROOT / "artifacts" / "android"
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(apk, out / "smalltalkai-android.apk")
    run(sys.executable, ROOT / "scripts/prune-target.py")
    print(f"APK: {out / 'smalltalkai-android.apk'} ({apk.stat().st_size / 1e6:.1f} MB)")


if __name__ == "__main__":
    sys.exit(main())
