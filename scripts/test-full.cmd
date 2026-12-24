@echo off
setlocal
cd /d "%~dp0\.."

echo INFO: running Rust tests
cargo test --workspace --all-targets || exit /b 1

cargo build -p smalltalkai -p smalltalkai-settings --bin smalltalkai-settings --bin smalltalkai-capture --bin smalltalkai-ctl || exit /b 1
call python scripts\test-settings-selection-api.py || exit /b 1

echo INFO: running Settings cleanup end-to-end test
call python scripts\test-cleanup-settings-e2e.py || exit /b 1

echo INFO: running static architecture checks
call python scripts\verify-static.py || exit /b 1
call python scripts\test-windows-package-source.py || exit /b 1
call python tools\ipc-poc\test_poc.py || exit /b 1

echo INFO: running AutoHotkey validation and runtime smoke
call scripts\test-ahk-full.cmd || exit /b 1

echo PASS: full SmallTalkAI validation suite
exit /b 0
