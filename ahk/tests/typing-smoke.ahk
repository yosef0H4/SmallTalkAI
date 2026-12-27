#Requires AutoHotkey v2.0
#SingleInstance Force

#Include ..\lib\Utils.ahk
#Include ..\lib\Logging.ahk
#Include ..\lib\Typist.ahk

logger := ShellLog(A_Temp . "\smalltalkai-typing-smoke.log")
global FinishedSessions := Array()
; Behaves as if a key were held down, so nothing is ever typed into a real window.
class HeldTypist extends Typist {
    ReadyToDeliver() {
        SetTimer(this.timer, -25)
        return false
    }
}
typistInstance := HeldTypist(logger, Notice, DeliveryFinished)

Notice(text, level := "info") {
    SmallTalkAIConsoleLine("NOTICE[" . level . "]: " . text)
}

DeliveryFinished(sessionId) {
    global FinishedSessions
    FinishedSessions.Push(sessionId)
}

Fail(message, exitCode := 1) {
    SmallTalkAIConsoleError("FAIL: " . message)
    ExitApp(exitCode)
}

if typistInstance.active
    Fail("typist should start inactive")

; Inspect configured limits before the timer runs. No keys are injected.
limitTypist := HeldTypist(logger, Notice)
Critical("On")
for pair in [[1, 50], [49, 50], [850, 850], [1650, 1650], [2000, 2000], [4001, 4000]] {
    limitTypist.Begin(99, "x", true, pair[1], false)
    SetTimer(limitTypist.timer, 0)
    if limitTypist.typingSpeedWpm != pair[2]
        Fail("typing speed clamp failed for " . pair[1])
    if pair[1] = 2000 && limitTypist.TypingDelay("a", "b", "c") >= 15
        Fail("high typing speed should not be limited by the previous 15 ms floor")
    limitTypist.Cancel("bounds smoke")
}
Critical("Off")

; Check the chunk boundaries without sending input to a window.
prefix := ""
Loop (Typist.instantChunkUnits - 1)
    prefix .= "a"
for pair in [[prefix . "b", "tail"], [prefix, "🙂"], [prefix, "`r`n"]] {
    text := pair[1] . pair[2]
    chunk := Typist.InstantChunk(text, 1)
    if chunk != pair[1] || Typist.InstantChunk(text, StrLen(chunk) + 1) != pair[2]
        Fail("Instant typing split a UTF-16 pair or CRLF boundary")
}

if typistInstance.GetFinger("م") != "" || typistInstance.GetFinger("界") != "" || typistInstance.GetFinger("🙂") != ""
    Fail("non-Latin characters must use the language-neutral timing path")
if typistInstance.TransitionFactor("م", "ر") != 1.0
    Fail("non-Latin transitions must preserve Unicode with neutral timing")

typistInstance.Begin(1, "Unicode: مرحبا 世界 🙂 — safe typing", true, 50, true)
typistInstance.Begin(2, "Queued text", true, 50, true)
Sleep(150)

if !typistInstance.active || typistInstance.queue.Length != 1 || FinishedSessions.Length
    Fail("the text did not wait while a key was held")
typistInstance.CancelCurrent("first item")
typistInstance.StartNext()
if !typistInstance.active || typistInstance.sessionId != 2 || typistInstance.queue.Length
    Fail("the queued text did not start after the first one ended")
typistInstance.CancelCurrent("second item")
if FinishedSessions.Length != 2 || FinishedSessions[1] != 1 || FinishedSessions[2] != 2
    Fail("delivery completion callback did not cover active and queued sessions")

typistInstance.Cancel("test cleanup", false, true)
if typistInstance.queue.Length != 0
    Fail("typist queue was not cleared by Cancel()")

typistInstance.Begin(3, "Cancel me", false, 50, true)
typistInstance.Begin(4, "Queued cancel", false, 50, true)
typistInstance.Cancel("global cancel smoke", false, true)
if typistInstance.active
    Fail("typist should be inactive after explicit cancel")
if typistInstance.queue.Length != 0
    Fail("typist explicit cancel did not clear queue")
if FinishedSessions.Length != 4 || FinishedSessions[3] != 3 || FinishedSessions[4] != 4
    Fail("explicit cancel did not acknowledge every discarded delivery")

SmallTalkAIConsoleLine("PASS: typist queue/cancel headless smoke")
ExitApp(0)
