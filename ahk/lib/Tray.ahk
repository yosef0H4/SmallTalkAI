class TrayController {
    static IconDirectory := A_ScriptDir . "\icons"

    __New(app) {
        this.app := app
        this.loaded := false
        this.ShowState()
        this.Rebuild()
    }

    ; A green dot on the icon: a model is in memory.
    SetModel(loaded) {
        if this.loaded = loaded
            return
        this.loaded := loaded
        this.ShowState()
    }

    ShowState() {
        icon := TrayController.IconDirectory . (this.loaded ? "\smalltalkai-loaded.ico" : "\smalltalkai.ico")
        if FileExist(icon)
            TraySetIcon(icon)
        A_IconTip := UiText("menu.iconTip") . " · " . UiText(this.loaded ? "menu.modelLoaded" : "menu.modelNotLoaded")
    }

    Add(menu, id, icon, callback) {
        label := UiText(id)
        menu.Add(label, callback)
        path := TrayController.IconDirectory . "\" . icon . ".ico"
        if FileExist(path)
            menu.SetIcon(label, path)
        return label
    }

    Rebuild() {
        this.ShowState()
        menu := A_TrayMenu
        menu.Delete()
        for index, group in UiTrayMenu() {
            if index > 1
                menu.Add()
            for item in group {
                action := item[1]
                label := item[2]
                if item[4] != "" && this.app.config.Bool("hotkey_enabled", true)
                    label := item[4]
                added := this.Add(menu, label, item[3], this.Callback(action))
                if action = "settings"
                    menu.Default := added
            }
        }
    }

    Callback(action) {
        switch action {
            case "read_region", "read_along", "copy_region":
                return ObjBindMethod(this.app, "ReaderAction", action)
            case "subtitles": return ObjBindMethod(this.app, "Subtitles", "subtitles")
            case "live_talk": return ObjBindMethod(this.app, "Subtitles", "live-talk")
            case "abort": return ObjBindMethod(this.app, "CancelAll")
            case "settings": return ObjBindMethod(this.app, "OpenSettings")
            case "say": return ObjBindMethod(this.app, "OpenSay")
            case "unload": return ObjBindMethod(this.app, "UnloadAllModels")
            case "toggle_hotkey": return ObjBindMethod(this.app, "ToggleHotkey")
            case "reload_settings": return ObjBindMethod(this.app, "ReloadSettings")
            case "reload_app": return ObjBindMethod(this.app, "ReloadApp")
            case "latest_log": return ObjBindMethod(this.app, "OpenLatestLog")
            case "restart_audio": return ObjBindMethod(this.app, "RestartAudioService")
            case "exit": return (*) => ExitApp()
            default: throw Error("Unknown tray action",, action)
        }
    }
}
