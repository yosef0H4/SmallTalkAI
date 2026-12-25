"""Delete old versions of this project's own crates from the Cargo target folders.

Usage: python scripts/prune-target.py [--dry-run] [--keep 2] [target folder ...]

Cargo stores a build under a new hash whenever a dependency, feature or flag
changes, and never deletes the old one. This keeps the newest builds of each
kind, so the next build is still incremental. Downloaded crates are left alone.
Without folders it prunes target/ and the Android ones.
"""

import argparse
import json
import re
import shutil
import sys
import time
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULTS = ("target", "android/.cache/workers", "android/.cache/small")
# A build that is still running must not lose its files.
RECENT = 15 * 60


def own_crates() -> set[str]:
    names = set()
    for manifest in ROOT.rglob("Cargo.toml"):
        parts = manifest.relative_to(ROOT).parts
        if {"target", ".cache", ".claude", "vendor", "artifacts", "tmp", "external"} & set(parts):
            continue
        match = re.search(r'^\[package\][^\[]*?^name\s*=\s*"([^"]+)"', manifest.read_text(encoding="utf-8"), re.M | re.S)
        if match:
            names.add(match[1])
    return names


def size(path: Path) -> int:
    return sum(f.stat().st_size for f in path.rglob("*") if f.is_file())


def newest(path: Path) -> float:
    return max((f.stat().st_mtime for f in path.rglob("*") if f.is_file()), default=path.stat().st_mtime)


def kind(unit: Path) -> tuple | None:
    """What a build is for. Two builds of the same kind are two versions of the same thing."""
    for record in (unit / "fingerprint").glob("*.json"):
        try:
            data = json.loads(record.read_text(encoding="utf-8"))
        except ValueError:
            continue
        return record.stem, data.get("features"), data.get("profile"), data.get("compile_kind")
    return None


def stale(folder: Path, crates: set[str], keep: int):
    """`folder` is one profile, such as target/debug."""
    groups = defaultdict(list)
    for crate in crates:
        for unit in (folder / "build" / crate).glob("*"):
            what = kind(unit)
            if what:
                groups[crate, what].append(unit)
    # Named crate_name-hash, or build_script_build-hash.
    names = {crate.replace("-", "_") for crate in crates}
    for unit in (folder / "incremental").glob("*-*"):
        name = unit.name.rsplit("-", 1)[0]
        # Several kinds share a name here (library, tests, features), so more are kept.
        groups["incremental", name if name in names else "other " + name].append(unit)
    now = time.time()
    for (group, _), units in groups.items():
        limit = keep * 4 if group == "incremental" else keep
        if len(units) <= limit:
            continue
        dated = sorted(((newest(unit), unit) for unit in units), reverse=True)
        yield from (unit for when, unit in dated[limit:] if now - when > RECENT)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("targets", nargs="*", type=Path)
    parser.add_argument("--keep", type=int, default=2, help="versions to keep of each kind (default 2)")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    if args.keep < 1:
        parser.error("--keep must be at least 1")
    crates = own_crates()
    for target in args.targets or [ROOT / name for name in DEFAULTS]:
        # Only touch folders that Cargo made.
        if not (target / "CACHEDIR.TAG").is_file():
            if args.targets:
                sys.exit(f"Not a Cargo target folder: {target}")
            continue
        freed = count = 0
        profiles = {path.parent for path in [*target.glob("*/build"), *target.glob("*/*/build")] if path.parent.name != "build"}
        for profile in sorted(profiles):
            for unit in list(stale(profile, crates, args.keep)):
                freed += size(unit)
                count += 1
                if not args.dry_run:
                    shutil.rmtree(unit, ignore_errors=True)
        verb = "would free" if args.dry_run else "freed"
        print(f"{target}: {verb} {freed / 1e9:.1f} GB in {count} old builds; {size(target) / 1e9:.1f} GB now")


if __name__ == "__main__":
    main()
