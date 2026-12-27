; Some programs, among them many built with Tauri, register for raw keyboard input. While one
; has the focus, Windows stops calling every keyboard hook until a hook is installed again.
; Installing ours again after each window switch keeps the shortcuts working there, and costs
; nothing between switches.
; A new hook believes that every key is up. While a shortcut is held, that would end the recording
; and type the repeats of its key, so the hook is only replaced between key presses.
class KeyboardHookGuard {
    __New() {
        this.waits := 0
        this.switchedWhileHeld := false
        this.renewTimer := ObjBindMethod(this, "Renew")
        this.lateTimer := ObjBindMethod(this, "Renew")
        this.callback := CallbackCreate(ObjBindMethod(this, "ForegroundChanged"), , 7)
        ; EVENT_SYSTEM_FOREGROUND, delivered to this thread's message loop.
        this.watch := DllCall("user32\SetWinEventHook", "UInt", 3, "UInt", 3, "Ptr", 0, "Ptr", this.callback, "UInt", 0, "UInt", 0, "UInt", 0, "Ptr")
    }

    ForegroundChanged(*) {
        if this.HookKeyDown()
            this.switchedWhileHeld := true
        SetTimer(this.renewTimer, -30)
        ; A program can show its window first and register for input afterwards.
        SetTimer(this.lateTimer, -1500)
    }

    Renew() {
        ; Nothing may be pressed between this check and the new hook.
        Critical()
        if this.MustWait() {
            this.waits += 1
            SetTimer(this.renewTimer, -200)
            return
        }
        this.waits := 0
        this.switchedWhileHeld := false
        this.Reinstall()
    }

    MustWait() {
        if this.HookKeyDown()
            ; A held key repeats, so the hook keeps hearing it. Silence after a switch means that the
            ; new window silenced the hook, which then never sees the key come up.
            return !(this.switchedWhileHeld && this.QuietFor() > 3000)
        ; The hook missed this key, so it is not part of a shortcut. Do not wait for it forever.
        return this.waits < 50 && this.WindowsKeyDown()
    }

    Reinstall() => InstallKeybdHook(true, true)

    QuietFor() => A_TimeIdleKeyboard

    ; Only the hook knows about keys that it hides from Windows, such as those of a shortcut.
    HookKeyDown() {
        Loop 247 { ; Every key code after the mouse buttons.
            if GetKeyState(Format("vk{:02X}", A_Index + 7), "P")
                return true
        }
        return false
    }

    WindowsKeyDown() {
        Loop 247 {
            if DllCall("user32\GetAsyncKeyState", "Int", A_Index + 7, "Short") & 0x8000
                return true
        }
        return false
    }
}

class HotkeySpec {
    static IsNone(label) {
        value := StrLower(Trim(label))
        return value = "none" || value = "disabled" || value = "off"
    }

    static Parse(label) {
        parts := StrSplit(label, "+")
        if parts.Length < 2
            throw Error("A dictation hotkey needs at least one modifier or CapsLock plus one final key.")
        finalKey := Trim(parts.Pop())
        if finalKey = ""
            throw Error("The final hotkey key is empty.")
        if this.NormalizeModifier(finalKey) != ""
            throw Error("An app shortcut requires a non-modifier key.")
        required := Map()
        for part in parts {
            normalized := this.NormalizeModifier(Trim(part))
            if normalized = ""
                throw Error("Unsupported hotkey modifier: " . part)
            required[normalized] := true
        }
        displayParts := Array()
        for modifier in ["LCtrl", "RCtrl", "Ctrl", "LAlt", "RAlt", "AltGr", "Alt", "LShift", "RShift", "Shift", "LWin", "RWin", "Win", "CapsLock"] {
            if required.Has(modifier)
                displayParts.Push(modifier)
        }
        displayParts.Push(StrUpper(finalKey))
        display := ""
        for index, part in displayParts
            display .= (index > 1 ? "+" : "") . part

        usesCapsLock := required.Has("CapsLock")
        symbols := ""
        for modifier in ["LCtrl", "RCtrl", "Ctrl", "LAlt", "RAlt", "AltGr", "Alt", "LShift", "RShift", "Shift", "LWin", "RWin", "Win"] {
            if required.Has(modifier)
                symbols .= this.ModifierSymbol(modifier)
        }
        down := "$*" . symbols . finalKey
        up := down . " up"
        return Map("label", display, "down", down, "up", up, "required", required, "uses_capslock", usesCapsLock, "key", finalKey)
    }

    static NormalizeModifier(value) {
        lower := StrLower(value)
        switch lower {
            case "ctrl", "control": return "Ctrl"
            case "lctrl", "leftctrl", "leftcontrol": return "LCtrl"
            case "rctrl", "rightctrl", "rightcontrol": return "RCtrl"
            case "alt": return "Alt"
            case "lalt", "leftalt": return "LAlt"
            case "ralt", "rightalt": return "RAlt"
            case "altgr": return "AltGr"
            case "shift": return "Shift"
            case "lshift", "leftshift": return "LShift"
            case "rshift", "rightshift": return "RShift"
            case "win", "windows": return "Win"
            case "lwin", "leftwin": return "LWin"
            case "rwin", "rightwin": return "RWin"
            case "capslock", "caps": return "CapsLock"
        }
        return ""
    }

    static ModifierSymbol(modifier) {
        switch modifier {
            case "Ctrl": return "^"
            case "LCtrl": return "<^"
            case "RCtrl": return ">^"
            case "Alt": return "!"
            case "LAlt": return "<!"
            case "RAlt": return ">!"
            case "AltGr": return "<^>!"
            case "Shift": return "+"
            case "LShift": return "<+"
            case "RShift": return ">+"
            case "Win": return "#"
            case "LWin": return "<#"
            case "RWin": return ">#"
        }
        return ""
    }

    static RequiredModifiersDown(spec, capsDown) {
        for modifier, _ in spec["required"] {
            if !(modifier = "CapsLock" ? capsDown : this.ModifierIsDown(modifier))
                return false
        }
        return true
    }

    static ModifierIsDown(modifier) {
        switch modifier {
            case "Ctrl": return GetKeyState("LCtrl", "P") || GetKeyState("RCtrl", "P")
            case "LCtrl": return GetKeyState("LCtrl", "P")
            case "RCtrl": return GetKeyState("RCtrl", "P")
            case "Alt": return GetKeyState("LAlt", "P") || GetKeyState("RAlt", "P")
            case "LAlt": return GetKeyState("LAlt", "P")
            case "RAlt", "AltGr": return GetKeyState("RAlt", "P")
            case "Shift": return GetKeyState("LShift", "P") || GetKeyState("RShift", "P")
            case "LShift": return GetKeyState("LShift", "P")
            case "RShift": return GetKeyState("RShift", "P")
            case "Win": return GetKeyState("LWin", "P") || GetKeyState("RWin", "P")
            case "LWin": return GetKeyState("LWin", "P")
            case "RWin": return GetKeyState("RWin", "P")
            case "CapsLock": return GetKeyState("CapsLock", "P")
        }
        return false
    }
}

class CapsLockTapController {
    __New(logger) {
        this.logger := logger
        this.count := 0
        this.installed := false
        this.capsPending := false
        this.capsConsumed := false
        this.capslockBehavior := "preserve_tap"
        this.keepsOff := false
        this.capsDownCallback := ObjBindMethod(this, "WaitForCapsRelease")
        this.capsUpCallback := ObjBindMethod(this, "HandleCapsUp")
        this.hintTimer := ObjBindMethod(this, "ShowHint")
        this.hintRefreshTimer := ObjBindMethod(this, "RefreshHint")
        this.hintWindow := ""
        this.hintWake := ""
        this.hintOnCaps := false
        this.hintKey := ""
        this.partners := Map()
    }

    Register(capslockBehavior) {
        this.capslockBehavior := capslockBehavior
        this.count += 1
        if !this.installed {
            Hotkey("*CapsLock", this.capsDownCallback, "On T1 B0")
            Hotkey("*CapsLock up", this.capsUpCallback, "On")
            this.installed := true
        }
    }

    Unregister() {
        if this.count > 0
            this.count -= 1
        if this.count = 0 && this.installed {
            try Hotkey("*CapsLock", "Off")
            try Hotkey("*CapsLock up", "Off")
            this.installed := false
            this.HideHint()
            this.capsPending := false
            this.capsConsumed := false
        }
    }

    ; "Always off" holds even when no shortcut uses CapsLock, and turns it off if it is on now.
    ApplyBehavior(capslockBehavior) {
        keepOff := capslockBehavior = "always_off"
        if keepOff && !this.keepsOff
            this.Register(capslockBehavior)
        else if !keepOff && this.keepsOff
            this.Unregister()
        this.keepsOff := keepOff
        this.capslockBehavior := capslockBehavior
        if keepOff && GetKeyState("CapsLock", "T")
            SetCapsLockState("Off")
    }

    ConfigureHint(label, capslockBehavior, instanceId) {
        enabled := !HotkeySpec.IsNone(label)
        bareCaps := StrLower(Trim(label)) = "capslock"
        this.HideHint()
        if enabled && !IsObject(this.hintWindow) {
            ; This hidden window owns the hold state, so it is cleared even if the shell exits unexpectedly.
            this.hintWindow := Gui("+ToolWindow", "SmallTalkAIShortcutHold-" . instanceId)
            this.hintWake := "Local\SmallTalkAIShortcutWake-" . instanceId
        } else if !enabled && IsObject(this.hintWindow) {
            this.hintWindow.Destroy()
            this.hintWindow := ""
        }
        if bareCaps && !this.hintOnCaps
            this.Register(capslockBehavior)
        else if !bareCaps && this.hintOnCaps
            this.Unregister()
        if enabled
            this.capslockBehavior := capslockBehavior
        this.hintOnCaps := bareCaps
        this.hintKey := enabled ? Trim(StrSplit(label, "+").Pop()) : ""
    }

    ShowHint() {
        if IsObject(this.hintWindow) && (!this.hintOnCaps || this.capsPending) {
            this.PublishHint()
            SetTimer(this.hintRefreshTimer, 100)
        }
    }

    RefreshHint() {
        if !IsObject(this.hintWindow) || !GetKeyState(this.hintKey, "P") {
            this.HideHint()
            return
        }
        this.PublishHint()
    }

    PublishHint() {
        ; The overlay can expire the hint while an AutoHotkey dialog blocks callbacks.
        deadline := DllCall("GetTickCount64", "uint64") + 600
        DllCall("SetPropW", "ptr", this.hintWindow.Hwnd, "str", "SmallTalkAIShortcutHold", "ptr", deadline)
        this.WakeOverlay()
    }

    HideHint() {
        SetTimer(this.hintTimer, 0)
        SetTimer(this.hintRefreshTimer, 0)
        if IsObject(this.hintWindow) {
            DllCall("RemovePropW", "ptr", this.hintWindow.Hwnd, "str", "SmallTalkAIShortcutHold", "ptr")
            this.WakeOverlay()
        }
    }

    WakeOverlay() {
        eventHandle := DllCall("OpenEventW", "uint", 2, "int", false, "str", this.hintWake, "ptr")
        if eventHandle {
            DllCall("SetEvent", "ptr", eventHandle)
            DllCall("CloseHandle", "ptr", eventHandle)
        }
    }

    ; The hook knows about CapsLock before its own callback has run, so a quick second key counts too.
    IsDown() => this.capsPending || GetKeyState("CapsLock", "P")

    Consume() {
        this.capsConsumed := true
    }

    WaitForCapsRelease(*) {
        this.HandleCapsDown()
        ; Keep this hotkey's single thread occupied so repeats cannot start new callbacks.
        KeyWait("CapsLock")
        this.HandleCapsUp()
    }

    HandleCapsDown(*) {
        if this.capsPending
            return
        this.capsPending := true
        this.capsConsumed := false
        for _, manager in this.partners
            manager.CapsArrived()
        if this.hintOnCaps
            SetTimer(this.hintTimer, -150)
    }

    HandleCapsUp(*) {
        if !this.capsPending
            return
        if this.hintOnCaps
            this.HideHint()
        if !this.capsConsumed {
            if this.capslockBehavior = "always_off"
                SetCapsLockState("Off")
            else
                SetCapsLockState(GetKeyState("CapsLock", "T") ? "Off" : "On")
        } else if this.capslockBehavior = "always_off" {
            SetCapsLockState("Off")
        }
        this.capsPending := false
        this.capsConsumed := false
    }
}
class HotkeyManager {
    __New(onDown, onUp, logger, capsController := "") {
        this.onDown := onDown
        this.onUp := onUp
        this.logger := logger
        this.capsController := IsObject(capsController) ? capsController : CapsLockTapController(logger)
        this.spec := ""
        this.enabled := false
        this.recording := false
        this.capslockBehavior := "preserve_tap"
        this.capsRegistered := false
        this.releaseStops := true
        this.downCallback := ObjBindMethod(this, "WaitForKeyRelease")
        this.upCallback := ObjBindMethod(this, "HandleUp")
        this.capsContextCallback := ObjBindMethod(this, "CapsContext")
        this.lateCapsTimer := ObjBindMethod(this, "StartLate")
        this.pressedAt := 0
    }

    Configure(label, enabled, capslockBehavior, releaseStops := true) {
        this.DisableBindings()
        this.spec := HotkeySpec.IsNone(label) ? "" : HotkeySpec.Parse(label)
        this.capslockBehavior := capslockBehavior
        this.enabled := enabled && IsObject(this.spec)
        this.releaseStops := releaseStops
        if this.enabled
            this.EnableBindings()
        configuredLabel := IsObject(this.spec) ? this.spec["label"] : "None"
        this.logger.Write("info", "hotkey configured label=" . configuredLabel . " enabled=" . SmallTalkAIBoolText(this.enabled))
    }

    EnableBindings() {
        if !IsObject(this.spec)
            return
        if this.spec["uses_capslock"] {
            this.capsController.Register(this.capslockBehavior)
            this.capsRegistered := true
            this.pressedAt := 0
            this.capsController.partners[ObjPtr(this)] := this
            HotIf(this.capsContextCallback)
        }
        try {
            Hotkey(this.spec["down"], this.downCallback, "On T1 B0")
            Hotkey(this.spec["up"], this.upCallback, "On")
        } finally {
            HotIf()
        }
    }

    DisableBindings() {
        if this.recording {
            this.recording := false
            try this.onUp.Call()
        }
        if !IsObject(this.spec)
            return
        if this.spec["uses_capslock"]
            HotIf(this.capsContextCallback)
        try {
            for binding in [this.spec["down"], this.spec["up"]]
                try Hotkey(binding, "Off")
        } finally {
            HotIf()
        }
        SetTimer(this.lateCapsTimer, 0)
        if this.capsRegistered {
            this.capsController.partners.Delete(ObjPtr(this))
            this.capsController.Unregister()
            this.capsRegistered := false
        }
        this.recording := false
    }

    SetEnabled(enabled) {
        if this.enabled = enabled
            return
        this.DisableBindings()
        this.enabled := enabled && IsObject(this.spec)
        if this.enabled
            this.EnableBindings()
    }

    ; Asked about each press and release of the shortcut's key, so it also knows when the key went down.
    CapsContext(hotkeyName := "", *) {
        if SubStr(hotkeyName, -3) = " up" {
            ; AutoHotkey also asks about the release while the key goes down.
            if !this.KeyIsDown()
                this.pressedAt := 0
        } else if hotkeyName != "" && !this.pressedAt
            this.pressedAt := A_TickCount
        return this.recording || this.capsController.IsDown()
    }

    ; Keys pressed together can arrive with CapsLock last. Windows then repeats only CapsLock, so the
    ; other key never calls its hotkey. Fast typing overlaps keys too, but not for this long.
    CapsArrived() {
        if this.enabled && !this.recording && this.pressedAt && A_TickCount - this.pressedAt <= 100
            SetTimer(this.lateCapsTimer, -100)
    }

    StartLate() {
        if !this.pressedAt || !this.capsController.IsDown() || !this.KeyIsDown()
            return
        this.WaitForKeyRelease()
    }

    KeyIsDown() => GetKeyState(this.spec["key"], "P")

    ; The key was typed before CapsLock came. Elsewhere than in text, Backspace could do harm.
    RemoveTypedKey() {
        if StrLen(this.spec["key"]) = 1 && CaretGetPos()
            SendEvent("{Backspace}")
    }

    WaitForKeyRelease(*) {
        spec := this.spec
        if !IsObject(spec)
            return
        typed := this.pressedAt && GetKeyState(spec["key"])
        this.HandleDown()
        if typed && this.recording
            this.RemoveTypedKey()
        KeyWait(spec["key"])
        if this.spec != spec
            return
        this.HandleUp()
        ; Windows saw this key go down, so it has to see it come up.
        if typed && GetKeyState(spec["key"]) && !GetKeyState(spec["key"], "P")
            SendEvent("{Blind}{" . spec["key"] . " up}")
    }

    HandleDown(*) {
        if !this.enabled || this.recording || !HotkeySpec.RequiredModifiersDown(this.spec, this.capsController.IsDown())
            return
        this.recording := true
        if this.spec["uses_capslock"]
            this.capsController.HandleCapsDown()
        if this.capsController.capsPending
            this.capsController.Consume()
        this.onDown.Call()
    }

    HandleUp(*) {
        if !this.recording
            return
        this.recording := false
        if this.releaseStops
            this.onUp.Call()
    }

}
