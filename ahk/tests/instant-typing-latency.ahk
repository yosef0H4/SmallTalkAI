#Requires AutoHotkey v2.0
#SingleInstance Force
#Include ..\lib\Typist.ahk

class BenchmarkLog {
    Write(level, message, session := 0) {
        if level = "warning"
            FileAppend("warning: " . message . "`n", "**")
    }
}

Ticks() {
    static frequency := 0
    if !frequency
        DllCall("QueryPerformanceFrequency", "Int64*", &frequency)
    counter := 0
    DllCall("QueryPerformanceCounter", "Int64*", &counter)
    return counter * 1000.0 / frequency
}

TrackInput(measurement, input, *) {
    size := DllCall("GetWindowTextLengthW", "Ptr", input.Hwnd, "Int")
    if !size
        return
    if !measurement.first
        measurement.first := Ticks()
    if size >= measurement.expectedLength && !measurement.last
        measurement.last := Ticks()
}

try {
    iterations := A_Args.Length ? Integer(A_Args[1]) : 5
    target := Gui(, "SmallTalkAI native typing test")
    input := target.AddEdit("w580 r12")
    target.Show()
    window := "ahk_id " . target.Hwnd
    WinActivate(window)
    if !WinWaitActive(window, , 2)
        throw Error("Could not activate the private typing target")
    input.Focus()

    measurement := { first: 0, last: 0, expectedLength: 0 }
    input.OnEvent("Change", TrackInput.Bind(measurement))
    sender := Typist(BenchmarkLog(), (*) => 0)
    sample := "This is a controlled Windows typing test. Text with punctuation, ^+!#{} and مرحبا 世界 🙂. "
    repeated := ""
    Loop 52
        repeated .= sample
    for length in [48, 280, 1600, 4100] {
        text := SubStr(repeated, 1, length)
        if Ord(SubStr(text, -1)) >= 0xD800 && Ord(SubStr(text, -1)) <= 0xDBFF
            text := SubStr(text, 1, -1)
        Loop iterations {
            if !WinActive(window) || ControlGetFocus(window) != input.Hwnd
                throw Error("Private typing input lost focus; benchmark aborted")
            input.Value := ""
            measurement.first := measurement.last := 0
            measurement.expectedLength := StrLen(text)
            started := Ticks()
            sender.Begin(A_Index, target.Hwnd, text, false, 2000, false)
            while (sender.active || !measurement.last) && Ticks() - started < 12000 {
                if !WinActive(window) || ControlGetFocus(window) != input.Hwnd {
                    sender.Cancel()
                    throw Error("Private typing input lost focus; benchmark aborted")
                }
                Sleep(5)
            }
            if sender.active || !measurement.first || !measurement.last || input.Value !== text
                throw Error("Instant Type failed to deliver exact text to the private input at length " . length)
            FileAppend(Format("{} {:.2f} {:.2f}`n", StrLen(text), measurement.first - started, measurement.last - started), "*")
        }
    }
    if !WinActive(window) || ControlGetFocus(window) != input.Hwnd
        throw Error("Private typing input lost focus before selection test")
    input.Value := "before old after"
    SendMessage(0xB1, 7, 10, input.Hwnd) ; EM_SETSEL
    sequence := DllCall("user32\GetClipboardSequenceNumber", "UInt")
    sender.Begin(99, target.Hwnd, "new", false, 2000, false)
    deadline := Ticks() + 2000
    while sender.active && Ticks() < deadline {
        if !WinActive(window) || ControlGetFocus(window) != input.Hwnd {
            sender.Cancel()
            throw Error("Private typing input lost focus; selection test aborted")
        }
        Sleep(5)
    }
    if sender.active || input.Value != "before new after"
        throw Error("Instant Type failed to replace the selected text")
    if DllCall("user32\GetClipboardSequenceNumber", "UInt") != sequence
        throw Error("Clipboard changed during the Instant Type selection test")
    FileAppend("PASS selection replacement without clipboard changes`n", "*")

    input.Value := ""
    other := Gui(, "SmallTalkAI focus-switch test")
    otherInput := other.AddEdit("w300")
    other.Show()
    if !WinWaitActive("ahk_id " . other.Hwnd, , 2)
        throw Error("Could not activate the private focus-switch control")
    cancellation := Typist(BenchmarkLog(), (*) => 0)
    cancellation.Begin(100, target.Hwnd, "Never type this into the other window", false, 2000, false)
    deadline := Ticks() + 2000
    while cancellation.active && Ticks() < deadline
        Sleep(5)
    if cancellation.active || input.Value != "" || otherInput.Value != ""
        throw Error("Focus-switch cancellation delivered text outside its target")
    FileAppend("PASS focus loss cancelled delivery`n", "*")
    other.Destroy()
    target.Destroy()
} catch Error as err {
    FileAppend(err.Message . "`n", "**")
    ExitApp(1)
}
