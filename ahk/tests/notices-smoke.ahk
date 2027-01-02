#Requires AutoHotkey v2.0
#SingleInstance Force
#Include ..\lib\Utils.ahk
#Include ..\lib\Notices.ahk
#Include ..\lib\ProcessSupervisor.ahk

class Log {
    lines := []
    Write(level, text, *) => this.lines.Push(level . ": " . text)
}
class Service {
    ready := true
    sent := []
    answer := true
    CallService(arguments, callback := "", *) {
        this.sent.Push(arguments)
        if IsObject(callback)
            callback.Call(Map("ok", this.answer, "message", "", "values", Map(), "events", []))
        return 1
    }
}
OnError((err, *) => (SmallTalkAIConsoleError("FAIL: " . err.Message . " " . err.Extra . " line " . err.Line), ExitApp(1)))
; Nothing is drawn on the user's screen.
class QuietNotices extends Notices {
    here := []
    ShowHere(text, level) => this.here.Push(text)
}

Assert(condition, message) {
    if condition
        return
    SmallTalkAIConsoleError("FAIL: " . message)
    ExitApp(1)
}

capture := Service(), written := Log(), told := QuietNotices(capture, written)
told.Tell('Could not "paste"', "warning")
Assert(capture.sent.Length = 1 && capture.sent[1] = "notice --level warning --text `"Could not 'paste'`"", "the service did not get the message: " . capture.sent[1])
Assert(told.here.Length = 0, "a message was shown twice")
capture.answer := false
told.Tell("refused")
Assert(told.here.Length = 1, "a message that the service refused was lost")
capture.ready := false
told.Tell("no service", "error")
Assert(capture.sent.Length = 2 && told.here.Length = 2, "a message without the service was lost")
Assert(written.lines.Length = 3, "a message is missing from the log")

Assert(Notices.ReadingTime("short", "info") = 2000 && Notices.ReadingTime("short", "error") = 6000, "a short message goes too soon")
long := ""
Loop 400
    long .= "a"
Assert(Notices.ReadingTime(long, "warning") = 10500, "a long message has no end")

Assert(ProcessSupervisor.RetryDelay(300, 1) = 300 && ProcessSupervisor.RetryDelay(300, 3) = 1200, "the first tries are late")
Assert(ProcessSupervisor.RetryDelay(300, 50) = 30000, "a broken service is started too often")
failing := 0
class NeverStarts extends ProcessSupervisor {
    __New(onFailing) {
        this.onFailing := onFailing, this.failures := 0
        this.startTimer := (*) => 0
    }
}
Failed() {
    global failing += 1
}
broken := NeverStarts(Failed)
Loop 8
    broken.StartAgain(300)
SetTimer(broken.startTimer, 0)
Assert(failing = 1, "a service that cannot start was told " . failing . " times")
SmallTalkAIConsoleLine("PASS: what the shell says always arrives, once")
ExitApp()
