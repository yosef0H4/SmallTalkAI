; Tells the user what the shell knows and the service does not, such as why a text did not arrive.
class Notices {
    ; At least this long, and longer for a long text. The same times as in the app's tooltip.
    static minimumMs := Map("info", 2000, "warning", 4500, "error", 6000)
    static msPerLetter := 70

    __New(ipc, logger) {
        this.ipc := ipc
        this.logger := logger
        this.hideTimer := ObjBindMethod(this, "Hide")
    }

    Tell(text, level := "info") {
        this.logger.Write(level, text)
        if this.ipc.ready
            this.ipc.CallService("notice --level " . level . " --text " . SmallTalkAIQuote(StrReplace(text, Chr(34), "'")), ObjBindMethod(this, "Shown", text, level))
        else
            this.ShowHere(text, level)
    }

    Shown(text, level, response) {
        if !response["ok"]
            this.ShowHere(text, level)
    }

    ; The app's tooltip belongs to the service. Without the service this is all there is.
    ShowHere(text, level) {
        ToolTip(text)
        SetTimer(this.hideTimer, -Notices.ReadingTime(text, level))
    }

    Hide() {
        ToolTip()
    }

    static ReadingTime(text, level) {
        return Max(Notices.minimumMs.Get(level, 2000), Min(StrLen(text), 150) * Notices.msPerLetter)
    }
}
