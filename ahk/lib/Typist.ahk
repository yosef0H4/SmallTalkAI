class Typist {
    static modifierKeys := ["LCtrl", "RCtrl", "LAlt", "RAlt", "LShift", "RShift", "LWin", "RWin"]
    static instantChunkUnits := 256

    __New(logger, onNotice, onFinished := "", onProgress := "") {
        this.logger := logger
        this.onNotice := onNotice
        this.onFinished := onFinished
        this.onProgress := onProgress
        this.lastProgress := ""
        this.active := false
        this.queue := Array()
        this.timer := ObjBindMethod(this, "Tick")
        this.clipboardBackup := ""
        this.pasteStage := 0
        this.pasteProbe := ""
        this.pasteExpected := ""
        this.pasteVerified := false
        ; Read-receipt paste: the transcript is published with delayed rendering, so
        ; Windows asks this script for the text (WM_RENDERFORMAT) at the moment the
        ; target actually reads the clipboard. The old clipboard is restored only
        ; after that read, so it can never be pasted in place of the transcript.
        ; Windows asks only once. When another program (a clipboard manager, a remote
        ; desktop) reads first, the target's own read stays unseen: the delivery then
        ; ends at once and the old clipboard comes back later, in the background.
        this.promiseText := ""
        this.promiseLost := false
        this.lastReceiptAt := 0
        this.readerPid := 0
        this.clipboardInUseAt := 0
        this.readByTarget := false
        this.injectedAt := 0
        this.publishedAt := 0
        this.lateBackup := ""
        this.lateTimer := ObjBindMethod(this, "RestoreLate")
        this.restoreTimeoutMs := Typist.restoreTimeoutMs
        OnMessage(0x0305, ObjBindMethod(this, "OnRenderFormat"))      ; WM_RENDERFORMAT
        OnMessage(0x0306, ObjBindMethod(this, "OnRenderAllFormats"))  ; WM_RENDERALLFORMATS
        OnMessage(0x0307, ObjBindMethod(this, "OnDestroyClipboard"))  ; WM_DESTROYCLIPBOARD
    }

    ; Restore after the last read once reads go quiet (Chromium probes, then reads).
    ; Only the instance that published the current promise answers clipboard messages.
    static promiseHolder := ""
    static receiptQuietMs := 200
    ; Without any read, restore after this long: the paste was lost or ignored.
    static restoreTimeoutMs := 8000
    ; Another program read the text, so nobody can say when the target does.
    static lateRestoreMs := 5000
    ; The target took nothing: say so, then stop waiting for it.
    static unreadNoticeMs := 1000
    static unreadLimitMs := 3000
    ; Another program holds the clipboard: say so, then type the text instead.
    static busyNoticeMs := 200
    static busyLimitMs := 3000
    ; Every change of the clipboard wakes the programs that watch it, and each opens it for a
    ; moment. Many apps try only once when they paste, so the shortcut waits for this much quiet.
    static settleQuietMs := 30
    ; Programs that keep reading do not hold the shortcut back for longer than this.
    static settleLimitMs := 300

    OnRenderFormat(wParam, lParam, msg, hwnd) {
        if hwnd != A_ScriptHwnd || this.promiseText == "" || Typist.promiseHolder !== this
            return
        if wParam = 13 {
            this.lastReceiptAt := A_TickCount
            this.readerPid := Typist.ClipboardUser()
            this.readByTarget := this.injectedAt && this.pasteStage = 1 && Typist.ReaderIsActiveApp()
        }
        if wParam = 13
            this.RenderPromise()
        return 0
    }

    OnRenderAllFormats(wParam, lParam, msg, hwnd) {
        if hwnd != A_ScriptHwnd || this.promiseText == "" || Typist.promiseHolder !== this
            return
        if DllCall("user32\OpenClipboard", "Ptr", A_ScriptHwnd, "Int") {
            if DllCall("user32\GetClipboardOwner", "Ptr") = A_ScriptHwnd
                this.RenderPromise()
            DllCall("user32\CloseClipboard")
        }
        return 0
    }

    OnDestroyClipboard(wParam, lParam, msg, hwnd) {
        if hwnd != A_ScriptHwnd || this.promiseText == "" || Typist.promiseHolder !== this
            return
        ; Someone emptied the clipboard: a newer copy wins over any restore.
        this.promiseText := ""
        this.promiseLost := true
        return 0
    }

    ; The program that has the clipboard open, or 0 when Windows does not say.
    static ClipboardUser() {
        holder := DllCall("user32\GetOpenClipboardWindow", "Ptr")
        pid := 0
        if holder
            DllCall("user32\GetWindowThreadProcessId", "Ptr", holder, "UInt*", &pid)
        return pid
    }

    static ReaderIsActiveApp() {
        active := 0
        DllCall("user32\GetWindowThreadProcessId", "Ptr", DllCall("user32\GetForegroundWindow", "Ptr"), "UInt*", &active)
        return active && Typist.ClipboardUser() = active
    }

    ; The clipboard is already open (the system opens it for WM_RENDERFORMAT).
    RenderPromise() {
        handle := this.AllocClipboardBlock(this.promiseText . "`0", (StrLen(this.promiseText) + 1) * 2)
        if handle && !DllCall("user32\SetClipboardData", "UInt", 13, "Ptr", handle, "Ptr")
            DllCall("kernel32\GlobalFree", "Ptr", handle, "Ptr")
    }

    ; Reading our own unrendered promise through A_Clipboard or ClipboardAll() from this
    ; process hangs, so render any outstanding promise before taking the next backup.
    SettleOutstandingPromise() {
        if this.PromiseOwned() && DllCall("user32\OpenClipboard", "Ptr", A_ScriptHwnd, "Int") {
            this.RenderPromise()
            DllCall("user32\CloseClipboard")
        }
        this.promiseText := ""
    }

    PromiseOwned() {
        return this.promiseText != "" && !this.promiseLost && Typist.promiseHolder == this && DllCall("user32\GetClipboardOwner", "Ptr") = A_ScriptHwnd
    }

    ; The text goes to whichever window is active when it is ready. `deliveryMode` may be
    ; a function, asked at that moment, because the way to paste depends on the app.
    Begin(sessionId, text, pacedTypingEnabled, typingSpeedWpm, trailingSpace, deliveryMode := "type", cleanClipboardOnPaste := true) {
        item := Map(
            "session_id", sessionId,
            "text", trailingSpace && text != "" ? text . " " : text,
            "paced_typing_enabled", !!pacedTypingEnabled,
            "typing_speed_wpm", Min(4000, Max(50, typingSpeedWpm + 0)),
            "delivery_mode", deliveryMode,
            "clean_clipboard_on_paste", !!cleanClipboardOnPaste
        )
        if this.active {
            this.queue.Push(item)
            this.logger.Write("info", "text-delivery queued chars=" . StrLen(item["text"]) . " queue_depth=" . this.queue.Length, sessionId)
            return
        }
        this.StartItem(item)
    }

    StartItem(item) {
        this.sessionId := item["session_id"]
        this.text := item["text"]
        this.textLength := StrLen(this.text)
        this.pacedTypingEnabled := item["paced_typing_enabled"]
        this.typingSpeedWpm := item["typing_speed_wpm"]
        this.chooseMode := item["delivery_mode"]
        this.deliveryMode := ""
        this.typeInstead := false
        this.clipboardBusySince := 0
        this.cleanClipboardOnPaste := item["clean_clipboard_on_paste"]
        this.offset := 1
        this.nextCharacterAt := 0
        this.burstFactor := 1.0
        this.burstRemaining := 0
        this.pasteStage := 0
        this.pasteClipboardSequence := 0
        this.clipboardBackup := ""
        this.pasteProbe := ""
        this.pasteExpected := ""
        this.pasteVerified := false
        this.injectedAt := 0
        this.active := true
        this.deliveryStartedAt := A_TickCount
        this.deliveryTimings := ""
        this.lastProgress := ""
        this.logger.Write("info", "text-delivery begin chars=" . this.textLength, this.sessionId)
        SetTimer(this.timer, -1)
    }

    StartNext() {
        if this.active || this.queue.Length = 0
            return
        this.StartItem(this.queue.RemoveAt(1))
    }

    Tick(*) {
        if !this.active
            return
        ; Once the paste shortcut is out, held keys change nothing.
        if this.pasteStage = 1 {
            this.WaitForRead()
            return
        }
        if this.offset = 1 && !this.typeInstead
            this.deliveryMode := this.ModeNow()
        ; The active app changed while the clipboard settled, and this one is not pasted into.
        if this.pasteStage = 2 && (this.deliveryMode = "type" || this.deliveryMode = "clipboard") {
            this.RestoreClipboardIfOwned()
            this.pasteStage := 0
        }
        ; Let Abort run between chunks while the send and offset update stay together.
        if this.deliveryMode = "type" && !this.pacedTypingEnabled
            Critical("On")
        if !this.ReadyToDeliver()
            return
        if this.deliveryMode = "type" || !this.clipboardBusySince
            this.ReportProgress(this.deliveryMode = "type" ? "typing" : "preparing-clipboard")
        if this.deliveryMode = "type"
            this.TickType()
        else
            this.TickPaste()
    }

    ModeNow() {
        mode := IsObject(this.chooseMode) ? this.chooseMode.Call() : this.chooseMode
        switch mode {
            case "clipboard", "smart_paste", "paste_shift_insert", "paste_ctrl_v", "paste_ctrl_shift_v": return mode
        }
        return "type"
    }

    ReadyToDeliver() {
        ; While windows change, Windows can have no active one for a moment.
        if !WinActive("A") && A_TickCount - this.deliveryStartedAt < 1000 {
            SetTimer(this.timer, -25)
            return false
        }
        if this.AnyPhysicalModifierDown() {
            this.nextCharacterAt := 0
            this.ReportProgress("waiting-for-keys")
            SetTimer(this.timer, -25)
            return false
        }
        return true
    }

    ReportProgress(phase) {
        if this.lastProgress = phase
            return
        this.lastProgress := phase
        this.RecordTiming("phase_" . phase, this.deliveryStartedAt)
        if IsObject(this.onProgress)
            this.onProgress.Call(this.sessionId, phase)
    }

    RecordTiming(name, startedAt) {
        ; Keep measurements in memory. One completion log avoids filesystem
        ; work between clipboard publication and key injection.
        this.deliveryTimings .= " " . name . "_ms=" . (A_TickCount - startedAt)
    }
    TickType() {
        if this.offset > this.textLength {
            this.CompleteCurrent()
            return
        }
        if !this.pacedTypingEnabled {
            try {
                if this.offset = 1 && this.TryInstantEdit() {
                    this.CompleteCurrent()
                    return
                }
                if !this.active || !this.ReadyToDeliver()
                    return
                chunk := Typist.InstantChunk(this.text, this.offset)
                SendText(chunk)
            }
            catch Error as err {
                this.CancelCurrent("Instant typing failed: " . err.Message, "notice.typingStopped")
                this.StartNext()
                return
            }
            this.offset += StrLen(chunk)
            if this.offset <= this.textLength
                SetTimer(this.timer, -1)
            else
                this.CompleteCurrent()
            return
        }
        now := DllCall("GetTickCount64", "UInt64")
        if !this.nextCharacterAt || now - this.nextCharacterAt > 50
            this.nextCharacterAt := now
        ; Timer callbacks can arrive several character intervals late. Send
        ; the due characters, checking for held keys before each one.
        Loop 8 {
            if this.nextCharacterAt > DllCall("GetTickCount64", "UInt64")
                break
            if A_Index > 1 && (!this.active || !this.ReadyToDeliver())
                return
            currentChar := SubStr(this.text, this.offset, 1)
            try SendText(currentChar)
            catch Error as err {
                this.CancelCurrent("SendText failed: " . err.Message, "notice.typingStopped")
                this.StartNext()
                return
            }
            previousChar := this.offset > 1 ? SubStr(this.text, this.offset - 1, 1) : ""
            this.offset += 1
            if this.offset > this.textLength {
                this.CompleteCurrent()
                return
            }
            nextChar := SubStr(this.text, this.offset, 1)
            this.nextCharacterAt += this.TypingDelay(previousChar, currentChar, nextChar)
        }
        SetTimer(this.timer, -Max(1, this.nextCharacterAt - DllCall("GetTickCount64", "UInt64")))
    }

    static InstantChunk(text, offset) {
        ; Leave room for SendInput's key events and keep UTF-16 pairs and CRLF together.
        units := Typist.instantChunkUnits
        chunk := SubStr(text, offset, units)
        if StrLen(chunk) < units
            return chunk
        last := SubStr(chunk, -1)
        value := Ord(last)
        if (value >= 0xD800 && value <= 0xDBFF) || (last = "`r" && SubStr(text, offset + units, 1) = "`n")
            return SubStr(chunk, 1, units - 1)
        return chunk
    }
    TryInstantEdit() {
        ; Use selection replacement only for a plain, writable Unicode Win32
        ; Edit. Keep simulated keys for other controls and for actual control keys.
        if RegExMatch(this.text, "[\r\n\t\x08]")
            return false
        if !this.ReadyToDeliver()
            return false
        window := "ahk_id " . WinActive("A")
        try {
            control := ControlGetFocus(window)
            if !control || WinGetClass("ahk_id " . control) != "Edit"
                return false
            ; ES_UPPERCASE, ES_LOWERCASE, ES_PASSWORD, ES_READONLY, ES_NUMBER.
            if WinGetStyle("ahk_id " . control) & 0x2838
                return false
            if !DllCall("user32\IsWindowUnicode", "Ptr", control) || !DllCall("user32\IsWindowEnabled", "Ptr", control)
                return false
        }
        catch
            return false
        EditPaste(this.text, control)
        return true
    }

    TypingDelay(previousChar, currentChar, nextChar) {
        baseDelay := 12000 / Max(this.typingSpeedWpm, 1)
        if this.burstRemaining <= 0 {
            this.burstFactor := Random(0.93, 1.07)
            this.burstRemaining := Random(4, 11)
        }
        this.burstRemaining -= 1
        jitter := (Random(0.82, 1.18) + Random(0.82, 1.18) + Random(0.82, 1.18)) / 3
        delay := baseDelay * this.burstFactor * jitter
        delay *= this.TransitionFactor(currentChar, nextChar)
        delay *= this.BoundaryFactor(previousChar, currentChar)
        return Round(Max(delay, 1))
    }

    TransitionFactor(previousChar, currentChar) {
        previousFinger := this.GetFinger(previousChar)
        currentFinger := this.GetFinger(currentChar)
        if previousFinger = "" || currentFinger = ""
            return 1.0
        if StrLower(previousChar) = StrLower(currentChar)
            return Random(0.78, 0.90)
        if SubStr(previousFinger, 1, 1) != SubStr(currentFinger, 1, 1)
            return Random(0.86, 0.96)
        if previousFinger = currentFinger
            return Random(1.10, 1.25)
        return Random(0.98, 1.08)
    }

    BoundaryFactor(previousChar, currentChar) {
        if currentChar = "`n"
            return Random(1.70, 2.30)
        if currentChar = "`t"
            return Random(1.15, 1.40)
        if currentChar = " " {
            if InStr(".!?", previousChar)
                return Random(1.55, 2.15)
            if InStr(",;:", previousChar)
                return Random(1.15, 1.45)
            return Random(0.96, 1.08)
        }
        return 1.0
    }

    GetFinger(char) {
        if char = ""
            return ""
        char := StrLower(char)
        for entry in [["qaz", "L1"], ["wsx", "L2"], ["edc", "L3"], ["rfvtgb", "L4"], ["yuhjnm", "R4"], ["ik", "R3"], ["ol", "R2"], ["p", "R1"]] {
            if InStr(entry[1], char)
                return entry[2]
        }
        return ""
    }

    TickPaste() {
        if this.text == "" {
            this.CompleteCurrent("skipped_empty")
            return
        }
        operationSession := this.sessionId
        if this.pasteStage = 2 {
            this.PasteWhenQuiet()
            return
        }
        if this.pasteStage = 0 {
            ; Clipboard mode waits too: A_Clipboard gives up after one second.
            if !this.ClipboardIsFree() {
                this.ClipboardBusy("in use by " . this.busyApp, this.busyApp)
                return
            }
            try {
                if this.deliveryMode = "clipboard" {
                    A_Clipboard := this.text
                    clipboardSequence := DllCall("user32\GetClipboardSequenceNumber", "UInt")
                    if !ClipWait(1)
                        throw Error("clipboard text did not become available")
                    if !this.active || this.sessionId != operationSession
                        return
                    if DllCall("user32\GetClipboardSequenceNumber", "UInt") != clipboardSequence || !(A_Clipboard == this.text)
                        throw Error("clipboard changed before clipboard delivery completed")
                    this.CompleteCurrent()
                    return
                }
                stageStarted := A_TickCount
                ; The text from the last delivery is still there: keep the copy that was
                ; waiting to come back, not that text.
                this.clipboardBackup := this.TakeLateBackup()
                if !IsObject(this.clipboardBackup) {
                    this.SettleOutstandingPromise()
                    this.clipboardBackup := ClipboardAll()
                }
                this.RecordTiming("clipboard_backup", stageStarted)
                stageStarted := A_TickCount
                if this.cleanClipboardOnPaste {
                    clipboardSequence := this.PublishCleanClipboardText(this.text, operationSession)
                    if !this.active || this.sessionId != operationSession
                        return
                    this.pasteClipboardSequence := clipboardSequence
                } else {
                    A_Clipboard := this.text
                    this.pasteClipboardSequence := DllCall("user32\GetClipboardSequenceNumber", "UInt")
                    if !ClipWait(1)
                        throw Error("clipboard text did not become available")
                }
                if !this.active || this.sessionId != operationSession
                    return
                this.RecordTiming("clipboard_publication", stageStarted)
                this.publishedAt := A_TickCount
                this.clipboardInUseAt := 0
                this.pasteStage := 2
                SetTimer(this.timer, -10)
            } catch Error as err
                this.PasteFailed(operationSession, err)
        }
    }

    ; The text is on the clipboard. Press the paste shortcut once the programs that watch
    ; the clipboard have let go of it, because the app finds it locked until then.
    PasteWhenQuiet() {
        operationSession := this.sessionId
        try {
            waited := A_TickCount - this.publishedAt
            if !this.ClipboardIsFree() {
                if waited >= Typist.settleLimitMs
                    throw Error("in use by " . this.busyApp)
                this.clipboardInUseAt := A_TickCount
                SetTimer(this.timer, -10)
                return
            }
            quiet := A_TickCount - Max(this.publishedAt, this.lastReceiptAt, this.clipboardInUseAt)
            if quiet < Typist.settleQuietMs && waited < Typist.settleLimitMs {
                SetTimer(this.timer, -10)
                return
            }
            this.RecordTiming("clipboard_settle", this.publishedAt)
            ; Reading the promised text here would render it early and hide the
            ; target's read, so check ownership and availability instead.
            if !this.ClipboardStillOurs()
                throw Error("clipboard changed before paste")
            stageStarted := A_TickCount
            this.pasteProbe := this.CaptureEditPasteProbe(WinActive("A"), this.text)
            this.RecordTiming("paste_probe", stageStarted)
            this.pasteExpected := IsObject(this.pasteProbe) ? this.pasteProbe["expected"] : ""
            if !this.active || this.sessionId != operationSession
                return
            if !this.ClipboardStillOurs()
                throw Error("clipboard changed before the paste shortcut")
            ; Mark before injecting: cancellation after this point must retain
            ; the temporary clipboard unless a standard Edit proves insertion.
            this.pasteStage := 1
            this.injectedAt := A_TickCount
            this.ReportProgress("pasting")
            stageStarted := A_TickCount
            if this.deliveryMode = "paste_shift_insert"
                SendEvent("{Shift down}{Insert}{Shift up}")
            else if this.deliveryMode = "paste_ctrl_shift_v"
                Send("^+v")
            else
                Send("^v")
            this.RecordTiming("paste_injection", stageStarted)
            this.pasteDeadline := A_TickCount + 3000
            SetTimer(this.timer, -25)
            return
        } catch Error as err
            this.PasteFailed(operationSession, err)
    }

    PasteFailed(operationSession, err) {
        if !this.active || this.sessionId != operationSession
            return
        ; Nothing was pasted. The next try takes this copy again.
        if this.cleanClipboardOnPaste && this.PromiseOwned() && IsObject(this.clipboardBackup)
            this.RestoreLater(Typist.lateRestoreMs)
        this.clipboardBackup := ""
        this.pasteStage := 0
        this.ClipboardBusy(err.Message)
    }

    ; True when the clipboard can be opened now. Never blocks.
    ClipboardIsFree() {
        if DllCall("user32\OpenClipboard", "Ptr", A_ScriptHwnd, "Int") {
            DllCall("user32\CloseClipboard")
            return true
        }
        this.busyApp := ""
        try this.busyApp := ProcessGetName(Typist.ClipboardUser())
        return false
    }

    ; Another program holds or changes the clipboard. Try again for a while and say why,
    ; then type the text, so it arrives anyway.
    ClipboardBusy(reason, app := "") {
        if !this.clipboardBusySince {
            this.clipboardBusySince := A_TickCount
            this.logger.Write("warning", "paste is waiting for the clipboard: " . reason, this.sessionId)
        }
        waited := A_TickCount - this.clipboardBusySince
        if waited >= Typist.busyNoticeMs
            this.ReportProgress("clipboard-busy")
        if waited >= Typist.busyLimitMs {
            ; Typed line breaks and tabs would press Enter and Tab in the app.
            if this.deliveryMode = "clipboard" || RegExMatch(this.text, "[\r\n\t\x08]") {
                if app != ""
                    this.CancelCurrent("Paste failed: " . reason, "notice.pasteBusy", Map("app", RegExReplace(app, "i)\.exe$")))
                else
                    this.CancelCurrent("Paste failed: " . reason, "notice.pasteBlocked")
                this.StartNext()
                return
            }
            this.logger.Write("warning", "typing instead of pasting: " . reason, this.sessionId)
            this.typeInstead := true
            this.deliveryMode := "type"
        }
        SetTimer(this.timer, -25)
    }

    ; After the paste shortcut: wait until the app has the text, then end the delivery.
    WaitForRead() {
        waited := A_TickCount - this.injectedAt
        this.ReportProgress(waited >= Typist.unreadNoticeMs && !this.lastReceiptAt ? "app-not-ready" : "waiting-for-paste")
        if IsObject(this.pasteProbe) && !this.pasteVerified {
            currentText := this.ReadEditText(this.pasteProbe["hwnd"])
            if IsObject(currentText) && currentText["ok"] && currentText["text"] == this.pasteExpected
                this.pasteVerified := true
        }
        if this.cleanClipboardOnPaste {
            if this.promiseLost {
                ; A newer copy owns the clipboard: never restore, but still let a
                ; verifiable target finish its paste before the next item starts.
                this.clipboardBackup := ""
                if !this.pasteVerified && IsObject(this.pasteProbe) && A_TickCount < this.pasteDeadline {
                    SetTimer(this.timer, -25)
                    return
                }
                ; The app may have read the text before someone copied something else.
                taken := this.lastReceiptAt || this.pasteVerified
                this.CompleteCurrent("clipboard_replaced", taken ? "" : "notice.pasteReplaced")
                return
            }
            if this.lastReceiptAt && A_TickCount - Max(this.lastReceiptAt, this.injectedAt) >= Typist.receiptQuietMs {
                if this.pasteVerified || this.readByTarget {
                    this.RestoreClipboardIfOwned(true)
                    this.CompleteCurrent(this.pasteVerified ? "confirmed" : "read_by_target")
                } else {
                    this.RestoreLater(Typist.lateRestoreMs)
                    reader := "unknown"
                    try reader := ProcessGetName(this.readerPid)
                    this.deliveryTimings .= " reader=" . reader
                    this.CompleteCurrent("read_by_other_app")
                }
                return
            }
            if waited >= Min(Typist.unreadLimitMs, this.restoreTimeoutMs) {
                this.logger.Write("warning", "the app never read the clipboard; the old one comes back later", this.sessionId)
                this.RestoreLater(Max(1, this.restoreTimeoutMs - waited))
                this.CompleteCurrent("unread", "notice.pasteUnread")
                return
            }
            SetTimer(this.timer, -25)
            return
        }
        if this.pasteVerified {
            this.CompleteCurrent("confirmed")
            return
        }
        if IsObject(this.pasteProbe) && A_TickCount < this.pasteDeadline {
            SetTimer(this.timer, -25)
            return
        }
        this.CompleteCurrent("submitted_unverified")
    }

    ClipboardStillOurs() {
        if this.cleanClipboardOnPaste
            return this.PromiseOwned() && DllCall("user32\IsClipboardFormatAvailable", "UInt", 13, "Int")
        return DllCall("user32\GetClipboardSequenceNumber", "UInt") = this.pasteClipboardSequence && A_Clipboard == this.text
    }

    ; Publishes Unicode text and Windows clipboard-history exclusion markers in
    ; one clipboard transaction. SetClipboardData takes ownership of successful
    ; movable HGLOBAL handles; failed handles remain ours to free.
    PublishCleanClipboardText(text, operationSession) {
        formats := Map()
        formats[DllCall("user32\RegisterClipboardFormatW", "Str", "ExcludeClipboardContentFromMonitorProcessing", "UInt")] := this.AllocClipboardDword(0)
        formats[DllCall("user32\RegisterClipboardFormatW", "Str", "CanIncludeInClipboardHistory", "UInt")] := this.AllocClipboardDword(0)
        formats[DllCall("user32\RegisterClipboardFormatW", "Str", "CanUploadToCloudClipboard", "UInt")] := this.AllocClipboardDword(0)
        ; Read aloud never reads our own paste, even when it may read private copies.
        formats[DllCall("user32\RegisterClipboardFormatW", "Str", "SmallTalkAI Paste", "UInt")] := this.AllocClipboardDword(0)
        for format, handle in formats {
            if !format || !handle {
                this.FreeClipboardBlocks(formats)
                throw Error("unable to allocate clipboard text or history markers")
            }
        }
        try {
            Loop 10 {
                if !this.active || this.sessionId != operationSession
                    throw Error("paste cancelled before clipboard publication")
                priorCritical := A_IsCritical
                Critical("On")
                opened := false
                try {
                    ; Recheck after entering Critical so an older operation
                    ; cannot publish after a newer session supersedes it.
                    if !this.active || this.sessionId != operationSession
                        throw Error("paste cancelled before clipboard publication")
                    if DllCall("user32\OpenClipboard", "Ptr", A_ScriptHwnd, "Int") {
                        opened := true
                        if !DllCall("user32\EmptyClipboard", "Int")
                            throw Error("unable to empty clipboard")
                        ; NULL data = delayed rendering: Windows asks for the text on read.
                        this.promiseText := text
                        Typist.promiseHolder := this
                        this.promiseLost := false
                        this.lastReceiptAt := 0
                        this.readByTarget := false
                        this.publishedAt := A_TickCount
                        DllCall("user32\SetClipboardData", "UInt", 13, "Ptr", 0, "Ptr")
                        if !DllCall("user32\IsClipboardFormatAvailable", "UInt", 13, "Int")
                            throw Error("unable to publish the transcript")
                        for format, handle in formats {
                            if !DllCall("user32\SetClipboardData", "UInt", format, "Ptr", handle, "Ptr")
                                throw Error("unable to publish clipboard format " . format)
                            formats[format] := 0
                        }
                        DllCall("user32\CloseClipboard")
                        opened := false
                        return DllCall("user32\GetClipboardSequenceNumber", "UInt")
                    }
                } finally {
                    if opened
                        DllCall("user32\CloseClipboard")
                    Critical(priorCritical)
                }
                Sleep(10)
            }
            throw Error("clipboard remained busy")
        } finally {
            this.FreeClipboardBlocks(formats)
        }
    }

    AllocClipboardBlock(value, byteCount) {
        handle := DllCall("kernel32\GlobalAlloc", "UInt", 0x42, "UPtr", byteCount, "Ptr") ; GMEM_MOVEABLE | GMEM_ZEROINIT
        if !handle
            return 0
        pointer := DllCall("kernel32\GlobalLock", "Ptr", handle, "Ptr")
        if !pointer {
            DllCall("kernel32\GlobalFree", "Ptr", handle, "Ptr")
            return 0
        }
        StrPut(value, pointer, byteCount // 2, "UTF-16")
        DllCall("kernel32\GlobalUnlock", "Ptr", handle)
        return handle
    }

    AllocClipboardDword(value) {
        handle := DllCall("kernel32\GlobalAlloc", "UInt", 0x42, "UPtr", 4, "Ptr") ; GMEM_MOVEABLE | GMEM_ZEROINIT
        if !handle
            return 0
        pointer := DllCall("kernel32\GlobalLock", "Ptr", handle, "Ptr")
        if !pointer {
            DllCall("kernel32\GlobalFree", "Ptr", handle, "Ptr")
            return 0
        }
        NumPut("UInt", value, pointer)
        DllCall("kernel32\GlobalUnlock", "Ptr", handle)
        return handle
    }

    FreeClipboardBlocks(formats) {
        for _, handle in formats {
            if handle
                DllCall("kernel32\GlobalFree", "Ptr", handle, "Ptr")
        }
    }

    ; `problem`: the id of what to tell the user, if the text may not have arrived.
    CompleteCurrent(outcome := "success", problem := "") {
        this.logger.Write("info", "text-delivery " . outcome . " mode=" . this.deliveryMode . " elapsed_ms=" . (A_TickCount - this.deliveryStartedAt) . this.deliveryTimings, this.sessionId)
        completedSession := this.sessionId
        this.active := false
        this.pasteStage := 0
        this.clipboardBackup := ""
        this.NotifyFinished(completedSession)
        this.TellProblem(problem)
        this.StartNext()
    }

    TellProblem(id, args := "") {
        if id != "" && IsObject(this.onNotice)
            this.onNotice.Call(id, IsObject(args) ? args : Map())
    }

    ; `afterPaste`: the target has read the transcript (or never will), so the
    ; previous clipboard may come back. Before injection a restore is always safe.
    RestoreClipboardIfOwned(afterPaste := false) {
        if !IsObject(this.clipboardBackup)
            return
        if !this.cleanClipboardOnPaste {
            ; The clipboard option is off: the transcript stays on the clipboard.
            this.clipboardBackup := ""
            return
        }
        if this.pasteStage = 1 && !afterPaste && !this.readByTarget && !this.pasteVerified {
            ; Cancelled before the app took the text. It may still do so.
            this.RestoreLater(Typist.lateRestoreMs)
            return
        }
        if this.PromiseOwned() {
            try {
                stageStarted := A_TickCount
                this.promiseText := ""
                A_Clipboard := this.clipboardBackup
                this.RecordTiming("clipboard_restore", stageStarted)
            }
            catch Error as err
                this.logger.Write("warning", "clipboard restore failed: " . err.Message, this.sessionId)
        } else {
            this.logger.Write("warning", "clipboard changed during paste; skipped restore", this.sessionId)
        }
        this.clipboardBackup := ""
    }

    ; Bring the old clipboard back without holding up the next text.
    RestoreLater(delayMs) {
        this.lateBackup := this.clipboardBackup
        this.clipboardBackup := ""
        SetTimer(this.lateTimer, -delayMs)
    }

    RestoreLate() {
        backup := this.TakeLateBackup()
        if !IsObject(backup)
            return
        try {
            A_Clipboard := backup
            this.promiseText := ""
        }
        catch Error as err {
            this.logger.Write("warning", "clipboard restore failed, trying again: " . err.Message)
            this.lateBackup := backup
            SetTimer(this.lateTimer, -500)
        }
    }

    ; The waiting copy, or "" when there is none or someone copied something newer.
    TakeLateBackup() {
        SetTimer(this.lateTimer, 0)
        backup := this.lateBackup
        this.lateBackup := ""
        return this.PromiseOwned() ? backup : ""
    }

    CancelCurrent(reason := "text delivery cancelled", problem := "", args := "") {
        if !this.active
            return
        SetTimer(this.timer, 0)
        if this.pasteStage = 0
            this.RestoreClipboardIfOwned()
        else {
            if IsObject(this.pasteProbe) {
                currentText := this.ReadEditText(this.pasteProbe["hwnd"])
                if IsObject(currentText) && currentText["ok"] && currentText["text"] == this.pasteExpected
                    this.pasteVerified := true
            }
            ; Restore only when the target has already read the transcript.
            this.RestoreClipboardIfOwned()
        }
        this.logger.Write("warning", reason . " elapsed_ms=" . (A_TickCount - this.deliveryStartedAt) . this.deliveryTimings, this.sessionId)
        cancelledSession := this.sessionId
        this.active := false
        this.pasteStage := 0
        this.NotifyFinished(cancelledSession)
        this.TellProblem(problem, args)
    }

    Cancel(reason := "text delivery cancelled", clearQueue := true) {
        this.CancelCurrent(reason)
        if clearQueue && this.queue.Length {
            this.logger.Write("warning", "text-delivery queue cleared count=" . this.queue.Length)
            for item in this.queue
                this.NotifyFinished(item["session_id"])
            this.queue := Array()
        }
    }

    NotifyFinished(sessionId) {
        if IsObject(this.onFinished)
            this.onFinished.Call(sessionId)
    }

    AnyPhysicalModifierDown() {
        for key in Typist.modifierKeys {
            if GetKeyState(key, "P")
                return true
        }
        return false
    }

    CaptureEditPasteProbe(hwnd, insertText) {
        try focusedControl := ControlGetFocus("ahk_id " . hwnd)
        catch
            return ""
        if focusedControl = ""
            return ""
        try focusedHwnd := ControlGetHwnd(focusedControl, "ahk_id " . hwnd)
        catch
            return ""
        className := Buffer(512, 0)
        if !DllCall("user32\GetClassNameW", "Ptr", focusedHwnd, "Ptr", className, "Int", 256, "Int") || StrGet(className, "UTF-16") != "Edit"
            return ""
        style := DllCall("user32\GetWindowLongPtrW", "Ptr", focusedHwnd, "Int", -16, "Ptr")
        if style & 0x20 ; ES_PASSWORD
            return ""
        current := this.ReadEditText(focusedHwnd)
        if !IsObject(current) || !current["ok"]
            return ""
        startPos := Buffer(4, 0), endPos := Buffer(4, 0), result := Buffer(A_PtrSize, 0)
        if !this.SendMessageBounded(focusedHwnd, 0x00B0, startPos.Ptr, endPos.Ptr, result.Ptr) ; EM_GETSEL
            return ""
        start := NumGet(startPos, 0, "UInt"), finish := NumGet(endPos, 0, "UInt")
        normalized := StrReplace(insertText, "`r`n", "`n")
        normalized := StrReplace(normalized, "`n", "`r`n")
        expected := SubStr(current["text"], 1, start) . normalized . SubStr(current["text"], finish + 1)
        ; An unchanged value is not evidence that the target consumed a paste.
        if expected == current["text"]
            return ""
        return Map("hwnd", focusedHwnd, "expected", expected)
    }

    ReadEditText(hwnd) {
        lengthResult := Buffer(A_PtrSize, 0)
        if !this.SendMessageBounded(hwnd, 0x000E, 0, 0, lengthResult.Ptr) ; WM_GETTEXTLENGTH
            return Map("ok", false, "text", "")
        length := NumGet(lengthResult, 0, "Ptr")
        if length > 65535
            return Map("ok", false, "text", "")
        textBuffer := Buffer((length + 1) * 2, 0), copied := Buffer(A_PtrSize, 0)
        if !this.SendMessageBounded(hwnd, 0x000D, length + 1, textBuffer.Ptr, copied.Ptr) ; WM_GETTEXT
            return Map("ok", false, "text", "")
        return Map("ok", true, "text", StrGet(textBuffer, NumGet(copied, 0, "Ptr"), "UTF-16"))
    }

    SendMessageBounded(hwnd, message, wParam, lParam, resultPtr) {
        ; A busy target must not freeze hotkeys/cancellation for a full second
        ; per probe. On timeout retain the transcript clipboard, as for other
        ; unverified controls; never restore it before consumption is confirmed.
        return !!DllCall("user32\SendMessageTimeoutW", "Ptr", hwnd, "UInt", message, "UPtr", wParam, "Ptr", lParam, "UInt", 0x2, "UInt", 100, "Ptr", resultPtr, "Ptr")
    }
}
