#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build -p smalltalkai -p smalltalkai-settings --bin smalltalkai-settings --bin smalltalkai-ctl
python scripts/test-settings-selection-api.py
python scripts/test-cleanup-settings-e2e.py
python scripts/verify-static.py
python tools/ipc-poc/test_poc.py
python scripts/test-linux-static.py
python scripts/test-linux-package-source.py
