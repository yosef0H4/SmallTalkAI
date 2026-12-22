#!/usr/bin/env python3
"""Build and open the Tauri memory showcase from the checkout."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    root = Path(__file__).resolve().parent
    checkout = next(
        (parent for parent in root.parents if (parent / "src/infer/parakeet_native.rs").is_file()),
        root,
    )
    target = (root / os.environ.get("CARGO_TARGET_DIR", checkout / "target")).resolve()
    environment = {**os.environ, "CARGO_TARGET_DIR": str(target)}
    if os.name == "nt":
        rustup = Path.home() / ".cargo" / "bin" / "rustup.exe"
        if rustup.is_file():
            tool = subprocess.run([rustup, "which", "cargo"], capture_output=True, text=True)
            if tool.returncode == 0:
                tool_dir = str(Path(tool.stdout.strip()).parent)
                environment["PATH"] = tool_dir + os.pathsep + environment.get("PATH", "")
    cargo = shutil.which("cargo", path=environment.get("PATH"))
    if not cargo:
        parser.error("Cargo is required to build the app")
    build = subprocess.run(
        [cargo, "build", "--release", "--bins", "--locked"], cwd=root, env=environment
    )
    if build.returncode:
        return build.returncode
    suffix = ".exe" if os.name == "nt" else ""
    return subprocess.call(
        [target / "release" / f"memdemo-ui{suffix}"], cwd=root, env=environment
    )


if __name__ == "__main__":
    raise SystemExit(main())
