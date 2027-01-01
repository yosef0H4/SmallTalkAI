//! Everything the Settings window and `smalltalkai-ctl settings` can do.
//! Operations take and return JSON, run in the calling process, and open no port.

use crate::capture::state::ServiceState;
use crate::cleanup::{self, secrets};
use crate::common::shell_protocol::{
    ClientMessage, ServerMessage, ShellCommand, ShellResponse, SHELL_PROTOCOL_VERSION,
};
use crate::config::AppConfig;
use crate::transcript::Format;
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_IMAGE_FILE: u64 = 12 * 1024 * 1024;
// About two hours of 16 kHz mono audio.

#[derive(Clone)]
struct CaptureConnection {
    state_file: PathBuf,
    token: Option<String>,
}

pub struct Backend {
    assets: crate::assets::Manager,
    capture: Option<CaptureConnection>,
    config_lock: Mutex<()>,
    profile_lock: RwLock<()>,
}

/// A failure the capture service reported with its own translation.
#[derive(Debug)]
pub struct ServiceError {
    pub message: String,
    pub message_id: Option<String>,
    pub message_args: Value,
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

/// Saves changes to the settings file, then tells the running parts about them.
fn change_settings(
    state: &Backend,
    change: impl FnOnce(&mut AppConfig) -> Result<()>,
) -> Result<Value> {
    let (before, config) = AppConfig::update(|config| {
        let before = config.clone();
        change(config)?;
        let server = &config.reading.server;
        if server.enabled && *server != before.reading.server {
            server.bind_address()?;
        }
        Ok((before, config.clone()))
    })?;
    if config != before {
        crate::reader::phrase_sounds(&config);
        let _ = capture_request(state, ShellCommand::ReloadConfig);
    }
    if before.reading.server != config.reading.server && crate::reader::status().is_some() {
        crate::reader::action("server_stop", "")?;
        if config.reading.server.enabled {
            crate::reader::action("server_start", "")?;
        }
    }
    Ok(json!({"config":config}))
}

#[derive(Deserialize)]
struct ActionRequest {
    action: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    language: crate::config::SpeechLanguage,
}

#[derive(Deserialize)]
struct CleanupActionRequest {
    action: String,
    #[serde(default)]
    config: Value,
    #[serde(default)]
    secret: String,
    #[serde(default)]
    transcript: String,
}

/// Operations that only read, then those that change something.
pub const OPERATIONS: &[&str] = &[
    "state",
    "defaults",
    "events",
    "modules",
    "webgpu-adapters",
    "sound-apps",
    "assets",
    "reader",
    "reader-status",
    "reader-output-devices",
    "input-devices",
    "keyboard-languages",
    "agent-skills",
    "agent-skills-markdown",
    "provider-discovery",
    "subtitles",
    "live_talk",
    "set",
    "reset",
    "first-run",
    "choose-model",
    "add-model",
    "action",
    "asset-action",
    "cleanup-action",
    "platform-action",
    "reader-action",
    "reader-ocr",
    "reader-save-text",
    "reader-save-audio",
    "reader-server-key",
    "reader-secrets",
    "connection-secret",
    "dictation-preview",
    "preview-voice",
    "preview-voice-level",
    "say",
    "say-status",
    "say-prepare",
    "say-stop",
    "say-phrases",
    "say-make",
    "agent-skills-install",
    "agent-skills-export",
    "hotkey-capture",
    "factory-reset",
];

impl Backend {
    /// `state_file` is where the capture service publishes its address.
    pub fn new(state_file: Option<PathBuf>, token: Option<String>) -> Arc<Self> {
        reader_core::native_paths::skip_overlay_layers_here();
        let state = Arc::new(Self {
            assets: crate::assets::Manager::default(),
            capture: Some(CaptureConnection {
                state_file: state_file.unwrap_or_else(AppConfig::service_state_path),
                token,
            }),
            config_lock: Mutex::new(()),
            profile_lock: RwLock::new(()),
        });
        let weak_state = Arc::downgrade(&state);
        state.assets.set_completion_hook(Arc::new(move |id| {
            match crate::modules::persist_auto_select(id) {
                Ok(changes) => {
                    if changes.stt {
                        if let Some(state) = weak_state.upgrade() {
                            let _ = capture_request(&state, ShellCommand::ReloadConfig);
                        }
                    }
                    changes.stt || changes.reader
                }
                Err(error) => {
                    eprintln!("automatic selection after download failed: {error:#}");
                    false
                }
            }
        }));
        state
    }

    /// Runs one of [`OPERATIONS`]. Some take seconds, so call this off the UI thread.
    pub fn call(&self, operation: &str, body: Value) -> Result<Value> {
        handle(operation, body, self)
    }

    /// Waits for downloads started through this backend, and fails if one did.
    pub fn finish_downloads(&self) -> Result<()> {
        loop {
            let jobs = self.assets.jobs();
            if let Some(failed) = jobs.iter().find(|job| job.phase == "failed") {
                anyhow::bail!("{}: {}", failed.id, failed.error);
            }
            if jobs
                .iter()
                .all(|job| matches!(job.phase.as_str(), "" | "ready" | "cancelled"))
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// The box's status with its bars as text. Null while nothing was said yet.
fn say_status(watched: bool) -> Value {
    let Some(mut status) = crate::reader::say_status(watched) else {
        return Value::Null;
    };
    let level = crate::capture::audio::visualizer_level_from_rms(
        crate::reader::voice_loudness(&status).unwrap_or_default(),
    );
    status["waveform"] = crate::capture::overlay::waveform_for_level(level).into();
    status
}

fn handle(operation: &str, body: Value, state: &Backend) -> Result<Value> {
    if operation == "factory-reset" {
        let _profile = state.profile_lock.write().expect("profile lock");
        anyhow::ensure!(
            body["confirm"] == Value::Bool(true),
            "Confirm the factory reset first"
        );
        factory_reset(state)?;
        return Ok(json!({"reset":true}));
    }
    let _profile = state.profile_lock.read().expect("profile lock");
    #[cfg(target_os = "android")]
    if let Some(answer) = crate::phone::answer(operation, &body) {
        return answer;
    }
    // So that nothing works in Settings that a script cannot find.
    anyhow::ensure!(
        OPERATIONS.contains(&operation),
        "Unknown settings operation: {operation}"
    );
    match operation {
        "state" => state_operation(state),
        "agent-skills" => {
            let agents = crate::agent_skills::list()?;
            Ok(serde_json::to_value(agents)?)
        }
        "agent-skills-install" => {
            let agent = serde_json::from_value(body)?;
            let installed = crate::agent_skills::install(agent, false)?;
            Ok(serde_json::to_value(installed)?)
        }
        "agent-skills-markdown" => Ok(json!(crate::agent_skills::markdown()?)),
        "agent-skills-export" => Ok(json!(crate::agent_skills::export()?.to_string_lossy())),
        // {"on":true}, or {} to only ask. Answers {"state":"off"|"on"}.
        "subtitles" | "live_talk" => {
            let on = body["on"].as_bool();
            let command = match (operation, on) {
                (_, None) => ShellCommand::Ping,
                ("subtitles", _) => ShellCommand::Subtitles { on },
                _ => ShellCommand::LiveTalk { on },
            };
            let response = capture_request(state, command)?;
            anyhow::ensure!(response.ok, "{}", response.message);
            Ok(json!({"state":response.values.get(operation)}))
        }
        "sound-apps" => Ok(json!({"apps":crate::capture::computer_sound::apps()})),
        "modules" => Ok(serde_json::to_value(crate::modules::inventory(
            &AppConfig::load()?,
        ))?),
        "webgpu-adapters" => Ok(json!({"adapters":crate::modules::scan_webgpu_adapters()})),
        // {"changes":{"general.ui_theme":"dark"}}: all of them, or none if one is wrong.
        "set" => {
            let changes = body["changes"].as_object().context("Missing changes")?;
            change_settings(state, |config| {
                config.set(
                    changes
                        .iter()
                        .map(|(key, value)| (key.as_str(), value.clone())),
                )
            })
        }
        // {"keys":["output"]}
        "reset" => {
            let keys: Vec<&str> = body["keys"]
                .as_array()
                .context("Missing keys")?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            change_settings(state, |config| config.reset(&keys))
        }
        "first-run" => {
            crate::modules::fit_computer()?;
            change_settings(state, |_| Ok(()))
        }
        "choose-model" => {
            let feature = match body["feature"].as_str().unwrap_or("") {
                "stt" => crate::admin::Feature::Stt,
                "tts" => crate::admin::Feature::Tts,
                "say" => crate::admin::Feature::Say,
                "voice" => crate::admin::Feature::LiveTalk,
                "ocr" => crate::admin::Feature::Ocr,
                _ => anyhow::bail!("Unknown feature"),
            };
            let model = body["model"].as_str().context("Missing model")?;
            crate::choose::select(feature, model)?;
            let _ = capture_request(state, ShellCommand::ReloadConfig);
            let config = AppConfig::load()?;
            crate::reader::phrase_sounds(&config);
            Ok(json!({ "config": config }))
        }
        // {"feature":"stt","path":"..."}. The copy is ready when this answers {"id":...}.
        "add-model" => {
            let feature = serde_json::from_value(body["feature"].clone())?;
            let path = body["path"].as_str().context("Missing path")?;
            let engine = body["engine"].as_str();
            let id = crate::own_models::add(feature, Path::new(path), engine)?;
            let _ = capture_request(state, ShellCommand::ReloadConfig);
            Ok(json!({ "id": id }))
        }
        "assets" => {
            let catalog = crate::assets::catalog();
            let assets = catalog.iter().map(|asset|json!({"id":asset.id,"label":asset.label,"kind":asset.kind,
                "bytes":asset.bytes + asset.dependencies.iter().filter_map(|id|catalog.iter().find(|a|a.id==*id)).filter(|a|!crate::assets::installed_at(&crate::assets::root(),a)).map(|a|a.bytes).sum::<u64>(),
                "installed":crate::assets::installed_at(&crate::assets::root(),asset) || reader_core::routing::bundled_asset(&asset.id).is_some(),
                "available":crate::assets::available(asset),"directory":crate::assets::directory(&asset.id),"dependencies":asset.dependencies})).collect::<Vec<_>>();
            Ok(
                json!({"assets":assets,"progress":state.assets.status(),"jobs":state.assets.jobs(),"selection_revision":state.assets.selection_revision()}),
            )
        }
        "asset-action" => {
            let action: Value = serde_json::from_value(body)?;
            let id = action["id"].as_str().unwrap_or("");
            match action["action"].as_str().unwrap_or("") {
                "install" => state.assets.start(id)?,
                "cancel" => state.assets.cancel(id),
                "choose" => {
                    let _guard = state.config_lock.lock().expect("config lock");
                    if crate::modules::choose_runtime(id)? {
                        let _ = capture_request(state, ShellCommand::ReloadConfig);
                    }
                    state.assets.selection_changed();
                }
                "remove" if crate::own_models::is_folder(id) => {
                    let _guard = state.config_lock.lock().expect("config lock");
                    stop_reader()?;
                    crate::own_models::remove(id)?;
                    state.assets.selection_changed();
                }
                "remove" => {
                    let _guard = state.config_lock.lock().expect("config lock");
                    if id == crate::assets::NVIDIA_RUNTIME {
                        release_runtime_workers(state)?;
                    } else {
                        stop_reader()?;
                    }
                    if state.assets.remove(id)? {
                        let _ = capture_request(state, ShellCommand::ReloadConfig);
                    }
                }
                _ => anyhow::bail!("Unknown asset action"),
            }
            Ok(json!({"ok":true}))
        }
        "dictation-preview" => {
            let payload: DictationPreview = serde_json::from_value(body)?;
            let result = dictation_preview(state, payload)?;
            Ok(result)
        }
        "reader" => Ok(serde_json::to_value(crate::reader::state()?)?),
        "reader-status" => Ok(json!({"status":crate::reader::status()})),
        "reader-output-devices" => Ok(json!({"devices":crate::reader::output_devices()?})),
        "input-devices" => Ok(json!({"devices": input_devices(state)})),
        "reader-action" => {
            let payload: Value = serde_json::from_value(body)?;
            let name = payload["action"]
                .as_str()
                .context("Missing reading action")?;
            let message = crate::reader::action(name, payload["text"].as_str().unwrap_or(""))?;
            Ok(json!({"message":message}))
        }
        "reader-ocr" => {
            use crate::cli::Backend;
            let image = input_file(&body, MAX_IMAGE_FILE)?;
            let text = crate::reader::ConfiguredBackend::default().ocr_image(&image)?;
            Ok(json!({"text":text}))
        }
        "reader-save-text" => {
            let payload: Value = serde_json::from_value(body)?;
            let format = serde_json::from_value::<Format>(payload["format"].clone());
            let text = payload["text"].as_str().context("Missing text")?;
            let paths = save_new(
                &dirs::download_dir().context("Could not find the Downloads folder")?,
                payload["name"].as_str().unwrap_or_default(),
                &[(format.unwrap_or_default().extension(), text.to_owned())],
            )?;
            Ok(json!({"path":paths[0]}))
        }
        "reader-save-audio" => {
            use crate::cli::Backend;
            let payload: Value = serde_json::from_value(body)?;
            let path = download_names(
                &dirs::download_dir().context("Could not find the Downloads folder")?,
                payload["name"].as_str().unwrap_or_default(),
                "wav",
            )
            .find(|path| !path.exists())
            .context("Too many files with this name in Downloads")?;
            crate::reader::ConfiguredBackend::default().speak_text(
                payload["text"].as_str().context("Missing text")?,
                Some(&path),
                &Default::default(),
            )?;
            Ok(json!({"path":path}))
        }
        "preview-voice" => {
            let payload: Value = serde_json::from_value(body)?;
            let binding = serde_json::from_value(payload["binding"].clone())?;
            crate::reader::preview_voice(
                binding,
                payload["language"].as_str().unwrap_or("en"),
                payload["text"].as_str().unwrap_or(""),
                payload["session_id"].as_u64(),
            )?;
            Ok(json!({"ok":true}))
        }
        "preview-voice-level" => {
            let payload: Value = serde_json::from_value(body)?;
            let session_id = payload["session_id"]
                .as_u64()
                .context("Missing voice preview session")?;
            let rms = crate::reader::preview_voice_rms(session_id);
            let level = crate::capture::audio::visualizer_level_from_rms(rms);
            let waveform = crate::capture::overlay::waveform_for_level(level);
            Ok(json!({"waveform":waveform}))
        }
        "say" => {
            crate::reader::say(body["text"].as_str().context("Missing text")?)?;
            Ok(json!({"ok":true}))
        }
        // The sentences for one press, and how far their sounds are.
        "say-phrases" => {
            let sounds = crate::reader::phrase_sounds(&AppConfig::load()?);
            #[cfg(target_os = "android")]
            let making = crate::phone::state()["say_making"].take();
            #[cfg(not(target_os = "android"))]
            let making = crate::reader::status().unwrap_or_default()["say"]["making"].take();
            Ok(crate::reader::phrases_answer(sounds, making))
        }
        "say-make" => {
            crate::reader::say_make()?;
            Ok(json!({"ok":true}))
        }
        "say-status" => Ok(say_status(body["watched"] == true)),
        "say-prepare" => {
            crate::reader::say_prepare()?;
            Ok(json!({"ok":true}))
        }
        "say-stop" => {
            crate::reader::say_stop()?;
            Ok(json!({"ok":true}))
        }
        "reader-server-key" => {
            let key = reader_core::secrets::server_key()?
                .context("Start the local API before showing its token")?;
            Ok(json!({"token":key}))
        }
        "connection-secret" => {
            let payload: Value = serde_json::from_value(body)?;
            let slot = payload["slot"]
                .as_str()
                .context("credential slot is required")?;
            reader_core::secrets::validate_slot(slot)?;
            if payload["clear"] == true {
                reader_core::secrets::delete_connection_key(slot)?;
            }
            if let Some(key) = payload["value"]
                .as_str()
                .filter(|key| !key.trim().is_empty())
            {
                reader_core::secrets::set_connection_key(slot, key)?;
            }
            let saved = reader_core::secrets::connection_key(slot)
                .ok()
                .flatten()
                .is_some();
            Ok(json!({"saved":saved}))
        }
        "reader-secrets" => {
            let payload: Value = serde_json::from_value(body)?;
            if let Some(key) = payload["stt"].as_str().filter(|k| !k.trim().is_empty()) {
                secrets::set_stt_api_key(key)?;
            }
            if payload["clear_stt"].as_bool() == Some(true) {
                secrets::delete_stt_api_key()?;
            }
            if let Some(key) = payload["speech"].as_str().filter(|k| !k.trim().is_empty()) {
                reader_core::secrets::set_speech_key(key)?;
            }
            if let Some(key) = payload["ocr"].as_str().filter(|k| !k.trim().is_empty()) {
                reader_core::secrets::set_ocr_key(key)?;
            }
            if payload["clear_speech"].as_bool() == Some(true) {
                reader_core::secrets::delete_speech_key()?;
            }
            if payload["clear_ocr"].as_bool() == Some(true) {
                reader_core::secrets::delete_ocr_key()?;
            }
            Ok(json!({"ok":true}))
        }
        "provider-discovery" => {
            let discovery: crate::provider_discovery::DiscoveryRequest =
                serde_json::from_value(body)?;
            let saved = saved_discovery_key(&discovery)?;
            let result = crate::provider_discovery::discover(&discovery, saved)?;
            Ok(serde_json::to_value(result)?)
        }
        "keyboard-languages" => Ok(serde_json::to_value(
            crate::capture::input_language::keyboard_languages(),
        )?),
        "defaults" => Ok(json!({"config": AppConfig::default()})),
        "events" => events_operation(&body, state),
        "action" => action_operation(body, state),
        "cleanup-action" => cleanup_action_operation(body),
        "platform-action" => platform_action(body, state),
        "hotkey-capture" => {
            let options: Value = serde_json::from_value(body)?;
            hotkey_capture_operation(options["allow_caps_lock"].as_bool().unwrap_or(false))
        }
        _ => anyhow::bail!("Unknown settings operation: {operation}"),
    }
}

fn hotkey_capture_operation(_allow_caps_lock: bool) -> Result<Value> {
    #[cfg(windows)]
    {
        let result = capture_hotkey_with_ahk(_allow_caps_lock)?;
        Ok(result)
    }
    #[cfg(not(windows))]
    {
        Ok(json!({"error":"Shortcuts are assigned by your desktop environment"}))
    }
}

#[cfg(windows)]
fn capture_hotkey_with_ahk(allow_caps_lock: bool) -> Result<Value> {
    let (runtime, script) = locate_hotkey_recorder()?;
    let output = std::env::temp_dir().join(format!(
        "smalltalkai-hotkey-{}-{}.txt",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut command = std::process::Command::new(runtime);
    command.arg(script).arg(&output);
    if allow_caps_lock {
        command.arg("--allow-caps-lock");
    }
    let mut child = command
        .spawn()
        .context("starting the AutoHotkey shortcut recorder")?;
    // Release the recorder's global input hook if the Settings process exits.
    let _job = reader_core::windows_job::Job::attach(&child)
        .inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })
        .context("binding the shortcut recorder to Settings")?;
    let status = child.wait().context("waiting for the shortcut recorder")?;
    match status.code() {
        Some(1) => return Ok(json!({"cancelled": true})),
        Some(0 | 4) => {}
        _ => anyhow::bail!("shortcut recorder exited with {status}"),
    }
    let key = fs::read_to_string(&output)
        .context("reading the recorded shortcut")?
        .trim_start_matches('\u{feff}')
        .trim()
        .to_owned();
    let _ = fs::remove_file(output);
    anyhow::ensure!(!key.is_empty(), "shortcut recorder did not return a key");
    if status.success() {
        Ok(json!({"hotkey": key}))
    } else {
        Ok(json!({"unmodified_key": key}))
    }
}

#[cfg(windows)]
fn locate_hotkey_recorder() -> Result<(PathBuf, PathBuf)> {
    let exe_dir = std::env::current_exe()?
        .parent()
        .context("settings executable has no parent directory")?
        .to_path_buf();
    let cwd = std::env::current_dir()?;
    let scripts = [
        exe_dir.join("hotkey-recorder.ahk"),
        cwd.join("ahk").join("hotkey-recorder.ahk"),
    ];
    let script = scripts
        .into_iter()
        .find(|path| path.is_file())
        .context("hotkey-recorder.ahk was not found")?;
    let mut runtimes = vec![exe_dir.join("AutoHotkey64.exe")];
    for variable in ["ProgramFiles", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(variable) {
            let base = PathBuf::from(base);
            runtimes.push(base.join("AutoHotkey").join("v2").join("AutoHotkey64.exe"));
            runtimes.push(
                base.join("Programs")
                    .join("AutoHotkey")
                    .join("v2")
                    .join("AutoHotkey64.exe"),
            );
        }
    }
    let runtime = runtimes
        .into_iter()
        .find(|path| path.is_file())
        .context("AutoHotkey v2 was not found")?;
    Ok((runtime, script))
}

/// Whether the cleanup API key is saved. A locked desktop keyring only
/// answers once the user unlocks it, so this gives up after `limit` and returns `None`. The next
/// call then joins the lookup that is still running.
fn cleanup_key_saved(limit: Duration) -> Option<bool> {
    type Lookup = (bool, Option<bool>);
    static LOOKUP: Mutex<Lookup> = Mutex::new((false, None));
    static FINISHED: std::sync::Condvar = std::sync::Condvar::new();
    let mut lookup = LOOKUP.lock().expect("saved keys lock");
    if !lookup.0 {
        *lookup = (true, None);
        std::thread::spawn(|| {
            let saved = secrets::compatible_api_key().ok().flatten().is_some();
            *LOOKUP.lock().expect("saved keys lock") = (false, Some(saved));
            FINISHED.notify_all();
        });
    }
    let (lookup, _) = FINISHED
        .wait_timeout_while(lookup, limit, |lookup| lookup.0)
        .expect("saved keys lock");
    lookup.1
}

fn state_operation(state: &Backend) -> Result<Value> {
    let path = AppConfig::config_path();
    let mut config = match AppConfig::load() {
        Ok(config) => config,
        Err(error) => {
            return Ok(json!({
                "config":Value::Null,
                "config_path":path,
                "config_error":format!("{error:#}"),
                "ui_localization":crate::localization::state(crate::config::UiLanguage::Auto),
                "platform":std::env::consts::OS,
                "service_online":false,
                "microphones":[],
                "models":[]
            }))
        }
    };
    cleanup::apply_development_env(&mut config.cleanup);
    let models = crate::models::catalog_for_config(&config)
        .into_iter()
        .map(|model| json!({"family":model.family,"quant":model.quant,"file":model.file,"size_mb":model.size_mb,"recommended":model.recommended,"installed":model.installed,"languages":model.languages,"download_url":model.download_url}))
        .collect::<Vec<_>>();
    let service_online = capture_request(state, ShellCommand::Ping).is_ok();
    let microphones = if service_online {
        input_devices(state)
    } else {
        Vec::new()
    };
    let shortcut_state = linux_shortcut_state();
    let key_saved = cleanup_key_saved(Duration::from_millis(700));
    #[cfg(target_os = "android")]
    let phone = crate::phone::state();
    #[cfg(not(target_os = "android"))]
    let phone = Value::Null;
    Ok(json!({
        "config":config,
        "config_path":AppConfig::config_path(),
        "resolved_runtime_dir":config.parakeet_runtime_dir_path(),
        "runtime_ready":crate::modules::runtime_ready(Some(&config.parakeet_runtime_dir_path())),
        "resolved_model_dir":config.model_dir_path(),
        "ui_localization":crate::localization::state(config.general.ui_language),
        "platform":std::env::consts::OS,
        "service_online":service_online,
        "shortcut_state":shortcut_state,
        "linux_hotkeys":linux_hotkey_backend_state(),
        "linux_automation":linux_automation_state(),
        "microphones":microphones,
        "keyboard_languages":crate::capture::input_language::keyboard_languages(),
        "models":models,
        // `null` while a locked keyring has not answered yet.
        "cleanup_key_saved": key_saved,
        "phone": phone,
    }))
}

fn cleanup_action_operation(body: Value) -> Result<Value> {
    let body: CleanupActionRequest = serde_json::from_value(body)?;
    let config = if body.config.is_null() {
        AppConfig::load()?
    } else {
        serde_json::from_value(body.config)?
    };
    let value = match body.action.as_str() {
        "save_api_key" => {
            secrets::set_compatible_api_key(&body.secret)?;
            json!({"message":"API key saved in the operating-system vault","message_id":"api.keySaved","message_args":{}})
        }
        "delete_api_key" => {
            secrets::delete_compatible_api_key()?;
            json!({"message":"API key removed","message_id":"api.keyRemoved","message_args":{}})
        }
        "list_models" => {
            let models = cleanup::list_models(&config.cleanup)?;
            json!({"message":"Models refreshed","message_id":"api.modelsRefreshed","message_args":{},"models":models})
        }
        "test" => {
            let transcript = if body.transcript.trim().is_empty() {
                "uh hello jason no sorry Jayson comma this is a test".to_owned()
            } else {
                body.transcript
            };
            let result = cleanup::clean_transcript(&config.cleanup, &transcript, None)?;
            json!({"message":"Cleanup test passed","message_id":"api.testPassed","message_args":{},"result":result})
        }
        _ => anyhow::bail!("unsupported cleanup action"),
    };
    Ok(value)
}

#[cfg(target_os = "linux")]
fn linux_shortcut_state() -> Value {
    fs::read(AppConfig::local_data_dir().join("linux-shortcuts.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_else(|| json!({}))
}

#[cfg(target_os = "linux")]
fn linux_hotkey_backend_state() -> Value {
    fs::read(AppConfig::local_data_dir().join("linux-hotkey-backend.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_else(|| json!({"status":"not_started"}))
}

#[cfg(target_os = "linux")]
fn linux_automation_state() -> Value {
    let exists = |name: &str| {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
    };
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let release_value = |key: &str| {
        os_release
            .lines()
            .find_map(|line| {
                let (candidate, value) = line.split_once('=')?;
                (candidate == key).then(|| value.trim_matches('"').to_owned())
            })
            .unwrap_or_default()
    };
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Unknown desktop".into());
    json!({
        "session": if wayland { "Wayland" } else { "X11" },
        "desktop": desktop,
        "distro": release_value("PRETTY_NAME"),
        "distro_id": release_value("ID"),
        "wl_clipboard": exists("wl-copy") && exists("wl-paste"),
        "recommended": "portal",
        "portal": true,
        "start_command": "systemctl --user start smalltalkai-linux.service",
        "stop_command": "smalltalkai-linux shutdown"
    })
}

#[cfg(not(target_os = "linux"))]
fn linux_automation_state() -> Value {
    json!({})
}

#[cfg(not(target_os = "linux"))]
fn linux_shortcut_state() -> Value {
    json!({})
}

#[cfg(not(target_os = "linux"))]
fn linux_hotkey_backend_state() -> Value {
    json!({})
}

fn release_runtime_workers(state: &Backend) -> Result<()> {
    if state
        .capture
        .as_ref()
        .is_some_and(|capture| capture.state_file.is_file())
    {
        let result = capture_request(state, ShellCommand::PrepareFactoryReset)?;
        anyhow::ensure!(result.ok, "{}", result.message);
    }
    stop_reader()
}

/// Windows keeps the files of a loaded voice. The reader starts again when it is needed.
fn stop_reader() -> Result<()> {
    if crate::reader::status().is_some() {
        crate::reader::action("shutdown", "")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::reader::status().is_some() {
            anyhow::ensure!(
                Instant::now() < deadline,
                "Wait for Read aloud to stop, then try again"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn factory_reset(state: &Backend) -> Result<()> {
    let data = AppConfig::local_data_dir();
    let reader_data = crate::reader::data_dir();
    let mut paths = vec![crate::assets::root(), AppConfig::default().model_dir_path()];
    if reader_data == data.join("reader") {
        paths.push(reader_data);
    }
    let managed = paths
        .iter()
        .filter_map(|path| match fs::symlink_metadata(path) {
            Ok(_) => Some((|| {
                let resolved = fs::canonicalize(path)?;
                let parent = fs::canonicalize(path.parent().context("Data path has no parent")?)?;
                anyhow::ensure!(
                    resolved.parent() == Some(parent.as_path())
                        && resolved.file_name() == path.file_name(),
                    "Data directory redirects elsewhere: {}",
                    path.display()
                );
                Ok(resolved)
            })()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => Some(Err(error.into())),
        })
        .collect::<Result<Vec<_>>>()?;

    state.assets.cancel_and_clear(Duration::from_secs(20))?;
    release_runtime_workers(state)?;
    let _guard = state.config_lock.lock().expect("config lock");
    let shared = crate::config::lock_config()?;
    for path in managed {
        fs::remove_dir_all(&path).with_context(|| format!("deleting {}", path.display()))?;
    }
    AppConfig::default().save()?;
    drop(shared);
    if state
        .capture
        .as_ref()
        .is_some_and(|capture| capture.state_file.is_file())
    {
        let result = capture_request(state, ShellCommand::ReloadConfig)?;
        anyhow::ensure!(result.ok, "{}", result.message);
    }
    Ok(())
}

fn action_operation(body: Value, state: &Backend) -> Result<Value> {
    let body: ActionRequest = serde_json::from_value(body)?;
    let command = match body.action.as_str() {
        "refresh_models" => ShellCommand::RefreshModels,
        "download_model" => ShellCommand::DownloadModel {
            filename: body.filename,
        },
        "cancel_model_download" => ShellCommand::CancelModelDownload {
            filename: body.filename,
        },
        "remove_model" => ShellCommand::RemoveModel {
            filename: body.filename,
        },
        "test_model" => ShellCommand::TestModel {
            filename: if body.filename.is_empty() {
                None
            } else {
                Some(body.filename.clone())
            },
            language: body.language,
        },
        _ => anyhow::bail!("unsupported service action"),
    };
    let response = capture_request(state, command)?;
    let message_id = response.values.get("message_id").cloned();
    let message_args = response
        .values
        .get("message_args")
        .and_then(|args| serde_json::from_str::<Value>(args).ok())
        .unwrap_or_else(|| json!({}));
    if !response.ok {
        return Err(ServiceError {
            message: response.message,
            message_id,
            message_args,
        }
        .into());
    }
    Ok(
        json!({"message":response.message,"message_id":message_id,"message_args":message_args,"values":response.values}),
    )
}

/// Waits up to four seconds for capture-service events after `after`.
fn events_operation(body: &Value, state: &Backend) -> Result<Value> {
    let after = body["after"].as_u64().unwrap_or(0);
    let previous_pid = body["pid"].as_u64();
    let capture = state
        .capture
        .as_ref()
        .context("capture service is offline")?;
    let deadline = Instant::now() + Duration::from_secs(4);
    #[cfg(target_os = "android")]
    {
        let _ = (capture, deadline, previous_pid);
        let command = ShellCommand::PollEvents {
            after_seq: after,
            wait_ms: 4_000,
        };
        let response = crate::phone::command(command)?;
        return Ok(json!({"events":response.events, "pid":std::process::id()}));
    }
    #[cfg(not(target_os = "android"))]
    loop {
        let service = ServiceState::load(&capture.state_file)?;
        let restarted = previous_pid.is_some_and(|pid| pid != u64::from(service.pid));
        let response = capture_command(
            capture,
            &service,
            ShellCommand::PollEvents {
                after_seq: if restarted { 0 } else { after },
                wait_ms: if restarted { 0 } else { 1_000 },
            },
        )?;
        if restarted || !response.events.is_empty() || Instant::now() >= deadline {
            return Ok(json!({"events":response.events, "pid":service.pid}));
        }
    }
}

fn platform_action(body: Value, state: &Backend) -> Result<Value> {
    let body: ActionRequest = serde_json::from_value(body)?;
    if body.action == "focused_app" {
        std::thread::sleep(Duration::from_secs(3));
        let identity = focused_app_identity()?;
        return Ok(
            json!({"message":"Focused app detected","message_id":"api.focusedApp","message_args":{},"app_id":identity}),
        );
    }
    match body.action.as_str() {
        "open_config" => open_path(&AppConfig::config_path())?,
        "open_config_folder" => open_path(
            AppConfig::config_path()
                .parent()
                .context("config has no parent")?,
        )?,
        "open_speech_models" => open_path(&crate::own_models::folder(
            reader_core::routing::Feature::Stt,
        )?)?,
        "open_voices" => open_path(&crate::own_models::folder(
            reader_core::routing::Feature::Tts,
        )?)?,
        "open_image_models" => open_path(&crate::own_models::folder(
            reader_core::routing::Feature::Ocr,
        )?)?,
        "show_shortcuts" => {
            let response = capture_request(state, ShellCommand::ShowShortcuts)?;
            anyhow::ensure!(response.ok, "{}", response.message);
        }
        "open_typing_box" => {
            let name = format!("smalltalkai-settings{}", std::env::consts::EXE_SUFFIX);
            let mut box_ =
                std::process::Command::new(std::env::current_exe()?.with_file_name(name));
            box_.arg("--say");
            if let Some(capture) = &state.capture {
                box_.arg("--state-file").arg(&capture.state_file);
                if let Some(token) = &capture.token {
                    box_.arg("--service-token").arg(token);
                }
            }
            let mut child = box_.spawn().context("opening the typing box")?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        "open_cable_page" => open_path(Path::new("https://vb-audio.com/Cable/"))?,
        "configure_shortcuts" => shortcut_command("configure-shortcuts")?,
        "refresh_shortcuts" => shortcut_command("refresh-shortcuts")?,
        "unload_models" => {
            unload_models(state)?;
            return Ok(
                json!({"message":"All models unloaded","message_id":"api.modelsUnloaded","message_args":{}}),
            );
        }
        "exit_app" => {
            request_app_exit(state)?;
        }
        _ => anyhow::bail!("unsupported platform action"),
    }
    Ok(json!({"message":"Request opened","message_id":"api.requestOpened","message_args":{}}))
}

/// Ends every model worker, like the tray's "Unload all models".
fn unload_models(state: &Backend) -> Result<()> {
    let speech = if state.capture.is_some() {
        capture_request(state, ShellCommand::Cancel)
            .and_then(|_| capture_request(state, ShellCommand::UnloadModel))
            .and_then(|response| {
                anyhow::ensure!(response.ok, "{}", response.message);
                Ok(())
            })
    } else {
        Ok(())
    };
    // Free the reader's models even when the dictation service did not answer.
    crate::reader::action("unload", "")?;
    speech
}

#[cfg(target_os = "linux")]
fn request_app_exit(_: &Backend) -> Result<()> {
    let shell = std::env::current_exe()?.with_file_name("smalltalkai-linux");
    let mut command = Command::new(shell);
    command.arg("shutdown");
    let output = crate::common::clipboard::output_bounded(&mut command, Duration::from_secs(25))
        .context("requesting SmallTalkAI shutdown")?;
    anyhow::ensure!(
        output.status.success(),
        "SmallTalkAI could not exit ({})",
        output.status
    );
    Ok(())
}

#[cfg(windows)]
fn request_app_exit(state: &Backend) -> Result<()> {
    let response = capture_request(state, ShellCommand::RequestAppExit)?;
    anyhow::ensure!(response.ok, "{}", response.message);
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn request_app_exit(_: &Backend) -> Result<()> {
    anyhow::bail!("Desktop exit is unavailable on this platform")
}

#[cfg(target_os = "linux")]
fn desktop_window_helper() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    [
        exe.parent()
            .unwrap_or(Path::new("."))
            .join("smalltalkai-paste"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/bin/smalltalkai-paste"),
        PathBuf::from("resources/bin/smalltalkai-paste"),
    ]
    .into_iter()
    .find(|path| path.is_file())
    .context("focused-app detector is not installed")
}

#[cfg(target_os = "linux")]
fn focused_app_identity() -> Result<String> {
    let helper = desktop_window_helper()?;
    let output = Command::new(helper).arg("--active-app").output()?;
    anyhow::ensure!(
        output.status.success(),
        "The focused app does not expose an identity; enter it manually"
    );
    let identity = String::from_utf8(output.stdout)?.trim().to_owned();
    anyhow::ensure!(!identity.is_empty(), "The focused app identity is empty");
    Ok(identity)
}

#[cfg(windows)]
fn focused_app_identity() -> Result<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    unsafe {
        let window = GetForegroundWindow();
        anyhow::ensure!(!window.is_null(), "No foreground application was found");
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        anyhow::ensure!(pid != 0, "The foreground application has no process ID");
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        anyhow::ensure!(
            !process.is_null(),
            "The foreground application cannot be inspected"
        );
        let mut path = vec![0_u16; 32_768];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        anyhow::ensure!(ok != 0, "The foreground executable name could not be read");
        let path = String::from_utf16(&path[..len as usize])?;
        let identity = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .context("The foreground executable has no file name")?
            .to_owned();
        Ok(identity)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn focused_app_identity() -> Result<String> {
    anyhow::bail!("Focused-app detection is unavailable on this platform")
}

#[derive(Deserialize)]
struct DictationPreview {
    action: String,
    session_id: u64,
    language: Option<String>,
}

fn dictation_preview(state: &Backend, request: DictationPreview) -> Result<Value> {
    let session_id = request.session_id;
    let command = match request.action.as_str() {
        "start" => {
            let language = request.language.unwrap_or_else(|| "single".to_owned());
            anyhow::ensure!(
                !language.is_empty()
                    && language.len() <= 16
                    && language
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c == b'-'),
                "Invalid dictation language"
            );
            ShellCommand::StartRecording {
                session_id,
                target_window: None,
                preview_language: Some(language),
            }
        }
        "stop" => ShellCommand::StopRecordingPreview { session_id },
        "waveform" => ShellCommand::RecordingPreviewWaveform { session_id },
        "cancel" => ShellCommand::CancelRecordingPreview { session_id },
        _ => anyhow::bail!("Invalid dictation preview action"),
    };
    let capture = state
        .capture
        .as_ref()
        .context("capture service is offline")?;
    let service = ServiceState::load(&capture.state_file)?;
    let response = capture_command(capture, &service, command)?;
    anyhow::ensure!(response.ok, "{}", response.message);
    if request.action == "waveform" {
        let waveform = response
            .values
            .get("waveform")
            .context("Missing preview waveform")?;
        return Ok(json!({
            "waveform": waveform,
            "level_warning": response.values.get("level_warning"),
        }));
    }
    if request.action != "stop" {
        return Ok(json!({ "ok": true }));
    }
    let job = session_id.to_string();
    let mut after_seq = 0;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let response = capture_command(
            capture,
            &service,
            ShellCommand::PollEvents {
                after_seq,
                wait_ms: 1_000,
            },
        )?;
        for event in response.events {
            after_seq = event.seq;
            if event.kind != "cli_transcription" || event.values.get("job_id") != Some(&job) {
                continue;
            }
            if let Some(error) = event.values.get("error") {
                anyhow::bail!("{error}");
            }
            let text = event
                .values
                .get("text")
                .context("Missing preview transcript")?;
            anyhow::ensure!(
                !text.trim().is_empty(),
                "{}",
                crate::localization::tr("notice.noSpeech")
            );
            return Ok(json!({ "text": text }));
        }
        anyhow::ensure!(Instant::now() < deadline, "Dictation preview timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(target_os = "android")]
fn capture_request(_: &Backend, command: ShellCommand) -> Result<ShellResponse> {
    crate::phone::command(command)
}

#[cfg(not(target_os = "android"))]
fn capture_request(state: &Backend, command: ShellCommand) -> Result<ShellResponse> {
    let capture = state
        .capture
        .as_ref()
        .context("capture service is offline")?;
    let service = ServiceState::load(&capture.state_file)?;
    capture_command(capture, &service, command)
}

fn capture_command(
    capture: &CaptureConnection,
    service: &ServiceState,
    command: ShellCommand,
) -> Result<ShellResponse> {
    let token = service
        .authentication_token()
        .map(|token| token.trim().to_owned())
        .or_else(|error| capture.token.clone().context(error))?;
    anyhow::ensure!(
        service.protocol == SHELL_PROTOCOL_VERSION,
        "capture protocol mismatch"
    );
    let mut stream =
        TcpStream::connect_timeout(&service.loopback_address()?, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(6)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    write_json(
        &mut stream,
        &ClientMessage::Hello {
            protocol: SHELL_PROTOCOL_VERSION,
            token,
        },
    )?;
    match read_json::<ServerMessage>(&mut reader)? {
        ServerMessage::HelloAck { .. } => {}
        other => anyhow::bail!("capture handshake failed: {other:?}"),
    }
    let request_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64;
    write_json(
        &mut stream,
        &ClientMessage::Command {
            request_id,
            command,
        },
    )?;
    match read_json::<ServerMessage>(&mut reader)? {
        ServerMessage::Response {
            request_id: actual,
            response,
        } if actual == request_id => Ok(response),
        ServerMessage::Error { code, message } => anyhow::bail!("{code}: {message}"),
        other => anyhow::bail!("unexpected capture response: {other:?}"),
    }
}

fn input_devices(state: &Backend) -> Vec<Value> {
    capture_request(state, ShellCommand::ListInputs)
        .map(|response| parse_indexed_values(&response, "input"))
        .unwrap_or_default()
}

fn parse_indexed_values(response: &ShellResponse, prefix: &str) -> Vec<Value> {
    response
        .values
        .iter()
        .filter_map(|(key, name)| {
            let index = key
                .strip_prefix(&format!("{prefix}."))?
                .strip_suffix(".label")?;
            let id = response
                .values
                .get(&format!("{prefix}.{index}.id"))
                .cloned()
                .unwrap_or_else(|| name.clone());
            Some(json!({"id":id,"name":name.clone()}))
        })
        .collect()
}

fn saved_discovery_key(
    request: &crate::provider_discovery::DiscoveryRequest,
) -> Result<Option<String>> {
    if let Some(slot) = &request.key_slot {
        reader_core::secrets::validate_slot(slot)?;
        fn matches(value: &Value, slot: &str, url: &str) -> bool {
            match value {
                Value::Object(fields) => {
                    (fields.get("key_slot").and_then(Value::as_str) == Some(slot)
                        && fields
                            .get("base_url")
                            .and_then(Value::as_str)
                            .is_some_and(|saved| {
                                saved.trim().trim_end_matches('/')
                                    == url.trim().trim_end_matches('/')
                            }))
                        || fields.values().any(|value| matches(value, slot, url))
                }
                Value::Array(values) => values.iter().any(|value| matches(value, slot, url)),
                _ => false,
            }
        }
        let config = if request.feature == "stt" {
            serde_json::to_value(AppConfig::load()?.speech)?
        } else if request.feature == "tts" {
            let reading = crate::reader::load()?;
            json!([
                reading.speech.selection,
                reading.say.selection,
                reading.live_talk.selection
            ])
        } else {
            return Ok(None);
        };
        return if matches(&config, slot, &request.base_url) {
            reader_core::secrets::connection_key(slot)
        } else {
            Ok(None)
        };
    }
    let configured = match request.feature.as_str() {
        "stt" => AppConfig::load()?.speech.remote_openai_compatible.base_url,
        "cleanup" => AppConfig::load()?.cleanup.base_url,
        "tts" => {
            let speech = crate::reader::load()?.speech;
            match speech.provider {
                reader_core::SpeechProvider::OpenAiCompatible { base_url, .. } => base_url,
                _ => match speech.saved_remote {
                    Some(reader_core::SpeechProvider::OpenAiCompatible { base_url, .. }) => {
                        base_url
                    }
                    _ => String::new(),
                },
            }
        }
        "ocr" => {
            let ocr = crate::reader::load()?.ocr;
            match ocr.provider {
                reader_core::OcrProvider::OpenAiCompatible { base_url, .. } => base_url,
                _ => match ocr.saved_remote {
                    Some(reader_core::OcrProvider::OpenAiCompatible { base_url, .. }) => base_url,
                    _ => String::new(),
                },
            }
        }
        _ => String::new(),
    };
    let same = |a: &str, b: &str| a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/');
    if !same(&configured, &request.base_url) {
        return Ok(None);
    }
    Ok(match request.feature.as_str() {
        "stt" => secrets::stt_api_key()?,
        "cleanup" => secrets::compatible_api_key()?,
        "tts" => reader_core::secrets::speech_key()?,
        "ocr" => reader_core::secrets::ocr_key()?,
        _ => None,
    })
}

/// An image or recording the user picked.
fn input_file(body: &Value, limit: u64) -> Result<PathBuf> {
    let path = PathBuf::from(body["path"].as_str().context("Missing file path")?);
    let length = fs::metadata(&path)
        .with_context(|| format!("Could not open {}", path.display()))?
        .len();
    anyhow::ensure!(length > 0, "The file is empty");
    anyhow::ensure!(length <= limit, "The file is too large");
    Ok(path)
}

/// Free-to-try paths for a new file: "name.ext", then "name (2).ext" and so on.
fn download_names(
    folder: &Path,
    name: &str,
    extension: &'static str,
) -> impl Iterator<Item = PathBuf> {
    let stem = name
        .strip_suffix(extension)
        .and_then(|stem| stem.strip_suffix('.'))
        .unwrap_or(name);
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Most disks allow 255 bytes for a name, and the end needs some.
    let stem = &stem[..stem.floor_char_boundary(200)];
    let stem = match stem.trim_matches(['.', ' ']) {
        "" => "SmallTalkAI".to_owned(),
        stem => stem.to_owned(),
    };
    let folder = folder.to_path_buf();
    (1..1000).map(move |number| {
        folder.join(match number {
            1 => format!("{stem}.{extension}"),
            _ => format!("{stem} ({number}).{extension}"),
        })
    })
}

/// Writes new text files that share a name, without ever replacing an existing one.
pub(crate) fn save_new(
    folder: &Path,
    name: &str,
    files: &[(&'static str, String)],
) -> Result<Vec<PathBuf>> {
    save_files(folder, name, files, |_| false)
}

/// The same, but files may be replaced where `replace` says so.
pub(crate) fn save_files(
    folder: &Path,
    name: &str,
    files: &[(&'static str, String)],
    replace: impl Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>> {
    let Some((first, _)) = files.first() else {
        return Ok(Vec::new());
    };
    'names: for path in download_names(folder, name, first) {
        let paths: Vec<_> = files
            .iter()
            .map(|(end, _)| path.with_extension(end))
            .collect();
        if paths.iter().any(|path| path.exists() && !replace(path)) {
            continue;
        }
        for (path, (_, text)) in paths.iter().zip(files) {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(!replace(path))
                .create(true)
                .truncate(true)
                .open(path)
            {
                Ok(mut file) => std::io::Write::write_all(&mut file, text.as_bytes())?,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue 'names,
                Err(error) => {
                    return Err(error).with_context(|| format!("Could not save {}", path.display()))
                }
            }
        }
        return Ok(paths);
    }
    anyhow::bail!("Too many files with this name in {}", folder.display())
}

fn write_json<T: serde::Serialize>(stream: &mut TcpStream, value: &T) -> Result<()> {
    serde_json::to_writer(&mut *stream, value)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}
fn read_json<T: serde::de::DeserializeOwned>(reader: &mut impl BufRead) -> Result<T> {
    let mut line = String::new();
    anyhow::ensure!(
        reader.read_line(&mut line)? > 0,
        "capture closed connection"
    );
    Ok(serde_json::from_str(line.trim_end())?)
}

#[cfg(windows)]
fn open_path(path: &Path) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let operation = "open\0".encode_utf16().collect::<Vec<_>>();
    let target = path
        .to_str()
        .context("path is not Unicode")?
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    anyhow::ensure!(
        result as isize > 32,
        "Windows failed to open the path (ShellExecuteW code {})",
        result as isize
    );
    Ok(())
}
#[cfg(target_os = "linux")]
fn open_path(path: &Path) -> Result<()> {
    let mut child = Command::new("xdg-open").arg(path).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
#[cfg(not(any(windows, target_os = "linux")))]
fn open_path(_path: &Path) -> Result<()> {
    anyhow::bail!("opening a path is unsupported")
}

#[cfg(target_os = "linux")]
fn shortcut_command(command: &str) -> Result<()> {
    let executable = std::env::current_exe()?
        .parent()
        .context("settings executable has no directory")?
        .join("smalltalkai-linux");
    let output = Command::new(executable)
        .arg(command)
        .output()
        .context("requesting Linux shortcut configuration")?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn shortcut_command(_command: &str) -> Result<()> {
    anyhow::bail!("system shortcut configuration is only available on Linux")
}

#[cfg(test)]
mod tests {
    #[test]
    fn reader_text_is_saved_under_a_safe_new_name() {
        let folder = tempfile::tempdir().unwrap();
        let save = |name: &str| {
            let path = super::save_new(folder.path(), name, &[("txt", "نص".to_owned())])
                .unwrap()
                .remove(0);
            assert_eq!(path.parent().unwrap(), folder.path());
            path.file_name().unwrap().to_str().unwrap().to_owned()
        };
        assert_eq!(save("photo.txt"), "photo.txt");
        assert_eq!(save("photo.txt"), "photo (2).txt");
        assert_eq!(save("../../evil:name.txt"), "_.._evil_name.txt");
        assert_eq!(save(" . .txt"), "SmallTalkAI.txt");
        // Files of one transcript keep one name, also when only one of them is in the way.
        let both = [("json", "{}".to_owned()), ("txt", "a".to_owned())];
        let paths = super::save_new(folder.path(), "photo", &both).unwrap();
        assert!(paths[0].ends_with("photo (3).json") && paths[1].ends_with("photo (3).txt"));
        let long = "م".repeat(300);
        assert!(super::save_new(folder.path(), &long, &both).is_ok());
    }
}
