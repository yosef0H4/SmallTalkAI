class IpcClient {
    __New(ctlExe, stateFile, token, eventHandler, logger, onLinked := "") {
        this.ctlExe := ctlExe
        this.stateFile := stateFile
        this.token := token
        this.eventHandler := eventHandler
        this.logger := logger
        this.onLinked := onLinked
        ; Capture opens a direct window-message link when it starts. Commands, answers and
        ; service events then need no helper process, and nothing polls while idle.
        ; Launching smalltalkai-ctl remains the way in whenever the link is not there.
        this.link := 0
        this.requests := Map()
        this.requestId := 0
        this.inbox := Array()
        this.inboxTimer := ObjBindMethod(this, "HandleInbox")
        this.copyDataCallback := ObjBindMethod(this, "ReceiveMessage")
        OnMessage(0x4A, this.copyDataCallback)
        this.jobs := Map()
        this.latestSeq := 0
        this.pollInFlight := false
        this.ready := false
        this.useLongPoll := true
        this.pollJobsTimer := ObjBindMethod(this, "PollJobs")
        this.pollEventsTimer := ObjBindMethod(this, "PollEvents")
        this.pollResponseCallback := ObjBindMethod(this, "HandlePollResponse")
        this.retryTimer := ObjBindMethod(this, "RetryPing")
        ; Poll helper jobs only while work exists. A recurring idle timer used to
        ; wake the interpreter 20 times per second even when there was nothing
        ; to inspect. One-shot scheduling is both cheaper at idle and quicker
        ; for hotkey-triggered start/stop acknowledgements.
        SetTimer(this.pollEventsTimer, -1)
    }


    ResetServiceSession(token) {
        this.CloseLink()
        for pid, job in this.jobs {
            if ProcessExist(pid)
                try ProcessClose(pid)
            try FileDelete(job["path"])
        }
        this.jobs := Map()
        this.token := token
        this.latestSeq := 0
        this.pollInFlight := false
        this.ready := false
        this.useLongPoll := true
        SetTimer(this.retryTimer, 0)
    }

    Stop() {
        this.CloseLink()
        OnMessage(0x4A, this.copyDataCallback, 0)
        SetTimer(this.inboxTimer, 0)
        SetTimer(this.pollJobsTimer, 0)
        SetTimer(this.pollEventsTimer, 0)
        SetTimer(this.retryTimer, 0)
        for pid, job in this.jobs {
            if ProcessExist(pid)
                try ProcessClose(pid)
            try FileDelete(job["path"])
        }
        this.jobs := Map()
        this.pollInFlight := false
        this.ready := false
    }

    CallService(arguments, callback := "", kind := "command") {
        if kind != "events" && this.SendLinked(arguments, callback)
            return this.requestId
        output := SmallTalkAITempFile("ctl")
        command := SmallTalkAIQuote(this.ctlExe) . " --state-file " . SmallTalkAIQuote(this.stateFile) . " --token " . SmallTalkAIQuote(this.token) . " --output " . SmallTalkAIQuote(output) . " " . arguments
        try {
            Run(command, A_ScriptDir, "Hide", &pid)
            this.jobs[pid] := Map("path", output, "callback", callback, "kind", kind, "started", A_TickCount, "missing_since", 0)
            SetTimer(this.pollJobsTimer, -1)
            return pid
        } catch Error as err {
            if kind = "events"
                this.pollInFlight := false
            this.logger.Write("error", "smalltalkai-ctl launch failed: " . err.Message)
            response := TabProtocol.ErrorResponse(err.Message)
            if IsObject(callback)
                callback.Call(response)
            return 0
        }
    }

    CloseLink() {
        this.link := 0
        this.requests := Map()
        this.inbox := Array()
    }

    ; False when capture has no link or did not take the message; nothing happened then.
    SendLinked(arguments, callback := "") {
        if !this.link
            return false
        this.requestId += 1
        id := this.requestId
        ; Registered first: the answer can arrive while the message is still being sent.
        if IsObject(callback)
            this.requests[id] := Map("callback", callback, "started", A_TickCount)
        message := this.token . "`n" . (IsObject(callback) ? id : 0) . "`t" . arguments
        body := Buffer(StrPut(message, "UTF-8"))
        size := StrPut(message, body, "UTF-8") - 1
        data := Buffer(3 * A_PtrSize, 0)
        NumPut("UPtr", 0x53544B43, data, 0)
        NumPut("UInt", size, data, A_PtrSize)
        NumPut("Ptr", body.Ptr, data, 2 * A_PtrSize)
        accepted := 0
        sent := DllCall("user32\SendMessageTimeoutW", "Ptr", this.link, "UInt", 0x4A, "Ptr", A_ScriptHwnd, "Ptr", data, "UInt", 0, "UInt", 1000, "UPtr*", &accepted, "Ptr")
        if sent && accepted = 1
            return true
        if this.requests.Has(id)
            this.requests.Delete(id)
        if !DllCall("user32\IsWindow", "Ptr", this.link, "Int")
            this.link := 0
        this.logger.Write("warning", "direct capture link did not take a command")
        return false
    }

    ReceiveMessage(wParam, lParam, msg, hwnd) {
        if NumGet(lParam, 0, "UPtr") != 0x53544B45
            return
        body := StrGet(NumGet(lParam, 2 * A_PtrSize, "Ptr"), NumGet(lParam, A_PtrSize, "UInt"), "UTF-8")
        parts := StrSplit(body, "`n", , 3)
        if parts.Length != 3 || parts[1] !== this.token
            return
        opened := !this.link
        this.link := wParam
        this.inbox.Push([parts[2], parts[3]])
        ; Capture waits for this answer, so the work happens afterwards.
        SetTimer(this.inboxTimer, -1)
        if opened && IsObject(this.onLinked)
            SetTimer(this.onLinked, -1)
        return 1
    }

    HandleInbox(*) {
        while this.inbox.Length {
            item := this.inbox.RemoveAt(1)
            response := TabProtocol.ParseResponse(item[2])
            if item[1] = "events" {
                this.HandleEvents(response)
                continue
            }
            id := item[1] + 0
            if !this.requests.Has(id)
                continue
            callback := this.requests.Delete(id)["callback"]
            try callback.Call(response)
            catch Error as err
                this.logger.Write("error", "IPC callback failed: " . err.Message)
        }
    }

    ; Called by the supervisor once a second.
    CheckLink() {
        if this.link && !DllCall("user32\IsWindow", "Ptr", this.link, "Int") {
            this.link := 0
            SetTimer(this.pollEventsTimer, -1)
        }
        expired := Array()
        for id, request in this.requests
            if A_TickCount - request["started"] >= 35000
                expired.Push(id)
        for id in expired
            if this.requests.Has(id)
                this.requests.Delete(id)["callback"].Call(TabProtocol.ErrorResponse("capture service timed out"))
    }

    ; Delivery feedback must never hold up text delivery, so it only uses the link.
    DeliveryStatus(sessionId, phase) {
        arguments := phase = "complete"
            ? "delivery-complete --session-id " . sessionId
            : "delivery-progress --session-id " . sessionId . " --phase " . phase
        return this.SendLinked(arguments)
    }

    PollJobs(*) {
        finished := Array()
        for pid, job in this.jobs {
            responseReady := FileExist(job["path"])
            elapsed := A_TickCount - job["started"]
            if !responseReady && ProcessExist(pid) && elapsed < 35000
                continue
            if !responseReady && !ProcessExist(pid) && elapsed < 35000 {
                if !job["missing_since"] {
                    job["missing_since"] := A_TickCount
                    continue
                }
                if A_TickCount - job["missing_since"] < 250
                    continue
            }
            if !responseReady && elapsed >= 35000 {
                if ProcessExist(pid)
                    try ProcessClose(pid)
                response := TabProtocol.ErrorResponse("smalltalkai-ctl helper timed out")
                this.logger.Write("error", "smalltalkai-ctl helper timeout pid=" . pid . " kind=" . job["kind"])
            } else {
                response := TabProtocol.ReadResponse(job["path"])
            }
            try FileDelete(job["path"])
            if job["kind"] = "events"
                this.pollInFlight := false
            if IsObject(job["callback"])
                try job["callback"].Call(response)
                catch Error as err
                    this.logger.Write("error", "IPC callback failed: " . err.Message)
            finished.Push(pid)
        }
        for pid in finished
            if this.jobs.Has(pid)
                this.jobs.Delete(pid)
        if this.jobs.Count {
            onlyEvents := true
            for _, job in this.jobs {
                if job["kind"] != "events" {
                    onlyEvents := false
                    break
                }
            }
            SetTimer(this.pollJobsTimer, onlyEvents ? -100 : -10)
        }
    }

    PollEvents(*) {
        if !this.ready || this.pollInFlight || this.link
            return
        this.pollInFlight := true
        arguments := "poll-events --after-seq " . this.latestSeq
        if this.useLongPoll
            arguments .= " --wait-ms 900"
        this.CallService(arguments, this.pollResponseCallback, "events")
    }

    HandlePollResponse(response) {
        if !response["ok"] {
            if this.useLongPoll {
                this.useLongPoll := false
                this.logger.Write("warning", "long event poll unavailable; falling back to short polling: " . response["message"])
                SetTimer(this.pollEventsTimer, -1)
                return
            }
            this.ready := false
            this.logger.Write("warning", "event poll failed: " . response["message"])
            SetTimer(this.retryTimer, -300)
            return
        }
        this.HandleEvents(response)
        if this.ready
            SetTimer(this.pollEventsTimer, -1)
    }

    HandleEvents(response) {
        for event in response["events"] {
            ; The link and a last poll can both bring the same event.
            if event["seq"] <= this.latestSeq
                continue
            this.latestSeq := event["seq"]
            try this.eventHandler.Call(event)
            catch Error as err
                this.logger.Write("error", "service event callback failed: " . err.Message)
        }
    }

    Ping(callback := "") {
        finalCallback := callback
        if !IsObject(finalCallback)
            finalCallback := ObjBindMethod(this, "HandlePing")
        return this.CallService("ping", finalCallback, "ping")
    }

    HandlePing(response) {
        this.ready := response["ok"]
        if !this.ready {
            SetTimer(this.retryTimer, -500)
            return
        }
        SetTimer(this.pollEventsTimer, -1)
    }

    RetryPing(*) {
        if this.ready
            return
        this.Ping()
    }
}
