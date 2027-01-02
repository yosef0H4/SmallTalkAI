#Requires AutoHotkey v2.0
#SingleInstance Force
; The parts of the paste test, each run as its own program by scripts/test-paste-clipboard.py
; inside a private Windows session with its own clipboard. Never run it by hand.
; Several copies run together, so this replaces the line above.
#SingleInstance Off
#NoTrayIcon
#Include ..\lib\Typist.ahk

Role := A_Args[1], LogPath := A_Args[2], GoPath := LogPath . ".go"
Persistent()
switch Role {
    case "watcher": OnClipboardChange((*) => Watch(Integer(A_Args[3])))
    case "holder": Hold(Integer(A_Args[3]))
    case "app": AppReads(Integer(A_Args[3]), A_Args.Length > 3)
    case "sender": Send_(Integer(A_Args[3]), Integer(A_Args[4]), Integer(A_Args[5]))
}

Note(text) {
    FileAppend(A_TickCount . " " . text . "`n", LogPath . "." . Role . ".txt", "UTF-8")
}

ReadText() {
    try return A_Clipboard
    return "(busy)"
}

; Keeps the clipboard open, as a stuck clipboard manager does.
Hold(milliseconds) {
    window := Gui()
    while !DllCall("user32\OpenClipboard", "Ptr", window.Hwnd, "Int")
        Sleep(1)
    FileAppend("held", GoPath . ".held")
    Sleep(milliseconds)
    DllCall("user32\CloseClipboard")
}

; Reads every change, and keeps the clipboard open this long each time.
Watch(milliseconds) {
    Note("watcher read=" . ReadText())
    if milliseconds
        Hold(milliseconds)
}

; Many apps, such as Notepad, paste nothing when the clipboard is locked at that moment.
ReadOnce() {
    static window := Gui()
    if !DllCall("user32\OpenClipboard", "Ptr", window.Hwnd, "Int")
        return "(busy)"
    DllCall("user32\CloseClipboard")
    return ReadText()
}

; The app the text is for. It reads this long after each paste shortcut.
AppReads(delay, once) {
    seen := 0
    loop {
        sent := FileExist(GoPath) ? FileGetSize(GoPath) : 0
        if sent > seen {
            seen += 1
            if delay
                Sleep(delay)
            Note("app read=" . (once ? ReadOnce() : ReadText()))
        }
        Sleep(1)
    }
}

class PasteLog {
    Write(level, message, session := 0) => Note(level . " " . message)
}

class PrivateTypist extends Typist {
    ; What a loaded computer adds between the clipboard and the shortcut.
    CaptureEditPasteProbe(hwnd, text) {
        Sleep(Integer(A_Args[4]))
        return ""
    }
    ; This session has no keyboard and no active window.
    ReadyToDeliver() => true
    TickType() {
        Note("typed=" . this.text)
        this.CompleteCurrent()
    }
    ReportProgress(phase) {
        if this.lastProgress != phase {
            Note("phase=" . phase)
            if phase = "pasting"
                FileAppend("x", GoPath)
        }
        super.ReportProgress(phase)
    }
}

Send_(appPid, gap, count) {
    Typist.DefineProp("ReaderIsActiveApp", { Call: (*) => appPid && Typist.ClipboardUser() = appPid })
    ; Shorter than in the app, to keep the test short, but longer than its slowest app.
    Typist.lateRestoreMs := 3000, Typist.restoreTimeoutMs := 4000
    A_Clipboard := "OLD"
    Sleep(300)
    if A_Args.Length > 5 {
        FileAppend("x", GoPath . ".hold")
        while !FileExist(GoPath . ".held")
            Sleep(5)
    }
    started := A_TickCount
    typistInstance := PrivateTypist(PasteLog(), (*) => 0, (session) => Note("done" . session . "=" . (A_TickCount - started)))
    loop count
        typistInstance.Begin(A_Index, "text" . A_Index, false, 200, false, () => "paste_ctrl_v", true)
    while typistInstance.active || IsObject(typistInstance.lateBackup)
        Sleep(20)
    Note("after=" . ReadText())
    ExitApp()
}
