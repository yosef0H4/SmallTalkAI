#Include %A_LineFile%\..\Locale.ahk

class ConfigStore {
    __New(ctlExe) {
        this.ctlExe := ctlExe
        this.values := Map()
        this.LoadSync()
    }

    LoadSync() {
        output := SmallTalkAITempFile("config-show")
        command := SmallTalkAIQuote(this.ctlExe) . " --output " . SmallTalkAIQuote(output) . " config-show"
        try RunWait(command, A_ScriptDir, "Hide")
        catch Error as err
            throw Error("Unable to run smalltalkai-ctl config-show: " . err.Message)
        response := TabProtocol.ReadResponse(output)
        try FileDelete(output)
        if !response["ok"]
            throw Error("Unable to load SmallTalkAI config: " . response["message"])
        this.values := response["values"]
        UiSetLanguage(this.Get("resolved_ui_language", "auto"))
        return this
    }

    SaveSync() {
        input := SmallTalkAITempFile("config-save-input")
        output := SmallTalkAITempFile("config-save-output")
        keys := ["hotkey_enabled", "recording_mode", "record_hotkey", "toggle_delivery_hotkey", "cancel_hotkey", "toggle_cleanup_hotkey", "retry_delivery_hotkey", "show_shortcuts_hotkey", "show_shortcuts_mode", "shortcut_reminders", "preserve_clipboard", "cleanup_enabled", "capslock_behavior", "audio_device_contains", "audio_gain", "paced_typing_enabled", "typing_speed_wpm", "trailing_space", "text_delivery_mode", "remove_punctuation", "lowercase_output", "capitalize_i", "idle_worker_timeout_secs", "worker_shutdown_grace_ms", "start_with_windows", "log_level", "diagnostic_overlay", "log_transcripts", "clipboard_buffer_notices", "inference_device", "ui_theme", "ui_language", "parakeet_runtime_dir", "model_dir", "single_model_filename", "language_models", "language_runtimes", "selection_mode"]
        text := ""
        for key in keys
            text .= TabProtocol.Escape(key) . "`t" . TabProtocol.Escape(this.Get(key, "")) . "`n"
        ; smalltalkai-ctl expects tab-delimited UTF-8 without a BOM. AHK's "UTF-8"
        ; encoding writes a BOM which becomes part of the first config key.
        FileAppend(text, input, "UTF-8-RAW")
        command := SmallTalkAIQuote(this.ctlExe) . " --output " . SmallTalkAIQuote(output) . " config-save --input " . SmallTalkAIQuote(input)
        try RunWait(command, A_ScriptDir, "Hide")
        catch Error as err
            throw Error("Unable to run smalltalkai-ctl config-save: " . err.Message)
        response := TabProtocol.ReadResponse(output)
        try FileDelete(input)
        try FileDelete(output)
        if !response["ok"]
            throw Error("Unable to save SmallTalkAI config: " . response["message"])
        this.values := response["values"]
        UiSetLanguage(this.Get("resolved_ui_language", "auto"))
        return this
    }

    Get(key, fallback := "") {
        return this.values.Has(key) ? this.values[key] : fallback
    }
    Set(key, value) {
        this.values[key] := value . ""
    }
    Bool(key, fallback := false) {
        return SmallTalkAIBool(this.Get(key, fallback ? "true" : "false"))
    }
    Int(key, fallback := 0) {
        value := this.Get(key, fallback)
        return value + 0
    }
}
