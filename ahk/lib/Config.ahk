#Include %A_LineFile%\..\Locale.ahk

class ConfigStore {
    __New(ctlExe) {
        this.ctlExe := ctlExe
        this.values := Map()
        this.changed := Map()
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
        this.changed := Map()
        UiSetLanguage(this.Get("resolved_ui_language", "auto"))
        return this
    }

    SaveSync() {
        input := SmallTalkAITempFile("config-save-input")
        output := SmallTalkAITempFile("config-save-output")
        text := ""
        ; Only what changed here, so an edit made elsewhere at the same time stays.
        for key in this.changed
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
        this.changed := Map()
        this.values := response["values"]
        UiSetLanguage(this.Get("resolved_ui_language", "auto"))
        return this
    }

    Get(key, fallback := "") {
        return this.values.Has(key) ? this.values[key] : fallback
    }
    Set(key, value) {
        this.values[key] := value . ""
        this.changed[key] := true
    }
    Bool(key, fallback := false) {
        return SmallTalkAIBool(this.Get(key, fallback ? "true" : "false"))
    }
    Int(key, fallback := 0) {
        value := this.Get(key, fallback)
        return value + 0
    }
}
