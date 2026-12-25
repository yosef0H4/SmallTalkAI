#Requires AutoHotkey v2.0
#SingleInstance Force

#Include ..\lib\Utils.ahk
#Include ..\lib\TabProtocol.ahk
#Include ..\lib\Logging.ahk
#Include ..\lib\Config.ahk
#Include ..\lib\TextTransform.ahk
#Include ..\lib\Typist.ahk
#Include ..\lib\IpcClient.ahk

global SmokeCtl := ""
global SmokeCapture := ""
global SmokeConfig := ""
global SmokeState := ""
global SmokeToken := ""
global SmokePid := 0
global SmokeLatestSeq := 0
global SmokeTypingGui := ""
global DelayedClipboardMarkers := ""
global PasteFeedback := ""

Info(message) {
    SmallTalkAIConsoleLine("INFO: " . message)
}

Fail(message, exitCode := 1) {
    SmallTalkAIConsoleError("FAIL: " . message)
    ExitApp(exitCode)
}

Assert(condition, message) {
    if !condition
        Fail(message)
}

GlobalErrorHandler(err, mode) {
    SmallTalkAIConsoleError("FAIL: unhandled AHK error: " . err.Message . " mode=" . mode)
    SmallTalkAIConsoleError("FILE: " . err.File . " LINE: " . err.Line)
    SmallTalkAIConsoleError("STACK: " . err.Stack)
    ExitApp(2)
    return true
}

NoopNotice(*) {
}

CallCtl(arguments) {
    global SmokeCtl, SmokeState, SmokeToken
    output := SmallTalkAITempFile("full-smoke")
    command := SmallTalkAIQuote(SmokeCtl) . " --state-file " . SmallTalkAIQuote(SmokeState) . " --token " . SmallTalkAIQuote(SmokeToken) . " --output " . SmallTalkAIQuote(output) . " " . arguments
    try exitCode := RunWait(command, A_ScriptDir, "Hide")
    catch Error as err
        return TabProtocol.ErrorResponse("unable to run smalltalkai-ctl: " . err.Message)
    response := TabProtocol.ReadResponse(output)
    try FileDelete(output)
    if exitCode != 0 && response["ok"]
        return TabProtocol.ErrorResponse("smalltalkai-ctl exit code " . exitCode)
    return response
}

WaitForState(timeoutMs := 5000) {
    global SmokeState
    deadline := A_TickCount + timeoutMs
    while A_TickCount < deadline {
        if FileExist(SmokeState)
            return true
        Sleep(100)
    }
    return false
}

StartCapture() {
    global SmokeCapture, SmokeConfig, SmokeState, SmokeToken, SmokePid, SmokeLatestSeq, SmokeCtl, PasteFeedback
    try FileDelete(SmokeState)
    SmokeToken := SmallTalkAIRandomToken()
    ; Listening before the service starts, as the app does.
    if IsObject(PasteFeedback)
        PasteFeedback.ResetServiceSession(SmokeToken)
    else
        PasteFeedback := IpcClient(SmokeCtl, SmokeState, SmokeToken, NoopNotice, ShellLog(A_Temp . "\smalltalkai-full-smoke-link.log"))
    command := SmallTalkAIQuote(SmokeCapture) . " --token " . SmallTalkAIQuote(SmokeToken) . " --state-file " . SmallTalkAIQuote(SmokeState) . " --config " . SmallTalkAIQuote(SmokeConfig) . " --shell-window " . (A_ScriptHwnd + 0)
    Run(command, A_ScriptDir, "Hide", &pid)
    SmokePid := pid
    SmokeLatestSeq := 0
    Assert(WaitForState(), "capture state file was not published")
    response := CallCtl("ping")
    Assert(response["ok"] && response["message"] = "pong", "capture ping failed: " . response["message"])
    LinkSmoke()
    Assert(CallCtl("show-shortcuts")["ok"], "on-demand shortcut tooltip command failed")
    Assert(CallCtl("refresh-shortcuts")["ok"], "shortcut reminder refresh failed")
    Assert(CallCtl("begin-delivery --session-id 42")["ok"], "retry delivery registration failed")
    Assert(CallCtl("delivery-progress --session-id 42 --phase waiting-for-keys")["ok"], "held-key progress failed")
    Assert(CallCtl("delivery-progress --session-id 42 --phase typing")["ok"], "typing progress failed")
    Assert(CallCtl("delivery-complete --session-id 42")["ok"], "retry completion failed")
    return response
}

LinkSmoke() {
    global PasteFeedback
    deadline := A_TickCount + 3000
    while !PasteFeedback.link && A_TickCount < deadline
        Sleep(10)
    Assert(PasteFeedback.link, "the service did not open its window link")
    answers := Array()
    startedAt := A_TickCount
    Assert(PasteFeedback.SendLinked("ping", (response) => answers.Push(response)), "the window link refused a command")
    while !answers.Length && A_TickCount - startedAt < 3000
        Sleep(10)
    Assert(answers.Length && answers[1]["message"] = "pong", "the window link did not answer")
    Info("window link answered ms=" . (A_TickCount - startedAt))
}

StopCapture() {
    global SmokePid
    if !SmokePid
        return
    response := CallCtl("shutdown")
    if !response["ok"]
        SmallTalkAIConsoleError("WARN: graceful capture shutdown failed: " . response["message"])
    try ProcessWaitClose(SmokePid, 3)
    if ProcessExist(SmokePid)
        try ProcessClose(SmokePid)
    SmokePid := 0
}

PollEvents() {
    global SmokeLatestSeq
    response := CallCtl("poll-events --after-seq " . SmokeLatestSeq)
    Assert(response["ok"], "poll-events failed: " . response["message"])
    if response["values"].Has("latest_seq")
        SmokeLatestSeq := response["values"]["latest_seq"] + 0
    return response["events"]
}

WaitForEvent(kind, timeoutMs := 120000, sessionId := 0) {
    deadline := A_TickCount + timeoutMs
    while A_TickCount < deadline {
        for event in PollEvents() {
            if event["kind"] = kind && (!sessionId || event["session_id"] + 0 = sessionId)
                return event
            if event["kind"] = "notice" && event["level"] = "error"
                Fail("service notice: " . event["text"])
        }
        Sleep(150)
    }
    Fail("timed out waiting for event: " . kind)
}

WaitForWorkerLoaded(timeoutMs := 10000) {
    deadline := A_TickCount + timeoutMs
    while A_TickCount < deadline {
        response := CallCtl("ping")
        Assert(response["ok"], "ping during warm-up failed: " . response["message"])
        if response["values"].Has("worker_pid")
            return true
        Sleep(150)
    }
    return false
}

WaitForWorkerUnloaded(timeoutMs := 10000) {
    deadline := A_TickCount + timeoutMs
    while A_TickCount < deadline {
        response := CallCtl("ping")
        Assert(response["ok"], "ping during unload failed: " . response["message"])
        if !response["values"].Has("worker_pid")
            return true
        Sleep(150)
    }
    return false
}

KeyboardLanguageSmoke() {
    global SmokeCtl, SmokeTypingGui
    settings := ConfigStore(SmokeCtl)
    settings.Set("selection_mode", "follow_keyboard")
    settings.SaveSync()
    response := CallCtl("reload-config")
    Assert(response["ok"], "language-mode reload failed")
    window := Gui("+AlwaysOnTop", "SmallTalkAI Language Smoke")
    edit := window.AddEdit("w360 h80")
    window.Show("w390 h120")
    SmokeTypingGui := window
    WinActivate("ahk_id " . window.Hwnd)
    threadId := DllCall("GetWindowThreadProcessId", "Ptr", window.Hwnd, "Ptr", 0, "UInt")
    originalLayout := DllCall("GetKeyboardLayout", "UInt", threadId, "Ptr")
    try {
        for language in [Map("klid", "00000409", "name", "en", "session", 7201), Map("klid", "00000401", "name", "ar", "session", 7202)] {
            WinActivate("ahk_id " . window.Hwnd)
            Assert(WinWaitActive("ahk_id " . window.Hwnd, , 3), "language target did not become active")
            edit.Focus()
            layout := DllCall("LoadKeyboardLayoutW", "Str", language["klid"], "UInt", 1, "Ptr")
            Assert(layout != 0, "test keyboard layout unavailable: " . language["name"])
            DllCall("ActivateKeyboardLayout", "Ptr", layout, "UInt", 0, "Ptr")
            Sleep(150)
            activeLayout := DllCall("GetKeyboardLayout", "UInt", threadId, "Ptr")
            Assert((activeLayout & 0x3ff) = (layout & 0x3ff), "test window did not switch keyboard layout")
            detected := CallCtl("keyboard-language")
            Assert(detected["ok"] && detected["message"] = language["name"], "foreground detection disagreed with target layout: " . detected["message"])
            response := CallCtl("start-recording --session-id " . language["session"] . " --target-window " . window.Hwnd)
            Assert(response["ok"], "language recording start failed: " . response["message"])
            Assert(!response["values"].Has("recording") || response["values"]["recording"] != "skipped", "language recording was skipped: " . language["name"])
            event := WaitForEvent("recording_started", 30000, language["session"])
            Assert(event["values"]["language"] = language["name"], "recording selected the wrong speech language")
            response := CallCtl("cancel")
            Assert(response["ok"], "language test cancellation failed")
        }
        WinActivate("ahk_id " . window.Hwnd)
        WinWaitActive("ahk_id " . window.Hwnd, , 2)
        edit.Focus()
        Sleep(100)
        SendText("مرحبا")
        Sleep(100)
        Assert(InStr(edit.Value, "مرحبا"), "Arabic text did not stay in the controlled edit box: " . edit.Value)
    } finally {
        DllCall("ActivateKeyboardLayout", "Ptr", originalLayout, "UInt", 0, "Ptr")
        window.Destroy()
        SmokeTypingGui := ""
        settings.Set("selection_mode", "single_model")
        settings.SaveSync()
        CallCtl("reload-config")
    }
}

TypingSmoke() {
    global SmokeTypingGui
    logger := ShellLog(A_Temp . "\smalltalkai-full-smoke-typing.log")
    window := Gui("+AlwaysOnTop", "SmallTalkAI Full Smoke Typing")
    edit := window.AddEdit("w360 h80")
    window.Show("w390 h120")
    SmokeTypingGui := window
    WinWaitActive("ahk_id " . window.Hwnd, , 3)
    Assert(WinActive("A") = window.Hwnd, "typing test window did not become active")
    edit.Focus()
    typistInstance := Typist(logger, NoopNotice)
    typistInstance.Begin(9001, window.Hwnd, "hello world", false, 100, false)
    deadline := A_TickCount + 5000
    while typistInstance.active && A_TickCount < deadline
        Sleep(25)
    Assert(!typistInstance.active, "typing smoke timed out")
    Assert(edit.Value = "hello world", "typing smoke mismatch: " . edit.Value)
    window.Destroy()
    SmokeTypingGui := ""
}

SetClipboardMarker() {
    format := DllCall("user32\RegisterClipboardFormatW", "Str", "SmallTalkAISmokeObject", "UInt")
    clipboardOpened := false
    Loop 30 {
        if DllCall("user32\OpenClipboard", "Ptr", A_ScriptHwnd, "Int") {
            clipboardOpened := true
            break
        }
        Sleep(10)
    }
    if !clipboardOpened
        throw Error("unable to open clipboard for marker")
    try {
        DllCall("user32\EmptyClipboard")
        marker := "smalltalkai-marker"
        bytes := Buffer(StrPut(marker, "UTF-8"), 0)
        StrPut(marker, bytes, "UTF-8")
        handle := DllCall("kernel32\GlobalAlloc", "UInt", 0x42, "UPtr", bytes.Size, "Ptr")
        if !handle
            throw Error("unable to allocate clipboard marker")
        ptr := DllCall("kernel32\GlobalLock", "Ptr", handle, "Ptr")
        DllCall("ntdll\RtlMoveMemory", "Ptr", ptr, "Ptr", bytes.Ptr, "UPtr", bytes.Size)
        DllCall("kernel32\GlobalUnlock", "Ptr", handle)
        if !DllCall("user32\SetClipboardData", "UInt", format, "Ptr", handle, "Ptr")
            throw Error("unable to publish clipboard marker")
    } finally DllCall("user32\CloseClipboard")
    return format
}

PasteChordProc(hwnd, message, wParam, lParam, subclassId, refData) {
    ; React to the delivered Win32 keystroke as an editor implementing these
    ; shortcuts would. An AHK hotkey hook can suppress synthetic input.
    if message = 0x0100 && wParam = 0x2D {
        shift := DllCall("user32\GetKeyState", "Int", 0x10, "Short") < 0
        ctrl := DllCall("user32\GetKeyState", "Int", 0x11, "Short") < 0
        if shift && !ctrl {
            DllCall("user32\SendMessageW", "Ptr", hwnd, "UInt", 0x0302, "UPtr", 0, "Ptr", 0, "Ptr")
            return 0
        }
    }
    return DllCall("comctl32\DefSubclassProc", "Ptr", hwnd, "UInt", message, "UPtr", wParam, "Ptr", lParam, "Ptr")
}

DelayedEditPasteProc(hwnd, message, wParam, lParam, subclassId, refData) {
    global DelayedPasteHwnd, DelayedPasteText, DelayedPasteReadAtTimer, DelayedClipboardMarkers
    if message = 0x0302 { ; WM_PASTE
        DelayedPasteHwnd := hwnd
        if !DelayedPasteReadAtTimer
            DelayedPasteText := NativeClipboardText()
        DelayedClipboardMarkers := ReadClipboardHistoryMarkers()
        SetTimer(InsertDelayedPaste, -650)
        return 0
    }
    return DllCall("comctl32\DefSubclassProc", "Ptr", hwnd, "UInt", message, "UPtr", wParam, "Ptr", lParam, "Ptr")
}

InsertDelayedPaste() {
    global DelayedPasteHwnd, DelayedPasteText, DelayedPasteReadAtTimer
    if !DelayedPasteHwnd
        return
    if DelayedPasteReadAtTimer
        DelayedPasteText := NativeClipboardText()
    textPointer := StrPtr(DelayedPasteText)
    DllCall("user32\SendMessageW", "Ptr", DelayedPasteHwnd, "UInt", 0x00C2, "UPtr", 1, "Ptr", textPointer, "Ptr") ; EM_REPLACESEL
    DelayedPasteHwnd := 0
}

; Clipboard history and other programs open the clipboard for a moment after each change.
OpenTestClipboard(owner) {
    Loop 20 {
        if DllCall("user32\OpenClipboard", "Ptr", owner, "Int")
            return true
        DllCall("Sleep", "UInt", 5)
    }
    return false
}

NativeClipboardText() {
    text := ""
    if OpenTestClipboard(0) {
        handle := DllCall("user32\GetClipboardData", "UInt", 13, "Ptr")
        if handle {
            text := StrGet(DllCall("kernel32\GlobalLock", "Ptr", handle, "Ptr"), "UTF-16")
            DllCall("kernel32\GlobalUnlock", "Ptr", handle)
        }
        DllCall("user32\CloseClipboard")
    }
    return text
}

ReadClipboardHistoryMarkers() {
    names := ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"]
    values := Array()
    if !OpenTestClipboard(A_ScriptHwnd)
        return "busy"
    try {
        for name in names {
            format := DllCall("user32\RegisterClipboardFormatW", "Str", name, "UInt")
            handle := DllCall("user32\GetClipboardData", "UInt", format, "Ptr")
            if !handle {
                values.Push("missing")
                continue
            }
            pointer := DllCall("kernel32\GlobalLock", "Ptr", handle, "Ptr")
            values.Push(pointer ? NumGet(pointer, 0, "UInt") : "unreadable")
            if pointer
                DllCall("kernel32\GlobalUnlock", "Ptr", handle)
        }
    } finally DllCall("user32\CloseClipboard")
    return values
}

DelayedPasteSmoke(logger, concurrentCopy, cleanClipboard := true, payload := "hello world  ") {
    global SmokeTypingGui, DelayedPasteCallback, DelayedPasteHwnd, DelayedPasteText, DelayedPasteReadAtTimer, DelayedClipboardMarkers
    format := SetClipboardMarker()
    window := Gui("+AlwaysOnTop", "SmallTalkAI Delayed Paste Smoke")
    edit := window.AddEdit("w360 h80")
    window.Show("w390 h120")
    SmokeTypingGui := window
    WinWaitActive("ahk_id " . window.Hwnd, , 3)
    Assert(WinActive("A") = window.Hwnd, "delayed paste window did not become active")
    edit.Focus()
    Sleep(100)
    DelayedPasteReadAtTimer := !concurrentCopy
    DelayedPasteHwnd := 0
    DelayedPasteText := ""
    DelayedClipboardMarkers := ""
    DelayedPasteCallback := CallbackCreate(DelayedEditPasteProc, "Fast", 6)
    Assert(DllCall("comctl32\SetWindowSubclass", "Ptr", edit.Hwnd, "Ptr", DelayedPasteCallback, "UPtr", 1, "Ptr", 0, "Int"), "failed to enable delayed paste test")
    typistInstance := Typist(logger, NoopNotice)
    startedAt := A_TickCount
    typistInstance.Begin(concurrentCopy ? 9106 : (cleanClipboard ? 9105 : 9107), window.Hwnd, payload, false, 100, false, "paste_ctrl_v", cleanClipboard)
    Sleep(150)
    if concurrentCopy
        A_Clipboard := "copied during paste"
    deadline := A_TickCount + 5000
    while typistInstance.active && A_TickCount < deadline
        Sleep(25)
    Assert(!typistInstance.active, "delayed paste smoke timed out")
    Assert(edit.Value = payload, "delayed paste smoke mismatch: " . edit.Value)
    Assert(A_TickCount - startedAt >= 600, "delayed paste completed before the edit processed WM_PASTE")
    if concurrentCopy
        Assert(A_Clipboard = "copied during paste", "paste cleanup overwrote a newer clipboard copy")
    else if cleanClipboard {
        Assert(IsObject(DelayedClipboardMarkers) && DelayedClipboardMarkers.Length = 3, "clean clipboard paste omitted history marker formats")
        for marker in DelayedClipboardMarkers
            Assert(marker = 0, "clean clipboard history marker was not DWORD zero")
        Assert(DllCall("user32\IsClipboardFormatAvailable", "UInt", format, "Int"), "verified delayed paste did not restore the non-text clipboard format")
    } else {
        Assert(IsObject(DelayedClipboardMarkers) && DelayedClipboardMarkers.Length = 3 && DelayedClipboardMarkers[1] = "missing" && DelayedClipboardMarkers[2] = "missing" && DelayedClipboardMarkers[3] = "missing", "clipboard option off still published history markers")
        Assert(A_Clipboard = payload, "clipboard option off did not retain the transcript")
    }
    DllCall("comctl32\RemoveWindowSubclass", "Ptr", edit.Hwnd, "Ptr", DelayedPasteCallback, "UPtr", 1)
    CallbackFree(DelayedPasteCallback)
    DelayedPasteCallback := 0
    window.Destroy()
    SmokeTypingGui := ""
}

PasteSmoke() {
    global SmokeTypingGui
    global PastePhases := Array()
    global SmokeCtl, SmokeState, SmokeToken, PasteFeedback
    logger := ShellLog(A_Temp . "\\smalltalkai-full-smoke-paste.log")
    for item in [["smart_paste", 9100], ["paste_ctrl_v", 9101], ["paste_ctrl_shift_v", 9102], ["paste_shift_insert", 9103]] {
        format := SetClipboardMarker()
        window := Gui("+AlwaysOnTop", "SmallTalkAI Full Smoke Paste")
        edit := window.AddEdit("w360 h80")
        window.Show("w390 h120")
        SmokeTypingGui := window
        WinWaitActive("ahk_id " . window.Hwnd, , 3)
        Assert(WinActive("A") = window.Hwnd, item[1] . " window did not become active")
        edit.Focus()
        Sleep(100)
        PastePhases := Array()
        Assert(CallCtl("begin-delivery --session-id " . item[2])["ok"], "relay delivery session did not start")
        pasteChord := CallbackCreate(PasteChordProc, , 6)
        Assert(DllCall("comctl32\SetWindowSubclass", "Ptr", edit.Hwnd, "Ptr", pasteChord, "UPtr", 1, "UPtr", 0), "could not attach the fixture's paste shortcuts")
        typistInstance := Typist(logger, NoopNotice, FinishPasteFeedback, RecordPastePhase)
        startedAt := A_TickCount
        typistInstance.Begin(item[2], window.Hwnd, "hello world", false, 100, false, item[1])
        deadline := A_TickCount + 5000
        while typistInstance.active && A_TickCount < deadline
            Sleep(25)
        Assert(!typistInstance.active, item[1] . " smoke timed out")
        Assert(edit.Value = "hello world", item[1] . " smoke mismatch: " . edit.Value)
        elapsedMs := A_TickCount - startedAt
        Info(item[1] . " delivery_ms=" . elapsedMs)
        Assert(elapsedMs < 1000, item[1] . " responsive target paste exceeded 1 second")
        Assert(PastePhases.Length = 3 && PastePhases[1] = "preparing-clipboard" && PastePhases[2] = "pasting" && PastePhases[3] = "waiting-for-paste", item[1] . " omitted detailed paste phases")
        Assert(PasteFeedback.link && !PasteFeedback.jobs.Count, "delivery feedback started a helper process")
        Assert(DllCall("user32\IsClipboardFormatAvailable", "UInt", format, "Int"), item[1] . " did not restore non-text clipboard format")
        window.Destroy()
        CallbackFree(pasteChord)
        SmokeTypingGui := ""
    }
    DelayedPasteSmoke(logger, false)
    DelayedPasteSmoke(logger, false, false)
    DelayedPasteSmoke(logger, false, true, "界")
    DelayedPasteSmoke(logger, true)
    PasteFeedback.Stop()
    window := Gui("+AlwaysOnTop", "SmallTalkAI Unknown Paste Target")
    button := window.AddButton("w180 h40", "No Edit Control")
    window.Show("w220 h80")
    SmokeTypingGui := window
    WinWaitActive("ahk_id " . window.Hwnd, , 3)
    button.Focus()
    A_Clipboard := "prior clipboard"
    typistInstance := Typist(logger, NoopNotice)
    ; A target that never reads the clipboard keeps the transcript there for the
    ; restore timeout (a late read must not paste the old clipboard), then gets it back.
    typistInstance.restoreTimeoutMs := 1200
    typistInstance.Begin(9104, window.Hwnd, "unread transcript", false, 100, false, "paste_ctrl_v")
    Sleep(400)
    Assert(typistInstance.active, "an unread paste restored before its timeout")
    deadline := A_TickCount + 5000
    while typistInstance.active && A_TickCount < deadline
        Sleep(25)
    Assert(!typistInstance.active, "unknown-control paste did not complete its delivery lifecycle")
    Assert(A_Clipboard = "prior clipboard", "an unread paste did not restore the clipboard after its timeout")
    window.Destroy()
    SmokeTypingGui := ""
    RichEditPasteSmoke(logger)
}

; Browsers, Electron apps and rich editors are not classic Edit controls, so the paste
; cannot be confirmed by reading the control. The clipboard read itself (delayed
; rendering) must still bring the previous clipboard back.
RichEditPasteSmoke(logger) {
    global SmokeTypingGui
    DllCall("LoadLibrary", "Str", "Msftedit.dll", "Ptr")
    format := SetClipboardMarker()
    window := Gui("+AlwaysOnTop", "SmallTalkAI Rich Paste Target")
    rich := window.Add("Custom", "ClassRICHEDIT50W w360 h80 +0x4")
    window.Show("w390 h120")
    SmokeTypingGui := window
    WinWaitActive("ahk_id " . window.Hwnd, , 3)
    Assert(WinActive("A") = window.Hwnd, "rich paste window did not become active")
    ControlFocus(rich.Hwnd)
    Sleep(100)
    typistInstance := Typist(logger, NoopNotice)
    startedAt := A_TickCount
    typistInstance.Begin(9108, window.Hwnd, "rich hello", false, 100, false, "paste_ctrl_v")
    deadline := A_TickCount + 5000
    while typistInstance.active && A_TickCount < deadline
        Sleep(25)
    Assert(!typistInstance.active, "rich paste timed out")
    Assert(InStr(ControlGetText(rich.Hwnd), "rich hello"), "rich paste mismatch: " . ControlGetText(rich.Hwnd))
    Assert(A_TickCount - startedAt < 2000, "rich paste waited for the timeout instead of the clipboard read")
    Assert(DllCall("user32\IsClipboardFormatAvailable", "UInt", format, "Int"), "rich paste did not restore the previous clipboard")
    Info("rich_edit delivery_ms=" . (A_TickCount - startedAt))
    window.Destroy()
    SmokeTypingGui := ""
}
RecordPastePhase(sessionId, phase) {
    global PastePhases, PasteFeedback
    PastePhases.Push(phase)
    startedAt := A_TickCount
    Assert(PasteFeedback.DeliveryStatus(sessionId, phase), "unable to queue feedback")
    Assert(A_TickCount - startedAt < 100, "feedback blocked text delivery")
}
FinishPasteFeedback(sessionId) {
    global PasteFeedback
    Assert(PasteFeedback.DeliveryStatus(sessionId, "complete"), "unable to queue completion")
}

DeliveryCachePayloadSmoke() {
    Assert(SmallTalkAIFinalDeliveryPayload("你好🙂", true) = "你好🙂 ", "delivery cache payload did not retain one configured trailing space")
    Assert(SmallTalkAIFinalDeliveryPayload("你好🙂 ", false) = "你好🙂 ", "retry payload gained or lost trailing whitespace")
    Assert(SmallTalkAIFinalDeliveryPayload("", true) = "", "empty transcript produced a retry payload")
}

Cleanup(*) {
    global SmokePid, SmokeTypingGui, PasteFeedback
    if IsObject(PasteFeedback)
        try PasteFeedback.Stop()
    if IsObject(SmokeTypingGui)
        try SmokeTypingGui.Destroy()
    if SmokePid
        try StopCapture()
}

OnError(GlobalErrorHandler)
OnExit(Cleanup)

try {
    SmokeCtl := SmallTalkAIResolveExe("smalltalkai-ctl")
    SmokeCapture := SmallTalkAIResolveExe("smalltalkai-capture")
    Assert(FileExist(SmokeCtl), "missing smalltalkai-ctl.exe")
    Assert(FileExist(SmokeCapture), "missing smalltalkai-capture.exe")
    tempDir := A_Temp . "\smalltalkai-full-smoke-" . A_TickCount
    DirCreate(tempDir)
    SmokeConfig := tempDir . "\config.json"
    SmokeState := tempDir . "\capture-state.json"
    EnvSet("SMALLTALKAI_CONFIG", SmokeConfig)
    EnvSet("SMALLTALKAI_HOME", tempDir)
    settings := ConfigStore(SmokeCtl)
    Info("starting isolated capture service")
    StartCapture()
    Info("checking inactive None selection")
    response := CallCtl("start-recording --session-id 7000")
    Assert(response["ok"] && response["values"].Has("recording") && response["values"]["recording"] = "skipped", "None did not skip recording")
    Sleep(200)
    for event in PollEvents()
        Assert(event["kind"] != "recording_started" && event["kind"] != "transcript" && event["kind"] != "model_loading", "None caused recording or inference")
    Assert(!CallCtl("ping")["values"].Has("worker_pid"), "None launched an inference worker")
    settings.Set("parakeet_runtime_dir", "external\parakeet-runtime\parakeet-windows-vulkan")
    settings.Set("model_dir", A_ScriptDir . "\..\..\external\parakeet-runtime\models")
    settings.Set("selection_mode", "single_model")
    settings.Set("single_model_filename", "tdt_ctc-110m-q8_0.gguf")
    settings.Set("language_models", '{"en":"tdt_ctc-110m-q8_0.gguf","ar":"nemotron-3.5-asr-streaming-0.6b-q4_k.gguf"}')
    settings.Set("language_runtimes", '{"en":"parakeet-vulkan","ar":"parakeet-vulkan"}')
    settings.SaveSync()
    Assert(CallCtl("reload-config")["ok"], "model selection reload failed")
    response := CallCtl("list-inputs")
    Assert(response["ok"], "list-inputs failed: " . response["message"])
    inputLabels := 0
    for key, value in response["values"] {
        if RegExMatch(key, "^input\.(\d+)\.label$", &match) {
            inputLabels += 1
            Assert(value != "", "microphone label was empty")
            Assert(response["values"].Has("input." . match[1] . ".id"), "microphone stable ID was missing")
        }
    }
    Assert(inputLabels > 0, "list-inputs returned no microphones")
    response := CallCtl("list-models")
    Assert(response["ok"], "list-models failed: " . response["message"])

    Info("loading and testing real speech model")
    response := CallCtl("test-model")
    Assert(response["ok"], "test-model queue failed: " . response["message"])
    WaitForEvent("model_test_complete")
    response := CallCtl("ping")
    Assert(response["ok"] && response["values"].Has("worker_pid"), "worker PID not visible after model test")

    Info("unloading speech model worker")
    response := CallCtl("unload-model")
    Assert(response["ok"], "unload-model failed: " . response["message"])
    Assert(WaitForWorkerUnloaded(), "worker did not exit after unload")

    Info("warming speech model at recording start")
    response := CallCtl("start-recording --session-id 7001")
    Assert(response["ok"], "start-recording warm-up failed: " . response["message"])
    Assert(!response["values"].Has("recording") || response["values"]["recording"] != "skipped", "explicit fixture recording was skipped")
    Assert(WaitForWorkerLoaded(), "worker PID not visible while recording was still active")

    Info("testing foreground keyboard language in a controlled edit window")
    KeyboardLanguageSmoke()

    Info("testing the Arabic model with real inference")
    response := CallCtl("test-model --language arabic")
    Assert(response["ok"], "Arabic model test queue failed: " . response["message"])
    WaitForEvent("model_test_complete")

    Info("restarting isolated capture service")
    StopCapture()
    StartCapture()

    Info("typing hello world once")
    TypingSmoke()
    DeliveryCachePayloadSmoke()
    Info("pasting hello world once and restoring clipboard")
    PasteSmoke()
    StopCapture()
    SmallTalkAIConsoleLine("PASS: full AHK runtime smoke")
    ExitApp(0)
} catch Error as err {
    SmallTalkAIConsoleError("FAIL: " . err.Message)
    SmallTalkAIConsoleError("FILE: " . err.File . " LINE: " . err.Line)
    SmallTalkAIConsoleError("STACK: " . err.Stack)
    ExitApp(1)
}
