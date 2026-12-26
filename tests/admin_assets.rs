use smalltalkai::config::AppConfig;
use std::process::Command;

#[test]
fn headless_asset_install_accepts_an_existing_stt_model_without_capture() {
    let temporary = tempfile::tempdir().unwrap();
    let model = "tdt_ctc-110m-q8_0.gguf";
    let models = temporary.path().join("models");
    std::fs::create_dir(&models).unwrap();
    // No inference occurs: installation must preserve an already present model.
    std::fs::write(models.join(model), b"existing model").unwrap();
    let mut config = AppConfig::default();
    config.speech.model_dir = models.to_string_lossy().into_owned();
    let path = temporary.path().join("config.json");
    std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_smalltalkai-ctl"))
        .args(["assets", "install", model])
        .env("SMALLTALKAI_CONFIG", path)
        .env("SMALLTALKAI_HOME", temporary.path())
        .env("XDG_DATA_HOME", temporary.path().join("data"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["installed"], model);
    assert_eq!(
        std::fs::read(models.join(model)).unwrap(),
        b"existing model"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn headless_removal_clears_inactive_bindings_and_shared_runtime_assignments() {
    use reader_core::routing::Binding;
    use std::fs;

    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let reader = reader_core::ConfigStore::new(root.join("config.json"));
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_smalltalkai-ctl"))
            .args(args)
            .env("SMALLTALKAI_CONFIG", root.join("config.json"))
            .env("SMALLTALKAI_READER_DATA", root.join("reader"))
            .env("SMALLTALKAI_HOME", root)
            .env("XDG_DATA_HOME", root.join("data"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let inventory = run(&["assets", "list"]);
    let install_fixture = |id: &str| {
        let asset = inventory["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| asset["id"] == id)
            .unwrap();
        let path = std::path::PathBuf::from(asset["directory"].as_str().unwrap());
        assert!(path.starts_with(root));
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join(".verified"),
            asset["asset"]["sha256"].as_str().unwrap(),
        )
        .unwrap();
        path
    };
    let model = install_fixture("supertonic3");
    let runtime = install_fixture("sherpa-cpu");
    let mut config = reader.load().unwrap();
    config.speech.selection.languages.insert(
        "ar".into(),
        Binding {
            model: Some("supertonic3".into()),
            runtime: Some("sherpa-cpu".into()),
            voice: Some("sid:2".into()),
            steps: Some(6),
            ..Default::default()
        },
    );
    config.ocr.selection.single.runtime = Some("paddle-cpu".into());
    config.ocr.selection.single.model = Some("paddle-ar-en".into());
    let saved = AppConfig {
        reading: config,
        ..Default::default()
    };
    saved.save_to(reader.path()).unwrap();

    run(&["assets", "remove", "supertonic3"]);
    assert!(!model.exists());
    let config = reader.load().unwrap();
    let arabic = &config.speech.selection.languages["ar"];
    assert_eq!(arabic.model, None);
    assert_eq!(arabic.voice, None);
    assert_eq!(arabic.steps, None);
    assert_eq!(arabic.runtime.as_deref(), Some("sherpa-cpu"));
    assert_eq!(config.speech.selection.single, Binding::default());
    assert_eq!(
        config.ocr.selection.single.model.as_deref(),
        Some("paddle-ar-en")
    );
    assert!(runtime.is_dir());

    run(&["assets", "remove", "sherpa-cpu"]);
    assert!(!runtime.exists());
    let config = reader.load().unwrap();
    assert_eq!(config.speech.selection.languages["ar"].runtime, None);
    assert_eq!(config.ocr.selection.single.runtime, None);
    assert_eq!(config.ocr.selection.single.model, None);
}

/// What an AI agent with the skill does: read, edit the file, check it, and see what failed.
#[test]
fn settings_change_in_the_file_and_mistakes_are_named() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let file = root.join("config.json");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_smalltalkai-ctl"))
            .args(args)
            .env("SMALLTALKAI_CONFIG", &file)
            .env("SMALLTALKAI_HOME", root)
            .env("SMALLTALKAI_READER_DATA", root.join("reader"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("LOCALAPPDATA", root.join("data"))
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        // A graphics driver may write a warning of its own next to a good answer.
        if output.status.success() {
            (true, text(output.stdout))
        } else {
            (false, text(output.stdout) + &text(output.stderr))
        }
    };
    let in_use = || {
        let (good, answer) = run(&["assets", "list", "--for", "subtitles"]);
        assert!(good, "{answer}");
        let models: Vec<serde_json::Value> = serde_json::from_str(&answer).unwrap();
        let used = models.iter().filter(|model| model["in_use"] == true);
        used.map(|model| model["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    std::fs::write(&file, r#"{"subtitles":{"text_size":30}}"#).unwrap();
    assert!(run(&["config", "check"]).0);
    assert_eq!(in_use(), [smalltalkai::subtitles::RECOMMENDED]);
    let model = smalltalkai::subtitles::LARGER;
    let text = format!(r##"{{"subtitles":{{"model":"{model}","text_color":"#fc0"}}}}"##);
    std::fs::write(&file, text).unwrap();
    assert!(run(&["config", "check"]).0);
    assert_eq!(in_use(), [model]);
    for (text, named) in [
        (r#"{"subtitles":{"text_sise":30}}"#, "subtitles.text_sise"),
        (r#"{"subtitles":{"text_size":900}}"#, "subtitles.text_size"),
        ("{\n\"subtitles\":{,}}", "line 2"),
    ] {
        std::fs::write(&file, text).unwrap();
        let (good, answer) = run(&["config", "check"]);
        assert!(!good && answer.contains(named), "{answer}");
    }
    // Nothing runs here, so nothing was turned on, and that must not look like success.
    let (good, answer) = run(&["subtitles", "on"]);
    assert!(!good && answer.contains("app is running"), "{answer}");
}

#[test]
fn added_models_are_checked_listed_and_removed() {
    use std::fs;
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let home = root.join("home");
    let config = root.join("config.json");
    fs::write(&config, "{}").unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_smalltalkai-ctl"))
            .args(args)
            .env("SMALLTALKAI_CONFIG", &config)
            .env("SMALLTALKAI_HOME", &home)
            .env("SMALLTALKAI_READER_DATA", home.join("reader"))
            .env("LOCALAPPDATA", &home)
            .env("XDG_DATA_HOME", &home)
            .env("LANGUAGE", "en")
            .output()
            .unwrap();
        let answer: Option<serde_json::Value> = serde_json::from_slice(&output.stdout).ok();
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        answer.filter(|_| output.status.success()).ok_or(error)
    };
    let find = |feature: &str, id: &str| {
        let list = run(&["assets", "list", "--for", feature]).unwrap();
        let mut all = list.as_array().unwrap().iter();
        all.find(|model| model["id"] == id).cloned()
    };

    // Downloads: a Whisper file, a web page with the ending of a model, and a voice.
    let downloads = root.join("downloads");
    let voice = downloads.join("ar-voice");
    fs::create_dir_all(voice.join("espeak-ng-data")).unwrap();
    let whisper = downloads.join("my-whisper.bin");
    fs::write(&whisper, [&b"lmgg"[..], &51_866u32.to_le_bytes()].concat()).unwrap();
    let page = downloads.join("page.gguf");
    fs::write(&page, "<!doctype html>").unwrap();
    let facts = [("model_type", "vits"), ("voice", "ar"), ("has_espeak", "1")];
    fs::write(voice.join("ar.onnx"), reader_core::own::fixture(&facts)).unwrap();
    fs::write(voice.join("espeak-ng-data").join("phontab"), "x").unwrap();
    fs::write(voice.join("holiday.jpg"), "x").unwrap();
    let path = |path: &std::path::Path| path.to_string_lossy().into_owned();

    let added = run(&["assets", "add", &path(&whisper), "--for", "stt"]).unwrap();
    assert_eq!(added["added"], "my-whisper.bin");
    let listed = find("stt", "my-whisper.bin").unwrap();
    assert_eq!(listed["engine"], "crispasr");
    assert!(listed["languages"].as_array().unwrap().len() > 50);
    // The same name again, and something that is no speech model.
    assert!(run(&["assets", "add", &path(&whisper), "--for", "stt"]).is_err());
    assert!(run(&["assets", "add", &path(&page), "--for", "stt"]).is_err());
    assert!(!home.join("models").join("page.gguf").exists());

    // Refused with the name of the missing file, and leaves nothing behind.
    let refused = run(&["assets", "add", &path(&voice), "--for", "tts"]).unwrap_err();
    assert!(refused.contains("tokens.txt"), "{refused}");
    fs::write(voice.join("tokens.txt"), "_ 0").unwrap();
    let voices = fs::read_dir(home.join("models/voices")).unwrap();
    assert_eq!(voices.count(), 0);
    run(&["assets", "add", &path(&voice), "--for", "tts"]).unwrap();
    let listed = find("tts", "voices/ar-voice").unwrap();
    assert_eq!(listed["languages"], serde_json::json!(["ar"]));
    let copy = home.join("models/voices/ar-voice");
    assert!(copy.join("espeak-ng-data/phontab").is_file());
    assert!(!copy.join("holiday.jpg").exists());

    let using = r#"{"reading":{"speech":{"selection":{"single":{"model":"voices/ar-voice","voice":"sid:0"}}}}}"#;
    fs::write(&config, using).unwrap();
    assert_eq!(find("tts", "voices/ar-voice").unwrap()["in_use"], true);
    run(&["assets", "remove", "voices/ar-voice"]).unwrap();
    assert!(!copy.exists() && voice.join("ar.onnx").is_file());
    assert!(!fs::read_to_string(&config).unwrap().contains("ar-voice"));
    // Deleting the folder by hand must not make the settings unreadable.
    fs::write(&config, using).unwrap();
    run(&["config", "check"]).unwrap();
    // Another way out of the folder than its name.
    assert!(run(&["assets", "remove", "voices/../../downloads"]).is_err());
}
