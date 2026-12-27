#Requires AutoHotkey v2.0
#SingleInstance Force

#Include ..\lib\Utils.ahk
#Include ..\lib\Logging.ahk
#Include ..\lib\Hotkeys.ahk

global DownCount := 0
global UpCount := 0

Down() {
    global DownCount
    DownCount += 1
}

Up() {
    global UpCount
    UpCount += 1
}

Fail(message, exitCode := 1) {
    SmallTalkAIConsoleError("FAIL: " . message)
    ExitApp(exitCode)
}

logger := ShellLog(A_Temp . "\smalltalkai-hotkeys-manual.log")
capsController := CapsLockTapController(logger)
manager := HotkeyManager(Down, Up, logger, capsController)
manager.Configure("CapsLock+S", true, "preserve_tap")
if !manager.enabled
    Fail("manager should be enabled after Configure()")
cancelManager := HotkeyManager(Down, Up, logger, capsController)
cancelManager.Configure("CapsLock+A", true, "preserve_tap")
toggleManager := HotkeyManager(Down, Up, logger, capsController)
toggleManager.Configure("CapsLock+D", true, "preserve_tap")
helpManager := HotkeyManager(Down, Up, logger, capsController)
helpManager.Configure("CapsLock+H", true, "preserve_tap")
if capsController.count != 4
    Fail("shared CapsLock controller should include the shortcut reminder binding")

for label in ["CapsLock+S", "LCtrl+S", "AltGr+S", "RAlt+S", "LShift+X"] {
    spec := HotkeySpec.Parse(label)
    if !spec.Has("down") || !spec.Has("up")
        Fail("parsed hotkey spec is incomplete for " . label)
}
for label in ["CapsLock", "Ctrl", "Ctrl+Shift"] {
    try {
        HotkeySpec.Parse(label)
        Fail("a normal shortcut accepted modifier-only input: " . label)
    } catch {
        continue
    }
}

manager.Configure("LCtrl+S", true, "preserve_tap")
manager.Configure("LCtrl+S", true, "preserve_tap", false)
if manager.releaseStops
    Fail("toggle recording mode should not stop on physical key release")
manager.Configure("LCtrl+S", true, "preserve_tap", true)
if !manager.releaseStops
    Fail("hold recording mode should stop on physical key release")
manager.SetEnabled(false)
if manager.enabled
    Fail("manager should be disabled after SetEnabled(false)")
manager.SetEnabled(true)
if !manager.enabled
    Fail("manager should be enabled after SetEnabled(true)")
manager.Configure("None", true, "preserve_tap")
if manager.enabled
    Fail("None should leave a hotkey disabled")
if !HotkeySpec.IsNone("disabled") || !HotkeySpec.IsNone("off")
    Fail("disabled aliases should be recognized as None")
manager.Configure("AltGr+S", true, "preserve_tap")
manager.DisableBindings()
cancelManager.DisableBindings()
toggleManager.DisableBindings()
helpManager.DisableBindings()
if capsController.count != 0
    Fail("shared CapsLock controller should unregister all bindings")

; "Always off" must hold without any CapsLock shortcut, and end when it is no longer chosen.
capsController.ApplyBehavior("always_off")
capsController.ApplyBehavior("always_off")
if !capsController.installed || capsController.count != 1
    Fail("always off should watch CapsLock once even without shortcuts")
manager.Configure("CapsLock+S", true, "always_off")
manager.DisableBindings()
if !capsController.installed
    Fail("always off should outlive the last CapsLock shortcut")
capsController.ApplyBehavior("preserve_tap")
if capsController.installed || capsController.capslockBehavior != "preserve_tap"
    Fail("CapsLock should be left alone when it works as normal")

releaseManager := HotkeyManager(Down, Up, logger, capsController)
releaseManager.Configure("CapsLock+F24", true, "preserve_tap")
capsController.HandleCapsDown()
beforeDown := DownCount
beforeUp := UpCount
releaseManager.WaitForKeyRelease()
releaseManager.HandleUp()
if DownCount != beforeDown + 1 || UpCount != beforeUp + 1
    Fail("physical release should end a chord once even when its up hotkey is missing")
capsController.Consume()
capsController.HandleCapsUp()
releaseManager.DisableBindings()

capsController.ConfigureHint("Ctrl+F24", "preserve_tap", "shortcut-expiry-test")
capsController.ShowHint()
hintHwnd := capsController.hintWindow.Hwnd
hintLease := DllCall("GetPropW", "ptr", hintHwnd, "str", "SmallTalkAIShortcutHold", "ptr")
tick := DllCall("GetTickCount64", "uint64")
if hintLease <= tick || hintLease > tick + 600
    Fail("shortcut hint must publish a bounded deadline")
capsController.RefreshHint()
if DllCall("GetPropW", "ptr", hintHwnd, "str", "SmallTalkAIShortcutHold", "ptr")
    Fail("shortcut hint should clear if the key was released without an up callback")
capsController.ConfigureHint("None", "preserve_tap", "")

; A window switch must not replace the hook while it sees a held key.
class TestGuard extends KeyboardHookGuard {
    __New() {
        this.waits := 0
        this.switchedWhileHeld := false
        this.renewTimer := NoTimer
        this.lateTimer := NoTimer
        this.renewed := 0
        this.quiet := 0
    }
    Reinstall() {
        this.renewed += 1
    }
    QuietFor() => this.quiet
}
NoTimer() {
}
; Marked so that AutoHotkey counts it as a real key, which hotkeys and programs ignore.
PressTestKey(up) => DllCall("keybd_event", "UChar", 0x87, "UChar", 0, "UInt", up ? 2 : 0, "UPtr", 0xFFC3D44E)
InstallKeybdHook(true, true)
guard := TestGuard()
PressTestKey(false)
Sleep(50)
if !guard.HookKeyDown()
    Fail("the hook should know about the held test key")
guard.waits := 1000
guard.quiet := 60000
guard.Renew()
if guard.renewed
    Fail("the hook was replaced while a key was held")
guard.ForegroundChanged()
guard.quiet := 500
guard.Renew()
if guard.renewed
    Fail("a window switch ended a shortcut that is still held")
guard.quiet := 4000
guard.Renew()
if guard.renewed != 1
    Fail("a hook that went silent with a key down should be replaced")
PressTestKey(true)
Sleep(50)
guard.waits := 0
guard.Renew()
if guard.renewed != 2
    Fail("the hook should be replaced once no key is down")

; A key pressed together with CapsLock can arrive before the CapsLock callback has run.
class QuickCapsController extends CapsLockTapController {
    IsDown() => true
}
earlyCaps := QuickCapsController(logger)
earlyManager := HotkeyManager(Down, Up, logger, earlyCaps)
earlyManager.Configure("CapsLock+F23", true, "preserve_tap")
beforeDown := DownCount
if !earlyManager.CapsContext()
    Fail("a quick chord should not type its key")
earlyManager.HandleDown()
earlyCaps.HandleCapsDown()
if DownCount != beforeDown + 1 || !earlyCaps.capsConsumed
    Fail("a quick chord should start once and leave CapsLock alone")
earlyManager.HandleUp()
earlyCaps.HandleCapsUp()
earlyManager.DisableBindings()

; The other order: the key first, and CapsLock a moment later.
Critical("Off") ; The hook guard above ran in this thread.
class LateCapsManager extends HotkeyManager {
    held := true
    KeyIsDown() => this.held
    RemoveTypedKey() {
    }
}
for index, wanted in [1, 0, 0] {
    lateCaps := QuickCapsController(logger)
    lateManager := LateCapsManager(Down, Up, logger, lateCaps)
    lateManager.Configure("CapsLock+F23", true, "preserve_tap")
    beforeDown := DownCount
    beforeUp := UpCount
    lateManager.CapsContext("$*F23")
    lateManager.CapsContext("$*F23 up") ; AutoHotkey asks both while the key goes down.
    if index = 3
        Sleep(150) ; Held for a while already, as in a game: not a chord.
    lateCaps.HandleCapsDown()
    if index = 2
        lateManager.held := false ; Fast typing lets go of the first key.
    Sleep(200)
    if DownCount != beforeDown + wanted || UpCount != beforeUp + wanted
        Fail("late CapsLock case " . index . " started " . (DownCount - beforeDown) . " times")
    if lateCaps.capsConsumed != !!wanted
        Fail("late CapsLock case " . index . " left CapsLock wrong")
    lateManager.held := false
    lateManager.CapsContext("$*F23 up")
    if lateManager.pressedAt
        Fail("the key's release was not noticed")
    lateCaps.capsConsumed := true
    lateCaps.HandleCapsUp()
    lateManager.DisableBindings()
}

screenshotNotice := Map(
    "kind", "notice",
    "session_id", 42,
    "text", "Screen context requested",
    "values", Map()
)
if SmallTalkAINoticeEndsSession(screenshotNotice)
    Fail("screen-context progress must preserve the recording session")
terminalNotice := Map(
    "kind", "notice",
    "session_id", 42,
    "text", "No speech detected",
    "values", Map("terminal", "true")
)
if !SmallTalkAINoticeEndsSession(terminalNotice)
    Fail("terminal recording notices must close the recording session")

cycle := "smart_paste,paste_ctrl_shift_v,clipboard"
rules := "exact`tType`tkitty.exe`ncontains`tpaste_ctrl_shift_v`tkitty"
if SmallTalkAIPasteModeForApp(rules, "KITTY.EXE") != "type"
    throw Error("Smart Paste exact application rule did not take priority")
if SmallTalkAIPasteModeForApp(rules, "org.kitty") != "paste_ctrl_shift_v"
    throw Error("Smart Paste substring rule did not match")
if SmallTalkAIPasteModeForApp("", "Kitty.exe") != "paste_ctrl_v"
    throw Error("Smart Paste did not fall back to Ctrl+V after removing its rules")
if SmallTalkAINextDeliveryMode("smart_paste", cycle) != "paste_ctrl_shift_v"
    Fail("delivery cycle should include advanced paste modes")
if SmallTalkAINextDeliveryMode("paste_ctrl_shift_v", cycle) != "clipboard"
    Fail("delivery cycle should preserve configured order")
if SmallTalkAINextDeliveryMode("clipboard", cycle) != "smart_paste"
    Fail("delivery cycle should wrap")
if SmallTalkAINextDeliveryMode("type", cycle) != "smart_paste"
    Fail("delivery cycle should start at the first choice when current mode is outside the cycle")

SmallTalkAIConsoleLine("PASS: hotkey parser and binding smoke")
ExitApp(0)
