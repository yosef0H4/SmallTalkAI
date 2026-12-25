@echo off
setlocal
cd /d "%~dp0\.."

call python scripts\check.py --commit || exit /b 1

echo INFO: running AutoHotkey validation and runtime smoke
call scripts\test-ahk-full.cmd || exit /b 1

echo PASS: full SmallTalkAI validation suite
exit /b 0
