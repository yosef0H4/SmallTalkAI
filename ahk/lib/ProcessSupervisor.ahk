class ProcessSupervisor {
    ; After this many starts in a row that came to nothing, the user hears of it.
    static failuresToTell := 3

    __New(captureExe, ctlExe, config, logger, onRestart, onFailing := "") {
        this.captureExe := captureExe
        this.ctlExe := ctlExe
        this.config := config
        this.logger := logger
        this.onRestart := onRestart
        this.onFailing := onFailing
        this.failures := 0
        this.stateFile := config.Get("service_state_path")
        this.configFile := config.Get("config_path")
        this.token := SmallTalkAIRandomToken()
        this.pid := 0
        this.expectedStop := false
        this.restartAfterStop := false
        this.shutdownDeadline := 0
        this.readyProbeInFlight := false
        this.ipc := ""
        this.startTimer := ObjBindMethod(this, "Start")
        this.monitorTimer := ObjBindMethod(this, "Monitor")
        this.readyTimer := ObjBindMethod(this, "ProbeReady")
        this.shutdownTimer := ObjBindMethod(this, "PollShutdown")
    }

    AttachIpc(ipc) {
        this.ipc := ipc
        ; Capture announces itself, which is sooner than the next probe.
        ipc.onLinked := this.readyTimer
    }

    Start(*) {
        if this.pid && ProcessExist(this.pid)
            return
        this.expectedStop := false
        this.restartAfterStop := false
        this.readyProbeInFlight := false
        this.token := SmallTalkAIRandomToken()
        if IsObject(this.ipc)
            this.ipc.ResetServiceSession(this.token)
        if FileExist(this.stateFile)
            try FileDelete(this.stateFile)
        command := SmallTalkAIQuote(this.captureExe) . " --token " . SmallTalkAIQuote(this.token) . " --state-file " . SmallTalkAIQuote(this.stateFile) . " --config " . SmallTalkAIQuote(this.configFile) . " --shell-window " . (A_ScriptHwnd + 0)
        try Run(command, A_ScriptDir, "Hide", &pid)
        catch Error as err {
            this.pid := 0
            this.logger.Write("error", "capture-service launch failed: " . err.Message)
            this.StartAgain(2000)
            return
        }
        this.pid := pid
        this.logger.Write("info", "capture-service start pid=" . pid)
        SetTimer(this.monitorTimer, 1000)
        SetTimer(this.readyTimer, 250)
    }

    ProbeReady(*) {
        if !IsObject(this.ipc) || !this.pid || !ProcessExist(this.pid) || this.readyProbeInFlight
            return
        if !FileExist(this.stateFile)
            return
        this.readyProbeInFlight := true
        this.ipc.Ping(ObjBindMethod(this, "OnPing"))
    }

    OnPing(response) {
        this.readyProbeInFlight := false
        if !response["ok"] || this.ipc.ready
            return
        this.ipc.ready := true
        this.failures := 0
        SetTimer(this.ipc.pollEventsTimer, -1)
        SetTimer(this.readyTimer, 0)
        this.logger.Write("info", "capture-service ready pid=" . this.pid)
    }

    Monitor(*) {
        if IsObject(this.ipc)
            this.ipc.CheckLink()
        if !this.pid || ProcessExist(this.pid)
            return
        oldPid := this.pid
        this.pid := 0
        if IsObject(this.ipc)
            this.ipc.ready := false
        SetTimer(this.readyTimer, 0)
        this.readyProbeInFlight := false
        if this.expectedStop {
            this.CompleteAsyncShutdown(oldPid)
            return
        }
        this.logger.Write("error", "capture-service stopped unexpectedly pid=" . oldPid)
        if IsObject(this.onRestart)
            this.onRestart.Call()
        this.StartAgain(300)
    }

    ; Sooner at first, then less and less often: a service that cannot start costs work each time.
    StartAgain(delay) {
        this.failures += 1
        if this.failures = ProcessSupervisor.failuresToTell && IsObject(this.onFailing)
            this.onFailing.Call()
        SetTimer(this.startTimer, -ProcessSupervisor.RetryDelay(delay, this.failures))
    }

    static RetryDelay(delay, failures) {
        return Min(30000, delay * 2 ** Min(10, Max(0, failures - 1)))
    }

    Restart() {
        this.logger.Write("info", "capture-service manual restart requested")
        this.BeginAsyncShutdown(true)
    }

    BeginAsyncShutdown(restartAfterStop := false) {
        this.restartAfterStop := restartAfterStop
        this.readyProbeInFlight := false
        SetTimer(this.readyTimer, 0)
        if !this.pid {
            if restartAfterStop
                SetTimer(this.startTimer, -1)
            return
        }
        this.expectedStop := true
        if IsObject(this.ipc) {
            this.ipc.ready := false
            this.ipc.CallService("shutdown", ObjBindMethod(this, "OnShutdownRequested"), "shutdown")
        }
        this.shutdownDeadline := A_TickCount + 2200
        SetTimer(this.shutdownTimer, 100)
    }

    OnShutdownRequested(response) {
        if !response["ok"]
            this.logger.Write("warning", "graceful capture-service shutdown request failed: " . response["message"])
    }

    PollShutdown(*) {
        if !this.pid {
            this.CompleteAsyncShutdown(0)
            return
        }
        try closedPid := ProcessWaitClose(this.pid, 0.01)
        catch
            closedPid := 0
        if closedPid || !ProcessExist(this.pid) {
            oldPid := this.pid
            this.pid := 0
            this.CompleteAsyncShutdown(oldPid)
            return
        }
        if A_TickCount < this.shutdownDeadline
            return
        oldPid := this.pid
        this.logger.Write("warning", "capture-service graceful shutdown timeout; forcing pid=" . oldPid)
        try ProcessWaitClose(oldPid, 0.01)
        if ProcessExist(oldPid) {
            try ProcessClose(oldPid)
            try ProcessWaitClose(oldPid, 1)
        }
        this.pid := 0
        this.CompleteAsyncShutdown(oldPid)
    }

    CompleteAsyncShutdown(oldPid) {
        SetTimer(this.shutdownTimer, 0)
        SetTimer(this.monitorTimer, 0)
        if oldPid
            this.logger.Write("info", "capture-service stopped pid=" . oldPid)
        shouldRestart := this.restartAfterStop
        this.restartAfterStop := false
        this.expectedStop := false
        if shouldRestart
            SetTimer(this.startTimer, -150)
    }

    Shutdown() {
        SetTimer(this.startTimer, 0)
        SetTimer(this.monitorTimer, 0)
        SetTimer(this.readyTimer, 0)
        SetTimer(this.shutdownTimer, 0)
        if !this.pid
            return
        this.expectedStop := true
        output := SmallTalkAITempFile("shutdown")
        command := SmallTalkAIQuote(this.ctlExe) . " --state-file " . SmallTalkAIQuote(this.stateFile) . " --token " . SmallTalkAIQuote(this.token) . " --output " . SmallTalkAIQuote(output) . " shutdown"
        try RunWait(command, A_ScriptDir, "Hide")
        catch Error as err
            this.logger.Write("warning", "graceful capture-service shutdown request failed: " . err.Message)
        try FileDelete(output)
        try ProcessWaitClose(this.pid, 2)
        if ProcessExist(this.pid) {
            this.logger.Write("warning", "capture-service graceful shutdown timeout; forcing pid=" . this.pid)
            try ProcessClose(this.pid)
            try ProcessWaitClose(this.pid, 1)
        }
        this.logger.Write("info", "capture-service stopped pid=" . this.pid)
        this.pid := 0
        if IsObject(this.ipc)
            this.ipc.ready := false
    }
}
