class IpcClient {
    __New(ctlExe, stateFile, token, eventHandler, logger, statusRelay := false) {
        this.ctlExe := ctlExe
        this.stateFile := stateFile
        this.token := token
        this.eventHandler := eventHandler
        this.logger := logger
        this.statusRelayEnabled := statusRelay
        this.statusPid := 0
        this.statusPath := ""
        this.statusSignal := 0
        ; The relay hands over service events by WM_COPYDATA, so nothing polls while idle.
        ; Launching poll-events remains the way in whenever the relay is not there.
        this.pushing := false
        this.pushed := Array()
        this.pushTimer := ObjBindMethod(this, "HandlePushed")
        this.copyDataCallback := ObjBindMethod(this, "ReceiveEvents")
        if statusRelay {
            OnMessage(0x4A, this.copyDataCallback)
            this.StartStatusRelay()
        }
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
        this.StopStatusRelay()
        for pid, job in this.jobs {
            if ProcessExist(pid)
                try ProcessClose(pid)
            try FileDelete(job["path"])
        }
        this.jobs := Map()
        this.token := token
        if this.statusRelayEnabled
            this.StartStatusRelay()
        this.latestSeq := 0
        this.pollInFlight := false
        this.ready := false
        this.useLongPoll := true
        SetTimer(this.retryTimer, 0)
    }

    Stop() {
        this.StopStatusRelay()
        OnMessage(0x4A, this.copyDataCallback, 0)
        SetTimer(this.pushTimer, 0)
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

    StartStatusRelay() {
        this.statusPath := SmallTalkAITempFile("desktop-status")
        try {
            FileOpen(this.statusPath, "w", "UTF-8-RAW").Close()
            signalName := "Local\SmallTalkAI-status-" . SmallTalkAIRandomToken()
            this.statusSignal := DllCall("CreateEventW", "Ptr", 0, "Int", false, "Int", false, "Str", signalName, "Ptr")
            command := SmallTalkAIQuote(this.ctlExe) . " --state-file " . SmallTalkAIQuote(this.stateFile) . " --token " . SmallTalkAIQuote(this.token) . " status-relay --input " . SmallTalkAIQuote(this.statusPath) . " --parent-pid " . ProcessExist() . " --signal " . SmallTalkAIQuote(signalName) . " --window " . (A_ScriptHwnd + 0)
            Run(command, A_ScriptDir, "Hide", &relayPid)
            this.statusPid := relayPid
        } catch Error as err {
            this.logger.Write("warning", "desktop feedback relay unavailable: " . err.Message)
            this.StopStatusRelay()
        }
    }

    StopStatusRelay() {
        if this.statusPath != "" && FileExist(this.statusPath)
            try FileDelete(this.statusPath)
        this.statusPath := ""
        this.statusPid := 0
        this.pushing := false
        this.pushed := Array()
        if this.statusSignal {
            DllCall("SetEvent", "Ptr", this.statusSignal)
            DllCall("CloseHandle", "Ptr", this.statusSignal)
            this.statusSignal := 0
        }
    }

    ReceiveEvents(wParam, lParam, msg, hwnd) {
        if NumGet(lParam, 0, "UPtr") != 0x53544B45
            return
        body := StrGet(NumGet(lParam, 2 * A_PtrSize, "Ptr"), NumGet(lParam, A_PtrSize, "UInt"), "UTF-8")
        separator := InStr(body, "`n")
        if !separator || SubStr(body, 1, separator - 1) !== this.token
            return
        this.pushed.Push(SubStr(body, separator + 1))
        this.pushing := true
        ; The relay waits for this answer, so the work happens afterwards.
        SetTimer(this.pushTimer, -1)
        return 1
    }

    HandlePushed(*) {
        while this.pushed.Length
            this.HandleEvents(TabProtocol.ParseResponse(this.pushed.RemoveAt(1)))
    }

    ; Called by the supervisor once a second.
    CheckRelay() {
        if this.pushing && !ProcessExist(this.statusPid) {
            this.pushing := false
            this.logger.Write("warning", "service event relay stopped; polling instead")
            SetTimer(this.pollEventsTimer, -1)
        }
    }

    DeliveryStatus(sessionId, phase) {
        if !this.statusPid || !ProcessExist(this.statusPid) || !FileExist(this.statusPath)
            return false
        try {
            queue := FileOpen(this.statusPath, "a", "UTF-8-RAW")
            queue.Write(sessionId . "`t" . phase . "`n")
            queue.Close()
            DllCall("SetEvent", "Ptr", this.statusSignal)
            return true
        } catch Error as err {
            this.logger.Write("warning", "unable to queue desktop feedback: " . err.Message)
            return false
        }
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
        if !this.ready || this.pollInFlight || this.pushing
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
            ; The relay and a last poll can both bring the same event.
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
