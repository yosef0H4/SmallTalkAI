"""Build and stage the native Dawn-enabled ONNX Runtime used by OCR and speech."""
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

# ONNX Runtime v1.32.0.
REVISION = "fab30a46491a40f5e4c968b80e8a59acbbb91b53"
ARCHIVE_HASH = "b5e568e990dd07f9f8a48277baeded007db338156d0f2c6fc1e75de4340b0a68"
ARCHIVE_URL = f"https://github.com/microsoft/onnxruntime/archive/{REVISION}.tar.gz"
ADAPTER_QUERY = "SmallTalkAIWebGpuVisitAdaptersV1"
PATCH = Path(__file__).resolve().with_name("onnxruntime-webgpu-adapters.patch")
# Works around driver faults on phones, so the desktop runtime does not need it.
ANDROID_PATCH = PATCH.with_name("onnxruntime-webgpu-android.patch")


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def prepare_source(work, patch_id, patches=(PATCH,)):
    source = work / f"src-{patch_id}"
    if source.is_dir():
        return source
    archive = work / f"{REVISION}.tar.gz"
    if not archive.is_file() or digest(archive) != ARCHIVE_HASH:
        with tempfile.TemporaryDirectory(dir=work) as temporary:
            download = Path(temporary) / "onnxruntime.tar.gz"
            with urllib.request.urlopen(ARCHIVE_URL, timeout=60) as response, download.open("wb") as out:
                shutil.copyfileobj(response, out)
            if digest(download) != ARCHIVE_HASH:
                raise RuntimeError("The archived ONNX Runtime source does not match the pinned SHA-256")
            download.replace(archive)
    with tempfile.TemporaryDirectory(dir=work) as temporary:
        staging = Path(temporary) / "src"
        staging.mkdir()
        with tarfile.open(archive) as contents:
            for member in contents:
                parent, _, name = member.name.partition("/")
                if parent != f"onnxruntime-{REVISION}":
                    raise RuntimeError(f"Unexpected ONNX Runtime archive entry: {member.name}")
                if name:
                    # Drop the archive's top folder to keep Windows paths short.
                    contents.extract(member.replace(name=name), staging, filter="data")
        # Inside another Git work tree, git apply skips every file and still succeeds.
        subprocess.run(["git", "apply", *map(str, patches)], cwd=staging, check=True,
                       env={**os.environ, "GIT_CEILING_DIRECTORIES": str(staging.resolve().parent)})
        if ADAPTER_QUERY not in (staging / "onnxruntime/core/providers/webgpu/symbols.txt").read_text(encoding="utf-8"):
            raise RuntimeError("The WebGPU adapter patch was not applied")
        staging.rename(source)
    return source


VISUAL_STUDIO_GENERATORS = {"17": "Visual Studio 17 2022", "18": "Visual Studio 18 2026"}


def windows_visual_studio():
    """Return (generator, install path) for a Visual Studio with C++ tools and ATL.

    Dawn's DirectX Shader Compiler includes atlbase.h, so an install without the
    ATL component fails only after a long build. Pick one that has it up front.
    """
    vswhere = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / \
        "Microsoft Visual Studio/Installer/vswhere.exe"
    if not vswhere.is_file():
        raise RuntimeError("vswhere.exe was not found; install Visual Studio C++ Build Tools")
    installs = json.loads(subprocess.check_output([
        str(vswhere), "-all", "-products", "*", "-format", "json", "-utf8",
        "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "Microsoft.VisualStudio.Component.VC.ATL",
    ], text=True, encoding="utf-8"))
    # Prefer 2022 so an existing build directory keeps its CMake generator.
    for major in ("17", "18"):
        for install in installs:
            if install.get("installationVersion", "").split(".")[0] == major:
                return VISUAL_STUDIO_GENERATORS[major], install["installationPath"]
    raise RuntimeError(
        "Building Dawn needs Visual Studio 2022 or 2026 with the C++ ATL component. Add it with:\n"
        '  "%ProgramFiles(x86)%\\Microsoft Visual Studio\\Installer\\setup.exe" modify '
        '--installPath "<Visual Studio path>" --add Microsoft.VisualStudio.Component.VC.ATL --passive\n'
        "or pass --library with an already built, patched onnxruntime.dll.")


def physical_memory_gib():
    """Installed RAM in GiB on Windows and Linux; None when it cannot be read."""
    try:
        if os.name == "nt":
            class MemoryStatus(ctypes.Structure):
                _fields_ = [("length", ctypes.c_ulong), ("load", ctypes.c_ulong),
                            ("total", ctypes.c_ulonglong), ("avail", ctypes.c_ulonglong),
                            ("total_page", ctypes.c_ulonglong), ("avail_page", ctypes.c_ulonglong),
                            ("total_virtual", ctypes.c_ulonglong), ("avail_virtual", ctypes.c_ulonglong),
                            ("avail_extended", ctypes.c_ulonglong)]
            status = MemoryStatus(length=ctypes.sizeof(MemoryStatus))
            ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status))
            return status.total / 2**30
        return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30
    except (AttributeError, OSError, ValueError):
        return None


def default_jobs():
    """Parallel compiles that fit this machine: two spare cores, ~2.5 GiB of RAM per compiler."""
    cores = os.cpu_count() or 2
    memory = physical_memory_gib()
    limit = int(memory // 2.5) if memory else cores
    return max(2, min(cores - 2, limit, 16))


def file_signature(path):
    status = path.stat()
    return {"size": status.st_size, "mtime_ns": status.st_mtime_ns}


def build_runtime(work, jobs, rebuild=False):
    patch_id = digest(PATCH)[:16]
    source = prepare_source(work, patch_id)
    windows = os.name == "nt"
    generator, instance = windows_visual_studio() if windows else ("Ninja", None)
    # A CMake build tree cannot switch generators, so keep one tree per generator.
    suffix = "" if generator in ("Ninja", VISUAL_STUDIO_GENERATORS["17"]) else "-vs18"
    build = work / f"build-{patch_id}{suffix}"
    backend = "D3D12" if windows else "VULKAN"
    cmake_defines = ["onnxruntime_BUILD_UNIT_TESTS=OFF", "CMAKE_INTERPROCEDURAL_OPTIMIZATION=OFF",
                     f"onnxruntime_ENABLE_DAWN_BACKEND_{backend}=ON"]
    environment = dict(os.environ)
    if windows:
        cmake_defines.append(f"CMAKE_GENERATOR_INSTANCE={Path(instance).as_posix()}")
        # Dawn shallow-clones DirectXShaderCompiler deep inside the build tree. Without
        # long paths Git silently skips files past MAX_PATH and configure fails later.
        count = int(environment.get("GIT_CONFIG_COUNT", "0"))
        environment.update({"GIT_CONFIG_COUNT": str(count + 1),
                            f"GIT_CONFIG_KEY_{count}": "core.longpaths",
                            f"GIT_CONFIG_VALUE_{count}": "true"})
        # Strawberry Perl's patch on Windows CI rejects part of ORT's ONNX patch.
        git_core = Path(subprocess.check_output(["git", "--exec-path"], text=True).strip())
        patch = git_core.parents[2] / "usr/bin/patch.exe"
        if not patch.is_file():
            raise RuntimeError("Git for Windows with usr/bin/patch.exe is required to build Dawn")
        cmake_defines.append(f"Patch_EXECUTABLE:FILEPATH={patch.as_posix()}")
    release = build / "Release"
    library = release / "Release/onnxruntime.dll" if windows else release / "libonnxruntime.so.1"
    # Skip configure and compile when nothing that affects the library has changed. The stamp is
    # written only after a successful build, so an interrupted build is resumed by the generator
    # (MSBuild/Ninja only recompile what that run left unfinished).
    stamp = work / f"{build.name}.stamp.json"
    inputs = {"revision": REVISION, "patch": patch_id, "generator": generator,
              "instance": instance, "defines": cmake_defines, "telemetry": False}
    if not rebuild and library.is_file() and stamp.is_file():
        try:
            if json.loads(stamp.read_text(encoding="utf-8")) == {**inputs, "library": file_signature(library)}:
                print(f"Dawn runtime is up to date: {library}", flush=True)
                return library
        except ValueError:
            pass
    stamp.unlink(missing_ok=True)
    subprocess.run([
        sys.executable, str(source / "tools/ci_build/build.py"),
        "--build_dir", str(build), "--config", "Release", "--cmake_generator", generator,
        "--parallel", str(jobs), "--target", "onnxruntime", "--build_shared_lib",
        "--use_webgpu", "--no_telemetry", "--skip_tests", "--skip_submodule_sync",
        "--cmake_extra_defines", *cmake_defines,
    ], cwd=source, env=environment, check=True)
    if not library.is_file():
        raise RuntimeError(f"The ONNX Runtime build finished without producing {library}")
    stamp.write_text(json.dumps({**inputs, "library": file_signature(library)}), encoding="utf-8")
    return library


def android_ndk():
    """Return (SDK, newest installed NDK)."""
    sdk = Path(os.environ.get("ANDROID_HOME") or Path(os.environ.get("LOCALAPPDATA", Path.home())) / "Android/Sdk")
    versions = sorted((sdk / "ndk").iterdir(), key=lambda path: [int(part) for part in path.name.split(".") if part.isdigit()])
    return sdk, versions[-1]


def build_android_runtime(work, jobs):
    """The same source and patch as on the desktop, for 64-bit ARM phones. Dawn uses Vulkan there."""
    patch_id = f"android-{digest(PATCH)[:8]}{digest(ANDROID_PATCH)[:8]}"
    source = prepare_source(work, patch_id, (PATCH, ANDROID_PATCH))
    build = work / f"build-{patch_id}"
    sdk, ndk = android_ndk()
    environment = dict(os.environ)
    defines = ["onnxruntime_BUILD_UNIT_TESTS=OFF", "onnxruntime_ENABLE_DAWN_BACKEND_VULKAN=ON"]
    if os.name == "nt":
        # Git skips long paths silently, and only Git's own patch.exe applies ORT's patches.
        count = int(environment.get("GIT_CONFIG_COUNT", "0"))
        environment.update({"GIT_CONFIG_COUNT": str(count + 1), f"GIT_CONFIG_KEY_{count}": "core.longpaths",
                            f"GIT_CONFIG_VALUE_{count}": "true"})
        git_core = Path(subprocess.check_output(["git", "--exec-path"], text=True).strip())
        defines.append(f"Patch_EXECUTABLE:FILEPATH={(git_core.parents[2] / 'usr/bin/patch.exe').as_posix()}")
    subprocess.run([
        sys.executable, str(source / "tools/ci_build/build.py"),
        "--build_dir", str(build), "--config", "Release", "--cmake_generator", "Ninja",
        "--android", "--android_sdk_path", str(sdk), "--android_ndk_path", str(ndk),
        "--android_abi", "arm64-v8a", "--android_api", "29",
        "--parallel", str(jobs), "--target", "onnxruntime", "--build_shared_lib",
        "--use_webgpu", "--no_telemetry", "--skip_tests", "--skip_submodule_sync",
        "--cmake_extra_defines", *defines,
    ], cwd=source, env=environment, check=True)
    library = build / "Release/libonnxruntime.so"
    if not library.is_file():
        raise RuntimeError(f"The ONNX Runtime build finished without producing {library}")
    return library


def stage_runtime(bundle, library):
    if not library.is_file():
        raise RuntimeError(f"Missing built Dawn runtime: {library}")
    library_dir = bundle / "lib"
    if os.name == "nt":
        # ORT's D3D12 provider and the staged runtime use the pinned DXCompiler build.
        if not (library_dir / "dxcompiler.dll").is_file():
            raise RuntimeError(f"{library_dir} must already contain the pinned dxcompiler.dll "
                               "(run 'smalltalkai-ctl assets stage-bundled' first)")
        with os.add_dll_directory(str(library_dir)):
            runtime = ctypes.WinDLL(str(library))
            getattr(runtime, ADAPTER_QUERY)
            del runtime
        destination = library_dir / "onnxruntime.dll"
    else:
        symbols = subprocess.check_output(["nm", "-D", "--defined-only", library], text=True)
        dynamic = subprocess.check_output(["readelf", "-d", library], text=True)
        if not any(line.split()[-1].split("@", 1)[0] == ADAPTER_QUERY
                   for line in symbols.splitlines() if line.strip()) or "[libonnxruntime.so.1]" not in dynamic:
            raise RuntimeError("The ONNX Runtime library is missing the Dawn export or expected SONAME")
        destination = library_dir / "libonnxruntime.so"
    shutil.copy2(library, destination)
    (bundle / ".verified").write_text(f"source:onnxruntime:{REVISION}", encoding="ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--android", action="store_true",
                        help="Build libonnxruntime.so for Android phones and print its path; no bundle is staged")
    parser.add_argument("--library", type=Path, help="Reuse an already built, patched library")
    parser.add_argument("--jobs", type=int, default=default_jobs(),
                        help="Parallel compiles (default: sized from CPU cores and RAM)")
    parser.add_argument("--rebuild", action="store_true",
                        help="Run the build even if the inputs are unchanged (e.g. after a compiler update)")
    args = parser.parse_args()
    if not args.android and not args.bundle:
        parser.error("--bundle is required")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if args.android:
        print(build_android_runtime(work, args.jobs))
        return
    library = args.library.resolve() if args.library else build_runtime(work, args.jobs, args.rebuild)
    stage_runtime(args.bundle.resolve(), library)


if __name__ == "__main__":
    main()
