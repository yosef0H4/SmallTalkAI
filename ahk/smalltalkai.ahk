#Requires AutoHotkey v2.0
#SingleInstance Force
;@Ahk2Exe-SetProductName SmallTalkAI
;@Ahk2Exe-SetDescription SmallTalkAI

#Include lib\Locale.ahk
#Include lib\Utils.ahk
#Include lib\TabProtocol.ahk
#Include lib\Logging.ahk
#Include lib\Config.ahk
#Include lib\IpcClient.ahk
#Include lib\Notices.ahk
#Include lib\ProcessSupervisor.ahk
#Include lib\Hotkeys.ahk
#Include lib\TextTransform.ahk
#Include lib\Typist.ahk
#Include lib\Tray.ahk

class SmallTalkAIShell {
    __New() {
        this.ctlExe := SmallTalkAIResolveExe("smalltalkai-ctl")
        this.captureExe := SmallTalkAIResolveExe("smalltalkai-capture")
        this.settingsExe := SmallTalkAIResolveExe("smalltalkai-settings")
        if !FileExist(this.ctlExe)
            throw Error(UiText("error.missingBinary", Map("binary", "smalltalkai-ctl.exe")))
        if !FileExist(this.captureExe)
            throw Error(UiText("error.missingBinary", Map("binary", "smalltalkai-capture.exe")))
        if !FileExist(this.settingsExe)
            throw Error(UiText("error.missingBinary", Map("binary", "smalltalkai-settings.exe")))
        this.config := ConfigStore(this.ctlExe)
        this.logger := ShellLog(this.config.Get("shell_log_path"), this.EffectiveLogLevel())
        this.logger.Write("info", "shell start")
        this.sessionId := 0
        this.activeRecordingSession := 0
        this.sessions := Map()
        this.pendingStarts := Map()
        this.pendingStops := Map()
        this.supervisor := ProcessSupervisor(this.captureExe, this.ctlExe, this.config, this.logger, ObjBindMethod(this, "OnServiceRestart"), ObjBindMethod(this, "OnServiceFailing"))
        this.ipc := IpcClient(this.ctlExe, this.supervisor.stateFile, this.supervisor.token, ObjBindMethod(this, "HandleServiceEvent"), this.logger)
        this.supervisor.AttachIpc(this.ipc)
        this.notices := Notices(this.ipc, this.logger)
        this.typist := Typist(this.logger, ObjBindMethod(this, "DeliveryProblem"), ObjBindMethod(this, "DeliveryFinished"), ObjBindMethod(this, "DeliveryProgress"))
        this.capsController := CapsLockTapController(this.logger)
        this.hotkeys := HotkeyManager(ObjBindMethod(this, "RecordDown"), ObjBindMethod(this, "RecordUp"), this.logger, this.capsController)
        this.cancelHotkey := HotkeyManager(ObjBindMethod(this, "CancelAll"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.deliveryToggleHotkey := HotkeyManager(ObjBindMethod(this, "ToggleDeliveryModeHotkey"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.cleanupToggleHotkey := HotkeyManager(ObjBindMethod(this, "ToggleCleanupHotkey"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.subtitlesHotkey := HotkeyManager(ObjBindMethod(this, "Subtitles", "subtitles"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.subtitlesLockHotkey := HotkeyManager(ObjBindMethod(this, "Subtitles", "subtitles-lock"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.liveTalkHotkey := HotkeyManager(ObjBindMethod(this, "Subtitles", "live-talk"), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
        this.retryDeliveryHotkey := HotkeyManager(ObjBindMethod(this, "RetryLastDelivery"), ObjBindMethod(this, "RetryReleased"), this.logger, this.capsController)
        this.showShortcutsHotkey := HotkeyManager(ObjBindMethod(this, "ShowShortcutsDown"), ObjBindMethod(this.capsController, "HideHint"), this.logger, this.capsController)
        this.readerHotkeys := Map()
        for key, action in Map("reader_read_selection", "read_selection", "reader_read_region", "read_region", "reader_copy_region", "copy_region", "reader_listen_clipboard", "listen_clipboard", "reader_read_along", "read_along")
            this.readerHotkeys[key] := HotkeyManager(ObjBindMethod(this, "NoopHotkeyUp"), ObjBindMethod(this, "ReaderAction", action), this.logger, this.capsController)
        this.readerHotkeys["reader_say"] := HotkeyManager(ObjBindMethod(this, "NoopHotkeyUp"), ObjBindMethod(this, "OpenSay"), this.logger, this.capsController)
        this.retryShortcutHeld := false
        this.lastDeliveryText := ""
        this.lastDeliveryAt := 0
        this.tray := TrayController(this)
        this.ApplyHotkeyConfig()
        this.hookGuard := KeyboardHookGuard()
        this.ApplyStartupRegistration()
        this.supervisor.Start()
    }

    ApplyHotkeyConfig() {
        try {
            capsMode := this.config.Get("capslock_behavior", "preserve_tap")
            this.capsController.ApplyBehavior(capsMode)
            releaseStops := this.config.Get("recording_mode", "hold") != "toggle"
            this.hotkeys.Configure(this.config.Get("record_hotkey", "CapsLock+S"), this.config.Bool("hotkey_enabled", true), capsMode, releaseStops)
            this.cancelHotkey.Configure(this.config.Get("cancel_hotkey", "CapsLock+X"), true, capsMode)
            this.deliveryToggleHotkey.Configure(this.config.Get("toggle_delivery_hotkey", "CapsLock+D"), true, capsMode)
            this.cleanupToggleHotkey.Configure(this.config.Get("toggle_cleanup_hotkey", "None"), true, capsMode)
            this.subtitlesHotkey.Configure(this.config.Get("subtitles_hotkey", "None"), true, capsMode)
            this.subtitlesLockHotkey.Configure(this.config.Get("subtitles_lock_hotkey", "None"), true, capsMode)
            this.liveTalkHotkey.Configure(this.config.Get("live_talk_hotkey", "None"), true, capsMode)
            hint := this.config.Get("show_shortcuts_hotkey", "CapsLock")
            bareCaps := StrLower(Trim(hint)) = "capslock"
            this.holdShortcutHint := bareCaps || this.config.Get("show_shortcuts_mode", "hold") != "press"
            this.capsController.ConfigureHint(this.holdShortcutHint ? hint : "None", capsMode, this.config.Get("instance_id"))
            this.showShortcutsHotkey.Configure(bareCaps ? "None" : hint, true, capsMode, this.holdShortcutHint)
            this.retryDeliveryHotkey.Configure(this.config.Get("retry_delivery_hotkey", "CapsLock+V"), true, capsMode)
            ; The user's sentences come and go, so each one gets its shortcut when it first has keys.
            for key in this.config.values {
                if SubStr(key, 1, 7) = "phrase_" && !this.readerHotkeys.Has(key)
                    this.readerHotkeys[key] := HotkeyManager(ObjBindMethod(this, "ReaderAction", key), ObjBindMethod(this, "NoopHotkeyUp"), this.logger, this.capsController)
            }
            ; Free the old keys first: one sentence may take those of another.
            for key, manager in this.readerHotkeys
                manager.Configure("None", true, capsMode)
            for key, manager in this.readerHotkeys
                manager.Configure(this.config.Get(key, "None"), true, capsMode)
        } catch Error as err {
            this.logger.Write("error", "hotkey configuration failed: " . err.Message)
            MsgBox(err.Message, UiText("error.hotkeys"), "Iconx")
        }
    }

    ShowShortcutsDown(*) {
        if this.holdShortcutHint
            this.capsController.ShowHint()
        else if this.ipc.ready
            this.ipc.CallService("show-shortcuts")
        else
            this.Tell("notice.audioNotReady", "warning")
    }

    ; The service shows in its tooltip what went wrong.
    Subtitles(command, *) {
        if this.ipc.ready
            this.ipc.CallService(command)
        else
            this.Tell("notice.audioNotReady", "warning")
    }

    ReaderAction(action, *) {
        ; Lets the region picker come to the front.
        DllCall("AllowSetForegroundWindow", "UInt", 0xFFFFFFFF)
        if this.ipc.SendLinked("reader-action " . action)
            return
        try Run(SmallTalkAIQuote(this.ctlExe) . " reader-action " . action, A_ScriptDir, "Hide")
        catch Error as err {
            this.logger.Write("error", "reading action failed: " . err.Message)
            this.Tell("notice.actionFailed", "error")
        }
    }

    RecordDown() {
        if this.config.Get("recording_mode", "hold") = "toggle" && this.activeRecordingSession {
            this.RecordUp()
            return
        }
        if !this.ipc.ready {
            this.Tell("notice.audioNotReady", "warning")
            return
        }
        ; Only for the picture of the window, when that is on.
        target := WinActive("A")
        this.CancelSupersededShellWork()
        this.sessionId += 1
        session := this.sessionId
        this.activeRecordingSession := session
        this.sessions[session] := true
        this.pendingStarts[session] := true
        this.logger.Write("info", "hotkey down target_hwnd=" . target, session)
        this.ipc.CallService("start-recording --session-id " . session . " --target-window " . target, ObjBindMethod(this, "RecordingStarted", session))
    }

    RecordingStarted(session, response) {
        if this.pendingStarts.Has(session)
            this.pendingStarts.Delete(session)
        if response["values"].Has("recording") && response["values"]["recording"] = "skipped" {
            if this.activeRecordingSession = session
                this.activeRecordingSession := 0
            if this.sessions.Has(session)
                this.sessions.Delete(session)
            if this.pendingStops.Has(session)
                this.pendingStops.Delete(session)
            return
        }
        if !response["ok"] {
            this.logger.Write("error", "recording start rejected: " . response["message"], session)
            this.TellUntold(response, "notice.recordingRejected")
            this.ipc.CallService("stop-recording --session-id " . session)
            if this.activeRecordingSession = session
                this.activeRecordingSession := 0
            if this.sessions.Has(session)
                this.sessions.Delete(session)
            if this.pendingStops.Has(session)
                this.pendingStops.Delete(session)
            return
        }
        if this.pendingStops.Has(session) {
            this.pendingStops.Delete(session)
            this.SendStop(session)
        }
    }

    RecordUp() {
        if !this.activeRecordingSession
            return
        session := this.activeRecordingSession
        this.activeRecordingSession := 0
        this.logger.Write("info", "hotkey up", session)
        if this.pendingStarts.Has(session) {
            this.pendingStops[session] := true
            this.logger.Write("debug", "recording stop deferred until start acknowledgement", session)
            return
        }
        this.SendStop(session)
    }

    SendStop(session) {
        this.ipc.CallService("stop-recording --session-id " . session, ObjBindMethod(this, "RecordingStopped", session))
    }

    RecordingStopped(session, response) {
        if response["ok"]
            return
        this.logger.Write("error", "recording stop rejected: " . response["message"], session)
        this.TellUntold(response, "notice.recordingFailed")
        if this.sessions.Has(session)
            this.sessions.Delete(session)
    }

    CancelSupersededShellWork() {
        hadOlderWork := this.sessions.Count || this.pendingStarts.Count || this.pendingStops.Count || this.typist.active || this.typist.queue.Length
        if this.typist.active || this.typist.queue.Length
            this.typist.Cancel("text delivery superseded by newer recording")
        if hadOlderWork
            this.logger.Write("info", "new recording cleared older shell work")
        this.sessions := Map()
        this.pendingStarts := Map()
        this.pendingStops := Map()
    }

    DeliveryProgress(session, phase) {
        if this.ipc.ready
            this.ipc.DeliveryStatus(session, phase)
    }

    DeliveryFinished(session) {
        if this.ipc.ready
            if !this.ipc.DeliveryStatus(session, "complete")
                this.ipc.CallService("delivery-complete --session-id " . session)
    }

    HandleServiceEvent(event) {
        kind := event["kind"]
        session := event["session_id"] = "" ? 0 : event["session_id"] + 0
        switch kind {
            case "app_exit_requested": ExitApp()
            case "service_ready": this.logger.Write("info", "service ready event")
            case "recording_started": this.logger.Write("info", "recording started event", session)
            case "transcribing": this.logger.Write("info", "transcribing event", session)
            case "transcript":
                if !this.sessions.Has(session) {
                    this.logger.Write("warning", "discarded transcript for unknown session", session)
                    return
                }
                this.sessions.Delete(session)
                text := this.TransformTranscript(event["text"])
                text := SmallTalkAIFinalDeliveryPayload(text, this.config.Bool("trailing_space", true))
                if text != "" && StrPut(text, "UTF-8") - 1 <= 1048576 {
                    this.lastDeliveryText := text
                    clock := Buffer(8, 0)
                    DllCall("GetSystemTimeAsFileTime", "Ptr", clock)
                    this.lastDeliveryAt := (NumGet(clock, 0, "Int64") - 116444736000000000) // 10000
                }
                this.logger.Write("info", "transcript received chars=" . StrLen(text), session)
                this.typist.Begin(session, text, this.config.Bool("paced_typing_enabled", false), this.config.Int("typing_speed_wpm", 2000), false, ObjBindMethod(this, "DeliveryMode"), this.config.Bool("preserve_clipboard", true))
            case "notice":
                this.Notice(event["text"], event["level"])
                if session && this.sessions.Has(session) && SmallTalkAINoticeEndsSession(event)
                    this.sessions.Delete(session)
            case "model_memory":
                this.tray.SetModel(event["values"].Has("loaded") && SmallTalkAIBool(event["values"]["loaded"]))
            case "configuration_reloaded":
                this.ApplyReloadedConfig()
            default:
                this.logger.Write("debug", "service event kind=" . kind, session)
        }
    }

    ; How to hand the text to the app that is active now.
    DeliveryMode() {
        configured := this.config.Get("text_delivery_mode", "smart_paste")
        if configured != "smart_paste"
            return configured
        try appId := WinGetProcessName("A")
        catch
            return "paste_ctrl_v"
        return SmallTalkAIPasteModeForApp(this.config.Get("smart_paste_rules", ""), appId)
    }
    OnServiceRestart() {
        hadActive := this.activeRecordingSession || this.sessions.Count || this.typist.active || this.typist.queue.Length
        this.typist.Cancel("recording cancelled: audio service restarted")
        if this.activeRecordingSession
            this.logger.Write("warning", "recording cancelled: audio service restarted", this.activeRecordingSession)
        this.activeRecordingSession := 0
        this.sessions := Map()
        this.pendingStarts := Map()
        this.pendingStops := Map()
        ; Its models went with it.
        this.tray.SetModel(false)
        if hadActive
            this.Tell("notice.audioRestartCancelled", "warning")
        else
            this.logger.Write("info", "audio service restarts while nothing runs")
        return hadActive
    }

    ; It ended again and again before it was ready.
    OnServiceFailing() {
        this.Tell("notice.cannotStart", "error")
    }

    TransformTranscript(text) {
        return SmallTalkAITransformTranscript(text, this.config.Bool("remove_punctuation"), this.config.Bool("lowercase_output"), this.config.Bool("capitalize_i"))
    }

    ; For what the service says: it has already shown that in its tooltip.
    Notice(text, level := "info") {
        this.logger.Write(level, text)
    }

    ; For what only the shell knows.
    Tell(id, level := "info", args := "") {
        this.notices.Tell(UiText(id, IsObject(args) ? args : Map()), level)
    }

    ; The service tells why it refused. Only when it did not answer is there something left to say.
    TellUntold(response, id) {
        if !response["values"].Has("told")
            this.Tell(id, "error")
    }

    ; Why a text did not arrive.
    DeliveryProblem(id, args) {
        this.Tell(id, "warning", args)
    }

    OpenSettings(*) {
        this.OpenWindow("settings")
    }

    ; The typing box. A second press brings the open one to the front.
    OpenSay(*) {
        DllCall("AllowSetForegroundWindow", "UInt", 0xFFFFFFFF)
        this.OpenWindow("typing box", " --say")
    }

    OpenWindow(name, options := "") {
        this.logger.Write("info", name . " requested executable=" . this.settingsExe)
        command := SmallTalkAIQuote(this.settingsExe) . options . " --state-file " . SmallTalkAIQuote(this.supervisor.stateFile) . " --service-token " . SmallTalkAIQuote(this.supervisor.token)
        try {
            Run(command, A_ScriptDir, "Hide", &windowPid)
            this.logger.Write("info", name . " process launched pid=" . windowPid)
        }
        catch Error as err {
            this.logger.Write("error", name . " launch failed: " . err.Message)
            MsgBox(err.Message, UiText("error.settings"), "Iconx")
        }
    }

    NoopHotkeyUp() {
    }

    RetryReleased() {
        this.retryShortcutHeld := false
    }

    RetryLastDelivery() {
        this.retryShortcutHeld := true
        if !this.config.Bool("hotkey_enabled", true) {
            this.Tell("notice.retryDisabled")
            return
        }
        this.ipc.CallService("reader-action repeat_if_newer --since-ms " . this.lastDeliveryAt, ObjBindMethod(this, "RepeatResolved", this.lastDeliveryText))
    }

    RepeatResolved(text, response) {
        if !response["ok"] {
            this.TellUntold(response, "notice.retryFailed")
            return
        }
        if response["message"] = "reader_repeated"
            return
        if text = "" {
            this.Tell("notice.retryEmpty")
            return
        }
        if !this.config.Bool("hotkey_enabled", true)
            return
        this.sessionId += 1
        retrySession := this.sessionId
        this.logger.Write("info", "retrying last transformed transcript chars=" . StrLen(text), retrySession)
        this.CancelAllWithCallback(ObjBindMethod(this, "RetryCancelled", retrySession, text))
    }

    RetryCancelled(session, text, response) {
        if session != this.sessionId
            return
        if !response["ok"] {
            this.TellUntold(response, "notice.retryFailed")
            return
        }
        this.ipc.CallService("begin-delivery --session-id " . session, ObjBindMethod(this, "RetryStarted", session, text))
    }

    RetryStarted(session, text, response) {
        if !response["ok"] {
            this.TellUntold(response, "notice.retryFailed")
            return
        }
        if session != this.sessionId {
            this.DeliveryFinished(session)
            return
        }
        if this.retryShortcutHeld {
            SetTimer(ObjBindMethod(this, "RetryStarted", session, text, response), -25)
            return
        }
        this.typist.Begin(session, text, this.config.Bool("paced_typing_enabled", false), this.config.Int("typing_speed_wpm", 2000), false, ObjBindMethod(this, "DeliveryMode"), this.config.Bool("preserve_clipboard", true))
    }

    CancelAll(*) {
        this.sessionId += 1
        this.CancelAllWithCallback()
    }

    CancelAllWithCallback(callback := "") {
        hadActive := this.activeRecordingSession || this.sessions.Count || this.pendingStarts.Count || this.pendingStops.Count || this.typist.active || this.typist.queue.Length
        if this.typist.active || this.typist.queue.Length
            this.typist.Cancel("text delivery cancelled by global cancel")
        if this.activeRecordingSession
            this.logger.Write("warning", "recording cancelled by global cancel", this.activeRecordingSession)
        this.activeRecordingSession := 0
        this.sessions := Map()
        this.pendingStarts := Map()
        this.pendingStops := Map()
        this.ReaderAction("stop")
        if this.ipc.ready
            this.ipc.CallService("cancel", ObjBindMethod(this, "CancelServiceFinished", callback))
        if hadActive
            this.Notice(UiText("notice.cancelled"), "warning")
        else
            this.logger.Write("info", "global cancel pressed with no active shell work")
    }

    CancelServiceFinished(callback, response) {
        if IsObject(callback)
            callback.Call(response)
    }

    ToggleDeliveryModeHotkey() {
        current := this.config.Get("text_delivery_mode", "smart_paste")
        next := SmallTalkAINextDeliveryMode(current, this.config.Get("enabled_delivery_modes", "smart_paste,type"))
        this.config.Set("text_delivery_mode", next)
        try {
            this.config.SaveSync()
            this.PublishRuntimeConfigChange()
            this.ShowDeliveryModeTooltip(next)
            this.logger.Write("info", "delivery mode toggled mode=" . next)
        } catch Error as err {
            this.logger.Write("error", "delivery mode toggle failed: " . err.Message)
            this.Tell("notice.deliveryFailed", "error")
        }
    }

    ShowDeliveryModeTooltip(mode) {
        labels := Map(
            "smart_paste", UiText("delivery.smart_paste"),
            "type", UiText("delivery.type"),
            "clipboard", UiText("delivery.clipboard"),
            "paste_shift_insert", UiText("delivery.paste_shift_insert"),
            "paste_ctrl_shift_v", UiText("delivery.paste_ctrl_shift_v"),
            "paste_ctrl_v", UiText("delivery.paste_ctrl_v")
        )
        this.Tell("notice.delivery", "info", Map("mode", labels.Has(mode) ? labels[mode] : mode))
    }

    ToggleHotkey(*) {
        enabled := !this.config.Bool("hotkey_enabled", true)
        this.config.Set("hotkey_enabled", SmallTalkAIBoolText(enabled))
        try {
            this.config.SaveSync()
            this.PublishRuntimeConfigChange()
            this.hotkeys.SetEnabled(enabled)
            this.tray.Rebuild()
            this.logger.Write("info", "hotkey enabled=" . SmallTalkAIBoolText(enabled))
            this.Tell(enabled ? "notice.hotkeyOn" : "notice.hotkeyOff")
        } catch Error as err {
            MsgBox(err.Message, UiText("error.settings"), "Iconx")
        }
    }

    ToggleCleanupHotkey() {
        enabled := !this.config.Bool("cleanup_enabled", false)
        this.config.Set("cleanup_enabled", SmallTalkAIBoolText(enabled))
        try {
            this.config.SaveSync()
            this.PublishRuntimeConfigChange()
            this.Tell(enabled ? "notice.cleanupOn" : "notice.cleanupOff")
            this.logger.Write("info", "AI cleanup toggled enabled=" . SmallTalkAIBoolText(enabled))
        } catch Error as err {
            this.logger.Write("error", "AI cleanup toggle failed: " . err.Message)
            this.Tell("notice.cleanupToggleFailed", "error")
        }
    }

    PublishRuntimeConfigChange() {
        if this.ipc.ready
            this.ipc.CallService("reload-config", ObjBindMethod(this, "ReloadServiceComplete"))
    }

    ReloadSettings(*) {
        try {
            this.config.LoadSync()
            this.logger.SetLevel(this.EffectiveLogLevel())
            this.ApplyHotkeyConfig()
            this.ApplyStartupRegistration()
            this.tray.Rebuild()
            this.ipc.CallService("reload-config", ObjBindMethod(this, "ReloadServiceComplete"))
            this.logger.Write("info", "settings reload requested")
        } catch Error as err {
            this.logger.Write("error", "settings reload failed: " . err.Message)
            MsgBox(err.Message, UiText("error.settings"), "Iconx")
        }
    }

    ApplyReloadedConfig() {
        try {
            this.config.LoadSync()
            this.logger.SetLevel(this.EffectiveLogLevel())
            this.ApplyHotkeyConfig()
            this.ApplyStartupRegistration()
            this.tray.Rebuild()
            this.logger.Write("info", "settings applied from config reload")
        } catch Error as err {
            this.logger.Write("error", "settings apply failed: " . err.Message)
            this.Tell("notice.hotkeyReloadFailed", "error")
        }
    }

    ApplySavedConfig() {
        this.logger.SetLevel(this.EffectiveLogLevel())
        this.ApplyHotkeyConfig()
        this.ApplyStartupRegistration()
        this.tray.Rebuild()
        this.ipc.CallService("reload-config", ObjBindMethod(this, "ReloadServiceComplete"))
        this.logger.Write("info", "settings changed")
    }

    EffectiveLogLevel() {
        return this.config.Get("log_level", "normal")
    }

    ReloadServiceComplete(response) {
        if !response["ok"] {
            ; In the words of the service, which may say the same about the same file.
            if this.ipc.ready
                this.notices.Tell(UiText("notice.settingsMistake") . "`n" . response["message"], "warning")
            else
                this.Tell("notice.settingsReloadFailed", "error")
            this.logger.Write("error", "service config reload failed: " . response["message"])
            return
        }
        if response["values"].Has("restart_audio_service") && SmallTalkAIBool(response["values"]["restart_audio_service"])
            this.RestartAudioService()
    }

    RestartAudioService(*) {
        ; First, so that the shell shows the message itself: the service is on its way out.
        this.supervisor.Restart()
        if !this.OnServiceRestart()
            this.Tell("notice.audioRestarting")
    }

    ReloadApp(*) {
        this.logger.Write("info", "shell reload requested")
        Reload()
    }

    UnloadSpeechModel(*) {
        this.ipc.CallService("unload-model")
        this.logger.Write("info", "speech-model unload requested")
    }

    UnloadAllModels(*) {
        this.CancelAll()
        this.ipc.CallService("unload-model")
        this.ReaderAction("unload")
        this.logger.Write("info", "all-model unload requested")
    }

    OpenLatestLog(*) {
        path := this.config.Get("shell_log_path")
        if FileExist(path)
            Run(path)
        else {
            SplitPath(path, , &dir)
            Run(dir)
        }
    }

    ApplyStartupRegistration() {
        ; A copy started from a build folder leaves the installed app's shortcut alone.
        packagedLauncher := A_ScriptDir . "\..\SmallTalkAI.exe"
        if !FileExist(packagedLauncher)
            return
        shortcut := A_Startup . "\SmallTalkAI.lnk"
        enabled := this.config.Bool("start_with_windows")
        if enabled {
            try {
                FileCreateShortcut(packagedLauncher, shortcut, A_ScriptDir . "\..", "--background",, TrayController.IconDirectory . "\smalltalkai.ico")
            }
            catch Error as err
                this.logger.Write("warning", "startup shortcut create failed: " . err.Message)
        } else if FileExist(shortcut) {
            try FileDelete(shortcut)
        }
        this.logger.Write("info", "startup registration enabled=" . SmallTalkAIBoolText(enabled))
    }

    OnExit(reason, code) {
        this.logger.Write("info", "shell stop reason=" . reason . " code=" . code)
        this.typist.Cancel("shell exiting")
        this.hotkeys.DisableBindings()
        this.cancelHotkey.DisableBindings()
        this.deliveryToggleHotkey.DisableBindings()
        this.retryDeliveryHotkey.DisableBindings()
        this.showShortcutsHotkey.DisableBindings()
        this.capsController.ConfigureHint("None", "", "")
        for key, manager in this.readerHotkeys
            manager.DisableBindings()
        this.ReaderAction("shutdown")
        this.lastDeliveryText := ""
        ; Closing the app closes Settings too. A reload or a sign-out does not need it.
        if reason = "Menu" || reason = "Exit" || reason = "Close"
            this.CloseSettings()
        this.ipc.Stop()
        this.supervisor.Shutdown()
    }

    CloseSettings() {
        for id in WinGetList("ahk_exe " . this.settingsExe) {
            try WinClose("ahk_id " . id)
        }
    }

    OnError(error, mode) {
        try this.logger.Write("error", "unhandled shell error: " . error.Message . " mode=" . mode)
        return false
    }
}

try {
    SmallTalkAICloseOtherCopies()
    global SmallTalkAI := SmallTalkAIShell()
    OnExit(ObjBindMethod(SmallTalkAI, "OnExit"))
    OnError(ObjBindMethod(SmallTalkAI, "OnError"))
    for arg in A_Args {
        if arg = "--show-settings" {
            SmallTalkAI.OpenSettings()
            break
        }
    }
    Persistent
} catch Error as err {
    MsgBox(err.Message, UiText("error.startup"), "Iconx")
    ExitApp(1)
}
