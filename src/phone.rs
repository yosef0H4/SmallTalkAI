//! The phone's side of [`crate::settings`]. The app itself takes the place of the dictation
//! service here: it downloads models, and Android's own parts do the recording and speaking.
use crate::capture::downloads::Downloads;
use crate::capture::events::{message, notice, EventBuffer};
use crate::common::shell_protocol::{NoticeLevel, ServiceEvent, ShellCommand, ShellResponse};
use crate::config::{AppConfig, InferenceDevice, ModelSelectionMode, SpeechProvider};
use anyhow::{Context, Result};
use reader_core::phone::call;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Settings operations that Kotlin answers.
const KOTLIN: &[&str] = &[
    "platform-action",
    "subtitles",
    "dictation-preview",
    "input-devices",
    "reader-action",
    "reader-ocr",
    "reader-save-text",
    "reader-save-audio",
    "preview-voice",
    "preview-voice-level",
    "say-make",
];

pub(crate) fn answer(operation: &str, body: &Value) -> Option<Result<Value>> {
    match operation {
        "reader-output-devices" => Some(Ok(json!({"devices":[]}))),
        _ if KOTLIN.contains(&operation) => Some(call(operation, body)),
        _ => None,
    }
}

/// Permissions and what else changes outside of this app.
pub(crate) fn state() -> Value {
    call("phone", &Value::Null).unwrap_or_default()
}

/// What the keyboard, the reader and the speech worker ask this code for.
pub fn ask(operation: &str, body: &Value) -> Result<Value> {
    let text = |name: &str| body[name].as_str().unwrap_or_default();
    match operation {
        "config" => Ok(serde_json::to_value(AppConfig::load()?)?),
        "defaults" => Ok(serde_json::to_value(AppConfig::default())?),
        "set" => {
            let changes = body.as_object().context("Missing changes")?;
            AppConfig::update(|config| {
                config.set(changes.iter().map(|(key, value)| (&**key, value.clone())))?;
                Ok(serde_json::to_value(config)?)
            })
        }
        "import" => import(text("text")).map(|()| Value::Null),
        // Every language some dictation model knows.
        "languages" => {
            let models = crate::models::catalog();
            let codes = models.iter().flat_map(|model| &model.languages);
            let codes =
                codes.filter_map(|name| Some(name.rsplit_once('(')?.1.trim_end_matches(')')));
            Ok(json!(codes.collect::<std::collections::BTreeSet<_>>()))
        }
        "route" => route(text("language"), body["file"].as_str()),
        "plan" => {
            let mut request = body.clone();
            let mut reading = AppConfig::load()?.reading;
            if body["binding"].is_object() {
                reading.speech.selection.mode = reader_core::routing::SelectionMode::SingleModel;
                reading.speech.selection.single = serde_json::from_value(body["binding"].clone())?;
            }
            // Type to talk has its own voice and rules, and keeps the sound of its sentences.
            let phrase = (body["say"] == true)
                .then(|| crate::reader::kept_phrase(text("text")))
                .transpose()?
                .flatten();
            if body["say"] == true {
                reading = reading.for_say();
            }
            request["config"] = serde_json::to_value(reading)?;
            let mut request: reader_core::launch::PlanRequest = serde_json::from_value(request)?;
            request.phrase = phrase;
            Ok(serde_json::to_value(reader_core::launch::plan(request)?)?)
        }
        // Every part of the sentence has its sound now.
        "say-kept" => {
            if let Some(phrase) = crate::reader::kept_phrase(text("text"))? {
                phrase.finish()?;
            }
            Ok(Value::Null)
        }
        "say-phrases" => {
            let sounds = crate::reader::phrase_sounds(&AppConfig::load()?);
            Ok(crate::reader::phrases_answer(sounds, Value::Null))
        }
        // {"old","new","at"}, as in `change_phrase`.
        "say-change" => {
            let mut place = 0;
            AppConfig::update(|config| {
                let mut all = crate::reader::phrases(config);
                let at = body["at"].as_u64().map(|at| at as usize);
                place = crate::reader::change_phrase(&mut all, text("old"), text("new"), at);
                config.set([("reading.say.phrases", json!(all))])
            })?;
            Ok(json!(place))
        }
        "subtitles" => subtitles(),
        // {"text"}, with "problem" when the words stayed as they were.
        "clean" => {
            let config = AppConfig::load()?.cleanup;
            Ok(
                match crate::cleanup::clean_transcript(&config, text("text"), None) {
                    Ok(cleaned) => json!({"text":cleaned.text}),
                    Err(error) => {
                        tracing::warn!(%error, "text cleanup failed");
                        json!({
                            "text":text("text"),
                            "problem":crate::cleanup::failure_id(&format!("{error:#}")),
                            "seconds":config.timeout_ms.div_ceil(1000),
                        })
                    }
                },
            )
        }
        // The speech worker is a process of its own, so it is handed the connection and its key.
        "transcribe-online" => {
            let connection = serde_json::from_value(body["connection"].clone())?;
            let bytes = std::fs::read(text("pcm"))?;
            let samples: Vec<i16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|two| i16::from_le_bytes(*two))
                .collect();
            let language = Some(text("language")).filter(|code| !code.is_empty());
            let said = crate::remote_stt::transcribe_pcm_with_key(
                &connection,
                &samples,
                language,
                text("key"),
                body["timed"] == true,
            )?;
            Ok(serde_json::to_value(said)?)
        }
        _ => anyhow::bail!("Unknown request {operation}"),
    }
}

/// The model and service that dictation in `language` uses, or how to run the model `file` for a test.
fn route(language: &str, file: Option<&str>) -> Result<Value> {
    let config = AppConfig::load()?;
    let speech = &config.speech;
    let language = crate::modules::keyboard_fallback(&config, language).unwrap_or(language);
    let online =
        file.is_none() && speech.provider_for(language) == SpeechProvider::RemoteOpenAiCompatible;
    let online = online.then(|| speech.remote_for(language));
    let key = online
        .as_ref()
        .map(crate::remote_stt::api_key)
        .transpose()?
        .flatten();
    let path = match file {
        Some(file) => Some(config.model_dir_path().join(file)),
        None => config.model_path_for(language),
    };
    let file = path
        .as_ref()
        .and_then(|path| path.file_name())
        .unwrap_or_default()
        .to_string_lossy();
    let engine = path
        .as_ref()
        .map_or("", |path| crate::models::model_engine(speech, path));
    let device = match speech.selection_mode {
        ModelSelectionMode::FollowKeyboard => speech.language_devices.get(language),
        ModelSelectionMode::SingleModel => None,
    };
    let device = *device.unwrap_or(&speech.inference_device);
    Ok(json!({
        "file":file,
        "path":path,
        "installed":path.as_ref().is_some_and(|path| path.is_file()),
        "parakeet":engine == "parakeet",
        "gpu":engine == "crispasr" && device == InferenceDevice::Gpu,
        "language":path.as_ref().map(|path| crate::models::transcription_language(speech, language, path)),
        "online":online,
        "key":key,
    }))
}

/// How the subtitles run and look. Their own process asks for this when it starts and when a
/// setting changes.
fn subtitles() -> Result<Value> {
    let config = AppConfig::load()?;
    let (path, device, threads) = crate::subtitles::choice(&config, &config.subtitles)?;
    let subtitles = &config.subtitles;
    let engine = crate::models::model_engine(&config.speech, &path);
    Ok(json!({
        "path":path,
        "parakeet":engine == "parakeet",
        "gpu":engine == "crispasr" && device == InferenceDevice::Gpu,
        "threads":threads.unwrap_or(0),
        "language":crate::models::transcription_language(&config.speech, &subtitles.language, &path),
        "microphone":subtitles.source == crate::config::SubtitleSource::Microphone,
        "idle_seconds":config.speech.idle_worker_timeout_secs,
        "text_size":subtitles.text_size,
        "lines":subtitles.lines,
        "transparency":subtitles.transparency,
        "inks":subtitles.inks(),
        "edge":subtitles.edge,
        "edge_color":subtitles.edge_color.0,
        "edge_size":subtitles.edge_size,
        "box_color":subtitles.box_color.0,
        "box_opacity":subtitles.box_opacity,
        "x":subtitles.x,
        "y":subtitles.y,
        "width":subtitles.width,
        "locked":subtitles.locked,
    }))
}

/// Replaces all settings with those of a file. A key stays only with the address it was saved
/// for, so a file from somebody else cannot send it to another server.
fn import(text: &str) -> Result<()> {
    let next = AppConfig::parse(text)?;
    let _lock = crate::config::lock_config()?;
    let before = AppConfig::load().unwrap_or_default();
    let (old, new) = (addresses(&before)?, addresses(&next)?);
    for (slot, address) in &new {
        if old.get(slot) != Some(address) {
            reader_core::secrets::delete_connection_key(slot)?;
        }
    }
    if before.cleanup.base_url != next.cleanup.base_url {
        crate::cleanup::secrets::delete_compatible_api_key()?;
    }
    next.save()
}
fn addresses(config: &AppConfig) -> Result<BTreeMap<String, String>> {
    fn collect(value: &Value, found: &mut BTreeMap<String, String>) {
        if let (Some(slot), Some(address)) =
            (value["key_slot"].as_str(), value["base_url"].as_str())
        {
            found.insert(slot.to_owned(), address.to_owned());
        }
        match value {
            Value::Object(all) => all.values().for_each(|value| collect(value, found)),
            Value::Array(all) => all.iter().for_each(|value| collect(value, found)),
            _ => {}
        }
    }
    let mut found = BTreeMap::new();
    collect(&serde_json::to_value(config)?, &mut found);
    Ok(found)
}

struct Service {
    parts: Mutex<(EventBuffer, Downloads)>,
    happened: Condvar,
}
fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(|| Service {
        parts: Mutex::new((
            EventBuffer::default(),
            Downloads::new(Arc::new(|news| {
                let changed = with(|events, downloads| downloads.news(news, events));
                if changed {
                    reload();
                }
            })),
        )),
        happened: Condvar::new(),
    })
}
fn with<T>(work: impl FnOnce(&mut EventBuffer, &mut Downloads) -> T) -> T {
    let service = service();
    let mut parts = service.parts.lock().unwrap_or_else(PoisonError::into_inner);
    let (events, downloads) = &mut *parts;
    let result = work(events, downloads);
    drop(parts);
    service.happened.notify_all();
    result
}
fn push(event: ServiceEvent) {
    with(|events, _| events.push(event));
}
/// The keyboard and the reader hold a copy of the settings.
fn reload() {
    let _ = call("settings-changed", &Value::Null);
}

fn answered(result: Result<Value>) -> ShellResponse {
    match result {
        Ok(_) => ShellResponse::ok(""),
        Err(error) => ShellResponse::error(format!("{error:#}")),
    }
}

/// What the dictation service does on a computer.
pub(crate) fn command(command: ShellCommand) -> Result<ShellResponse> {
    Ok(match command {
        ShellCommand::Ping => ShellResponse::ok("ready"),
        ShellCommand::ReloadConfig => {
            reload();
            ShellResponse::ok("reloaded")
        }
        ShellCommand::DownloadModel { filename } => {
            let config = AppConfig::load()?;
            with(|events, downloads| downloads.start(&config, filename, events))
        }
        ShellCommand::CancelModelDownload { filename } => {
            with(|events, downloads| downloads.cancel(filename, events))
        }
        ShellCommand::RemoveModel { filename } => {
            let removed = with(|_, downloads| downloads.remove_model(&filename));
            reload();
            match removed {
                Ok(_) => message(true, "capture.modelRemoved"),
                Err(response) => response,
            }
        }
        ShellCommand::RefreshModels => {
            crate::models::refresh_catalog_cache()?;
            message(true, "api.modelsRefreshed")
        }
        ShellCommand::TestModel { filename, .. } => {
            std::thread::spawn(move || {
                push(match call("test-model", &json!({"filename":filename})) {
                    Ok(took) => {
                        let mut event = ServiceEvent::simple("model_test_complete");
                        for name in ["audio_seconds", "seconds"] {
                            event.values.insert(name.into(), took[name].to_string());
                        }
                        event
                    }
                    Err(error) => {
                        tracing::warn!(%error, "model test failed");
                        notice(NoticeLevel::Error, "notice.testFailed")
                    }
                });
            });
            message(true, "capture.modelTestQueued")
        }
        ShellCommand::PollEvents { after_seq, wait_ms } => {
            let service = service();
            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            let mut parts = service.parts.lock().unwrap_or_else(PoisonError::into_inner);
            while parts.0.next_seq == after_seq {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                parts = service
                    .happened
                    .wait_timeout(parts, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            parts.0.response(after_seq)
        }
        ShellCommand::Cancel | ShellCommand::UnloadModel => answered(call("unload", &Value::Null)),
        ShellCommand::PrepareFactoryReset => {
            if with(|_, downloads| downloads.cancel_all()) {
                return Ok(ShellResponse::error(
                    "Wait for the dictation download to stop, then try again",
                ));
            }
            answered(call("unload", &Value::Null))
        }
        _ => ShellResponse::error("Not available on a phone"),
    })
}
