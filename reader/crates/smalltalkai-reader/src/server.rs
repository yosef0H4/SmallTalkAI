//! The HTTP server with the OpenAI-like API.
use super::*;

pub(crate) struct ServerJob {
    pub(crate) id: String,
    pub(crate) generation: u64,
    pub(crate) owner: String,
    pub(crate) state: Mutex<String>,
    pub(crate) events: Mutex<Vec<serde_json::Value>>,
    pub(crate) manifest: Mutex<Option<serde_json::Value>>,
    pub(crate) audio: Mutex<Option<(Vec<u8>, String)>>,
    pub(crate) created: Instant,
    pub(crate) lifetime: request_lifetime::RequestLifetime,
}

pub(crate) struct RequestFinishGuard {
    pub(crate) lifetime: request_lifetime::RequestLifetime,
    pub(crate) transferred: bool,
}

impl Drop for RequestFinishGuard {
    fn drop(&mut self) {
        if !self.transferred {
            self.lifetime.finish();
        }
    }
}

pub(crate) const MAX_SERVER_JOBS: usize = 32;

pub(crate) const MAX_ACTIVE_SERVER_JOBS: usize = 8;

pub(crate) const MAX_SERVER_JOB_AUDIO: usize = 16 * 1024 * 1024;

pub(crate) const MAX_SERVER_AUDIO_STORAGE: usize = 64 * 1024 * 1024;

pub(crate) fn push_job_event(job: &ServerJob, kind: &str, detail: serde_json::Value) {
    let mut events = job
        .events
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let sequence = next_job_event_sequence(&events);
    events.push(serde_json::json!({"job_id":job.id,"generation":job.generation,"sequence":sequence,"type":kind,"created_ms":job.created.elapsed().as_millis(),"data":detail}));
    if events.len() > 128 {
        events.remove(0);
    }
}

pub(crate) fn next_job_event_sequence(events: &[serde_json::Value]) -> u64 {
    events
        .last()
        .and_then(|event| event.get("sequence"))
        .and_then(serde_json::Value::as_u64)
        .map_or(0, |sequence| sequence.saturating_add(1))
}

pub(crate) fn ocr_server_image(
    app: &App,
    bytes: &[u8],
    unload_epoch: u64,
    lifetime: &request_lifetime::RequestLifetime,
) -> Result<String> {
    anyhow::ensure!(
        bytes.len() <= 12 * 1024 * 1024,
        "image exceeds the 12 MiB limit"
    );
    let capture = data_dir().join("capture");
    std::fs::create_dir_all(&capture)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&capture, std::fs::Permissions::from_mode(0o700))?;
    }
    let path = capture.join(format!("server-{}.img", Uuid::new_v4()));
    let _image_cleanup = privacy::TemporaryFile::create(path.clone(), bytes)?;
    let saved = app.inner.store.load()?;
    let keyboard =
        if saved.ocr.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard {
            query_keyboard_language().ok()
        } else {
            None
        };
    let config = saved.routed(reader_core::routing::Feature::Ocr, keyboard.as_deref())?;
    lifetime.set_stage(reader_core::request_budget::RequestStage::LoadingModel);
    let result = run_ocr(
        app,
        &config,
        &path,
        config.server.max_image_pixels,
        false,
        || {
            app.inner.server_unload_epoch.load(Ordering::Acquire) == unload_epoch
                && lifetime.check().is_ok()
        },
        Some(lifetime),
    );
    let _ = std::fs::remove_file(path);
    result
}

pub(crate) struct MediaOptions<'a> {
    pub(crate) voice: Option<&'a str>,
    pub(crate) speed: f32,
    pub(crate) max_samples: usize,
    pub(crate) request_id: Option<&'a str>,
    pub(crate) lifetime: Option<&'a request_lifetime::RequestLifetime>,
    pub(crate) current: &'a dyn Fn() -> bool,
}

pub(crate) struct SynthesisOptions<'a> {
    pub(crate) priority: bool,
    pub(crate) starts_in_code: bool,
    pub(crate) voice: &'a str,
    pub(crate) speed: f32,
    pub(crate) request_id: Option<&'a str>,
    pub(crate) lifetime: Option<&'a request_lifetime::RequestLifetime>,
    pub(crate) current: &'a dyn Fn() -> bool,
}

pub(crate) fn collect_routed_media(
    worker: &Arc<WorkerSupervisor>,
    config: AppConfig,
    text: &str,
    options: MediaOptions<'_>,
    mut on_unit: impl FnMut(&SpeechUnit, usize, usize),
) -> Result<(Vec<i16>, AppConfig)> {
    let mut samples = Vec::new();
    let max_samples = options.max_samples;
    let route = synthesize_media_units(worker, config, text, options, |unit, pcm, rate| {
        let start = samples.len();
        media_routing::append_pcm(&mut samples, pcm, rate, max_samples)?;
        on_unit(unit, start, samples.len() - start);
        Ok(())
    })?;
    Ok((samples, route))
}

pub(crate) fn synthesize_media_units(
    worker: &Arc<WorkerSupervisor>,
    config: AppConfig,
    text: &str,
    options: MediaOptions<'_>,
    mut on_unit: impl FnMut(&SpeechUnit, &[i16], u32) -> Result<()>,
) -> Result<AppConfig> {
    privacy::text_metadata("tts", text);
    let mut route = config;
    for unit in plan_speech(text, route.speech.processing_mode)? {
        anyhow::ensure!((options.current)(), "speech rendering was cancelled");
        route = media_routing::unit_route(&route, &unit.text)?;
        if reader_core::launch::prepare_speech_text(&route, &unit.text, unit.starts_in_code)
            .trim()
            .is_empty()
        {
            continue;
        }
        let (pcm, rate) = worker.collect(
            &route,
            &unit.text,
            SynthesisOptions {
                priority: false,
                starts_in_code: unit.starts_in_code,
                voice: options.voice.unwrap_or(&route.speech.voice),
                speed: options.speed,
                request_id: options.request_id,
                lifetime: options.lifetime,
                current: options.current,
            },
        )?;
        anyhow::ensure!((options.current)(), "speech rendering was cancelled");
        on_unit(&unit, &pcm, rate)?;
    }
    Ok(route)
}

pub(crate) fn server_tts_models() -> Vec<serde_json::Value> {
    let mut models = vec![
        serde_json::json!({"id":"kokoro-v1","object":"model","owned_by":"smalltalkai-reader","capabilities":["tts"]}),
    ];
    let assets = reader_core::config::data_dir()
        .parent()
        .unwrap()
        .join("assets");
    if reader_core::routing::asset_installed("supertonic3", &assets) {
        models.push(serde_json::json!({"id":"supertonic3","object":"model","owned_by":"smalltalkai-reader","capabilities":["tts"]}));
    }
    for entry in reader_core::routing::registry().models {
        if reader_core::speakers::of(&entry.id).is_some()
            && reader_core::routing::asset_installed(&entry.asset, &assets)
        {
            models.push(serde_json::json!({"id":entry.id,"object":"model","owned_by":"smalltalkai-reader","capabilities":["tts"]}));
        }
    }
    models
}

pub(crate) fn server_voices() -> Vec<serde_json::Value> {
    reader_core::kokoro::voices()
        .iter()
        .map(|voice| serde_json::json!({"id":voice.id,"model":"kokoro-v1","language":voice.language}))
        .chain((0..10).map(|id| serde_json::json!({"id":format!("sid:{id}"),"model":"supertonic3"})))
        .chain(
            reader_core::routing::registry()
                .models
                .iter()
                .flat_map(|model| {
                    let speakers = reader_core::speakers::of(&model.id).unwrap_or_default();
                    speakers.iter().map(|voice| serde_json::json!({"id":voice.id,"model":model.id,"language":"en"}))
                })
                .collect::<Vec<_>>(),
        )
        .collect()
}

/// What the client asked for: a language, or a voice that speaks only one. Guessing again
/// for every tiny chunk could change the language in the middle of a page.
pub(crate) fn server_speech_language(input: &serde_json::Value) -> Option<String> {
    input["language"].as_str().map(str::to_owned).or_else(|| {
        input["voice"]
            .as_str()
            .and_then(reader_core::kokoro::find)
            .map(|voice| voice.language.to_owned())
    })
}

pub(crate) fn server_tts_route(
    config: &AppConfig,
    input: &serde_json::Value,
    text: &str,
) -> Result<AppConfig> {
    let available = server_tts_models();
    let allowed: Vec<_> = available
        .iter()
        .filter_map(|model| model["id"].as_str())
        .collect();
    let requested = requested_server_model(input, "kokoro-v1", &allowed)?;
    let model = if requested == "kokoro-v1" {
        "kokoro"
    } else {
        requested.as_str()
    };
    let registry = reader_core::routing::registry();
    let entry = registry
        .models
        .iter()
        .find(|entry| entry.id == model)
        .context("unknown speech model")?;
    let assets = reader_core::config::data_dir()
        .parent()
        .context("missing asset directory")?
        .join("assets");
    let existing = std::iter::once(&config.speech.selection.single)
        .chain(config.speech.selection.languages.values())
        .find(|binding| {
            binding.model.as_deref() == Some(model)
                && binding.runtime.as_ref().is_some_and(|id| {
                    registry.runtimes.iter().any(|runtime| {
                        runtime.id == *id
                            && reader_core::routing::runtime_installed(runtime, &assets)
                    })
                })
        });
    let mut binding = existing.cloned().unwrap_or_default();
    if binding.runtime.is_none() {
        binding.runtime = registry
            .runtimes
            .iter()
            .find(|runtime| {
                runtime.feature == reader_core::routing::Feature::Tts
                    && runtime.engine == entry.engine
                    && runtime.backend == "cpu"
                    && reader_core::routing::runtime_installed(runtime, &assets)
            })
            .map(|runtime| runtime.id.clone());
    }
    binding.model = Some(model.into());
    binding.remote = None;
    let mut selected = config.clone();
    selected.speech.provider = if model == "supertonic3" {
        SpeechProvider::LocalSupertonic
    } else {
        SpeechProvider::LocalKokoro
    };
    selected.speech.selection.mode = reader_core::routing::SelectionMode::SingleModel;
    selected.speech.selection.single = binding;
    if let Some(language) = server_speech_language(input) {
        selected.speech.selection.single.language = Some(language);
    }
    selected.routed_text(text, None)
}

pub(crate) fn routed_media_config(config: &AppConfig, text: &str) -> Result<AppConfig> {
    let keyboard =
        if config.speech.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard {
            query_keyboard_language().ok()
        } else {
            None
        };
    config.routed_text(text, keyboard.as_deref())
}

pub(crate) fn server_tts_in_use(inner: &Arc<AppInner>) -> bool {
    let now = Instant::now();
    let has_leases = {
        let mut leases = inner
            .warmups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        leases.retain(|_, (_, expires)| *expires > now);
        !leases.is_empty()
    };
    let active = inner
        .active_server_job
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some();
    let queued = inner
        .server_jobs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .values()
        .any(|job| {
            matches!(
                job.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_str(),
                "queued" | "running"
            )
        });
    has_leases || active || queued
}

pub(crate) fn server_worker_in_use(inner: &Arc<AppInner>) -> bool {
    server_tts_in_use(inner) || desktop_tts_in_use(inner)
}

pub(crate) fn desktop_tts_in_use(inner: &Arc<AppInner>) -> bool {
    let has_session = inner
        .session
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some();
    has_session || !audio_is_idle(&inner.audio)
}

// Call only while `server_job_gate` is held. This serializes retirement with
// compatibility requests, warmup, and job transitions.
pub(crate) fn retire_server_worker_if_idle_locked(inner: &Arc<AppInner>) -> Result<bool> {
    let Some(incarnation) = inner.tts.incarnation() else {
        return Ok(false);
    };
    if server_worker_in_use(inner) {
        return Ok(false);
    }
    let seconds = inner.store.load()?.playback.keep_warm_seconds;
    let epoch = inner.server_idle_epoch.fetch_add(1, Ordering::AcqRel) + 1;
    let weak = Arc::downgrade(inner);
    inner.server_idle_timer.schedule(
        Instant::now() + Duration::from_secs(u64::from(seconds)),
        move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let _gate = inner
                .server_job_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if inner.server_idle_epoch.load(Ordering::Acquire) == epoch {
                let _ = inner
                    .tts
                    .retire_if(Some(&incarnation), || !server_worker_in_use(&inner));
            }
        },
    );
    Ok(false)
}

pub(crate) fn with_server_worker<T>(
    inner: &Arc<AppInner>,
    lifetime: &request_lifetime::RequestLifetime,
    operation: impl FnOnce(&Arc<WorkerSupervisor>) -> Result<T>,
) -> Result<T> {
    let _guard = acquire_server_job_gate(inner, lifetime)?;
    *inner
        .active_server_job
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(lifetime.request_id().to_owned());
    lifetime.set_stage(if inner.tts.incarnation().is_none() {
        reader_core::request_budget::RequestStage::LoadingModel
    } else {
        reader_core::request_budget::RequestStage::Inference
    });
    lifetime.check()?;
    let result = operation(&inner.tts);
    *inner
        .active_server_job
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let _ = retire_server_worker_if_idle_locked(inner);
    result
}

pub(crate) fn acquire_server_job_gate<'a>(
    inner: &'a Arc<AppInner>,
    lifetime: &request_lifetime::RequestLifetime,
) -> Result<std::sync::MutexGuard<'a, ()>> {
    lifetime.check()?;
    lifetime.set_stage(reader_core::request_budget::RequestStage::Queued);
    loop {
        lifetime.check()?;
        match inner.server_job_gate.try_lock() {
            Ok(guard) => {
                lifetime.check()?;
                return Ok(guard);
            }
            Err(std::sync::TryLockError::Poisoned(error)) => {
                lifetime.check()?;
                return Ok(error.into_inner());
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

pub(crate) fn requested_server_model(
    value: &serde_json::Value,
    default: &str,
    allowed: &[&str],
) -> Result<String> {
    let Some(model) = value.get("model") else {
        return Ok(default.to_owned());
    };
    let model = model.as_str().context("model must be a string")?;
    anyhow::ensure!(
        allowed.contains(&model),
        "unsupported model '{model}'; available model: {}",
        allowed.join(", ")
    );
    Ok(model.to_owned())
}

pub(crate) fn acquire_media_bridge<'a>(
    bridge: &'a Mutex<Option<MediaBridge>>,
    lifetime: &request_lifetime::RequestLifetime,
) -> Result<std::sync::MutexGuard<'a, Option<MediaBridge>>> {
    use std::sync::TryLockError;
    lifetime.set_stage(reader_core::request_budget::RequestStage::Queued);
    loop {
        lifetime.check()?;
        match bridge.try_lock() {
            Ok(guard) => {
                lifetime.check()?;
                return Ok(guard);
            }
            Err(TryLockError::Poisoned(error)) => {
                lifetime.check()?;
                return Ok(error.into_inner());
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

impl MediaBridge {
    pub(crate) fn transcribe(
        &self,
        value: serde_json::Value,
        lifetime: &request_lifetime::RequestLifetime,
        mut on_delta: impl FnMut(&str) -> Result<()>,
    ) -> Result<serde_json::Value> {
        let (reply, response) = mpsc::channel();
        self.requests
            .send(MediaBridgeRequest { value, reply })
            .context("media bridge stopped accepting requests")?;
        loop {
            lifetime.check()?;
            let wait = lifetime
                .remaining()
                .context("media bridge request has no remaining deadline")?;
            match response.recv_timeout(wait) {
                Ok(Ok(value)) => {
                    lifetime.check()?;
                    if let Some(delta) = value["delta"].as_str() {
                        on_delta(delta)?;
                        continue;
                    }
                    return Ok(value);
                }
                Ok(Err(error)) => anyhow::bail!("{error}"),
                Err(RecvTimeoutError::Timeout) => lifetime.check()?,
                Err(RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("media bridge stopped before returning a response")
                }
            }
        }
    }
}

pub(crate) fn api_invalid_request(
    error: &anyhow::Error,
) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    server_json(
        400,
        &serde_json::json!({"error":{"message":error.to_string(),"type":"invalid_request_error"}}),
    )
}

pub(crate) fn run_api_transcription(
    app: &App,
    lifetime: &request_lifetime::RequestLifetime,
    upload: AudioUpload,
    on_delta: impl FnMut(&str) -> Result<()>,
) -> Result<serde_json::Value> {
    let audio_dir = reader_core::config::data_dir().join("requests");
    std::fs::create_dir_all(&audio_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&audio_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let path = audio_dir.join(format!(
        "transcription-{}.{}",
        Uuid::new_v4(),
        upload.extension
    ));
    let _audio_cleanup = privacy::TemporaryFile::create(path.clone(), &upload.audio)?;
    drop(upload.audio);
    let mut bridge = acquire_media_bridge(&app.inner.media_bridge, lifetime)?;
    let running = bridge
        .as_mut()
        .map(|process| process.child.try_wait().map(|status| status.is_none()))
        .transpose()?
        .unwrap_or(false);
    if !running {
        *bridge = Some(start_media_bridge()?);
    }
    let process = bridge
        .as_ref()
        .context("transcription bridge did not start")?;
    lifetime.set_stage(if running {
        reader_core::request_budget::RequestStage::Inference
    } else {
        reader_core::request_budget::RequestStage::LoadingModel
    });
    let request = serde_json::json!({
        "path": path,
        "language": upload.language,
        "response_format": upload.format,
        "processing_mode": upload.processing.mode,
        "stream": upload.processing.stream,
    });
    let value = match process.transcribe(request, lifetime, on_delta) {
        Ok(value) => value,
        Err(error) => {
            bridge.take();
            return Err(error);
        }
    };
    anyhow::ensure!(
        value.get("error").is_none(),
        "{}",
        value["error"].as_str().unwrap_or("transcription failed")
    );
    anyhow::ensure!(
        value["text"].is_string(),
        "transcription bridge response has no transcript text"
    );
    Ok(value)
}

pub(crate) fn respond_api_transcription(
    app: &App,
    lifetime: &request_lifetime::RequestLifetime,
    request: tiny_http::Request,
    body: Vec<u8>,
) -> Result<()> {
    let content_type = request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Content-Type"))
        .and_then(|header| std::str::from_utf8(header.value.as_bytes()).ok())
        .unwrap_or("");
    let parsed = parse_audio_upload(content_type, &body);
    drop(body);
    let upload = match parsed {
        Ok(upload) => upload,
        Err(error) => {
            request.respond(api_invalid_request(&error))?;
            return Ok(());
        }
    };
    if upload.processing.stream {
        let mut stream = audio_http::Stream::start(request, "text/event-stream")?;
        let result = run_api_transcription(app, lifetime, upload, |delta| {
            stream.event(serde_json::json!({"type":"transcript.text.delta","delta":delta}))
        });
        match result {
            Ok(said) => stream
                .event(serde_json::json!({"type":"transcript.text.done","text":said["text"]}))?,
            Err(error) => stream
                .event(serde_json::json!({"type":"error","error":{"message":error.to_string()}}))?,
        }
        stream.finish()?;
    } else {
        let format = upload.format;
        let response = match run_api_transcription(app, lifetime, upload, |_| Ok(())) {
            // Only plain JSON has no body of its own.
            Ok(said) => match said["body"].as_str() {
                None => server_json(200, &said),
                Some(body) => {
                    let kind = format!("Content-Type: {}", format.content_type());
                    let kind = kind.parse::<tiny_http::Header>();
                    tiny_http::Response::from_string(body)
                        .with_header(kind.map_err(|()| anyhow::anyhow!("invalid header"))?)
                }
            },
            Err(error) => api_invalid_request(&error),
        };
        request.respond(response)?;
    }
    Ok(())
}

pub(crate) struct ApiSpeech<'a> {
    pub(crate) route: AppConfig,
    pub(crate) text: &'a str,
    pub(crate) voice: Option<&'a str>,
    pub(crate) speed: f32,
    pub(crate) format: &'a str,
    pub(crate) stream: bool,
}

pub(crate) fn parse_api_speech<'a>(
    config: &AppConfig,
    input: &'a serde_json::Value,
) -> Result<ApiSpeech<'a>> {
    let text = input["input"]
        .as_str()
        .context("request requires input text")?;
    anyhow::ensure!(
        text.len() <= config.server.max_text_bytes,
        "speech input exceeds configured text limit"
    );
    let speed = input["speed"]
        .as_f64()
        .unwrap_or(config.speech.speed.into()) as f32;
    anyhow::ensure!(
        (0.5..=2.0).contains(&speed),
        "speed must be between 0.5 and 2.0"
    );
    let stream_format = input["stream_format"].as_str();
    anyhow::ensure!(
        stream_format.is_none_or(|value| value == "audio"),
        "stream_format must be audio"
    );
    let processing = audio_http::Processing::new(
        input["processing_mode"].as_str(),
        input["stream"].as_bool().unwrap_or(false) || stream_format == Some("audio"),
    )?;
    let format = input["response_format"]
        .as_str()
        .unwrap_or(if processing.stream { "pcm" } else { "wav" });
    anyhow::ensure!(
        matches!(format, "wav" | "pcm"),
        "response_format must be wav or pcm"
    );
    anyhow::ensure!(
        !processing.stream || format == "pcm",
        "streaming audio requires response_format pcm"
    );
    let mut route = server_tts_route(config, input, text)?;
    if let Some(mode) = processing.mode {
        route.speech.processing_mode = mode;
    }
    Ok(ApiSpeech {
        route,
        text,
        voice: input["voice"].as_str(),
        speed,
        format,
        stream: processing.stream,
    })
}

pub(crate) fn respond_api_speech_stream(
    app: &App,
    lifetime: &request_lifetime::RequestLifetime,
    request: tiny_http::Request,
    speech: ApiSpeech<'_>,
    unload_epoch: u64,
) -> Result<()> {
    let mut request = Some(request);
    let mut stream = None;
    let mut remaining = MAX_SERVER_JOB_AUDIO / 2;
    let result = with_server_worker(&app.inner, lifetime, |worker| {
        let current = || {
            !app.inner.shutdown.load(Ordering::Acquire)
                && app.inner.server_unload_epoch.load(Ordering::Acquire) == unload_epoch
                && lifetime.check().is_ok()
        };
        synthesize_media_units(
            worker,
            speech.route,
            speech.text,
            MediaOptions {
                voice: speech.voice,
                speed: speech.speed,
                max_samples: remaining,
                request_id: Some(lifetime.request_id()),
                lifetime: Some(lifetime),
                current: &current,
            },
            |_, pcm, rate| {
                let mut normalized = Vec::new();
                media_routing::append_pcm(&mut normalized, pcm, rate, remaining)?;
                remaining -= normalized.len();
                if normalized.is_empty() {
                    return Ok(());
                }
                if let Some(request) = request.take() {
                    stream = Some(audio_http::Stream::start(
                        request,
                        "audio/pcm;rate=24000;channels=1",
                    )?);
                }
                stream.as_mut().context("missing speech stream")?.send(
                    &normalized
                        .into_iter()
                        .flat_map(i16::to_le_bytes)
                        .collect::<Vec<_>>(),
                )
            },
        )
    });
    if let Some(request) = request {
        let error = result
            .err()
            .unwrap_or_else(|| anyhow::anyhow!("no readable speech remains"));
        request.respond(api_invalid_request(&error))?;
        return Ok(());
    }
    let route = result?;
    if let Err(error) = reading_hint::record(&route) {
        tracing::debug!(%error, "could not save last voice route");
    }
    stream.context("missing speech stream")?.finish()
}

pub(crate) fn handle_server_request(
    app: &App,
    token: &str,
    mut request: tiny_http::Request,
) -> Result<()> {
    use base64::Engine;
    use std::io::Read;
    let auth = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .map(|h| String::from_utf8_lossy(h.value.as_bytes()).to_string())
        .unwrap_or_default();
    if !auth.split_once(' ').is_some_and(|(scheme, value)| {
        scheme.eq_ignore_ascii_case("Bearer") && value.trim_start_matches(' ') == token
    }) {
        let response = server_json(
            401,
            &serde_json::json!({"error":{"message":"invalid bearer token","type":"authentication_error"}}),
        )
        .with_header(tiny_http::Header::from_bytes("WWW-Authenticate", "Bearer").unwrap());
        let _ = request.respond(response);
        return Ok(());
    }
    let client_session = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("X-SmallTalkAI-Session"))
        .map(|h| String::from_utf8_lossy(h.value.as_bytes()).to_string())
        .unwrap_or_default();
    let path = request.url().split('?').next().unwrap_or("").to_owned();
    if !matches!(
        request.method(),
        &tiny_http::Method::Post | &tiny_http::Method::Get | &tiny_http::Method::Delete
    ) {
        let _=request.respond(server_json(405,&serde_json::json!({"error":{"message":"method is not supported","type":"invalid_request_error"}})));
        return Ok(());
    }
    let config = app.inner.store.load()?;
    privacy::set_content_logging(config.privacy.log_content);
    let request_id = Uuid::new_v4().to_string();
    let lifetime = request_lifetime::RequestLifetime::new(
        request_id,
        path == "/v1/audio/transcriptions" || app.inner.tts.incarnation().is_none(),
        config.request_budgets,
    );
    let mut finish_guard = RequestFinishGuard {
        lifetime: lifetime.clone(),
        transferred: false,
    };
    let limit = if path == "/v1/chat/completions" || path == "/v1/responses" {
        16 * 1024 * 1024 + 1024 * 1024
    } else if path == "/v1/audio/transcriptions" {
        35 * 1024 * 1024
    } else {
        1_100_000
    };
    lifetime.set_stage(reader_core::request_budget::RequestStage::Queued);
    let mut body = Vec::new();
    lifetime.check()?;
    request
        .as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut body)?;
    if body.len() > limit {
        let _=request.respond(server_json(413,&serde_json::json!({"error":{"message":"request exceeds configured limit","type":"invalid_request_error"}})));
        return Ok(());
    }
    lifetime.check()?;
    if path == "/v1/audio/transcriptions" && *request.method() == tiny_http::Method::Post {
        return respond_api_transcription(app, &lifetime, request, body);
    }
    let unload_epoch = app.inner.server_unload_epoch.load(Ordering::Acquire);
    let speech_input = if path == "/v1/audio/speech" && *request.method() == tiny_http::Method::Post
    {
        match serde_json::from_slice(&body) {
            Ok(value) => Some(value),
            Err(error) => {
                request.respond(api_invalid_request(&error.into()))?;
                return Ok(());
            }
        }
    } else {
        None
    };
    let speech = match speech_input
        .as_ref()
        .map(|value| parse_api_speech(&config, value))
        .transpose()
    {
        Ok(speech) => speech,
        Err(error) => {
            request.respond(api_invalid_request(&error))?;
            return Ok(());
        }
    };
    if speech.as_ref().is_some_and(|speech| speech.stream) {
        return respond_api_speech_stream(app, &lifetime, request, speech.unwrap(), unload_epoch);
    }
    let result: Result<tiny_http::Response<std::io::Cursor<Vec<u8>>>> = (|| match path.as_str() {
        "/v1/audio/voices" if *request.method() == tiny_http::Method::Get => Ok(server_json(
            200,
            &serde_json::json!({"object":"list","data":server_voices()}),
        )),
        "/v1/models" => Ok(server_json(200, &{
            let mut models = server_tts_models();
            models.insert(0, serde_json::json!({"id":"configured-stt","object":"model","owned_by":"smalltalkai","capabilities":["stt"]}));
            models.push(serde_json::json!({"id":"smalltalkai-ocr","object":"model","owned_by":"smalltalkai-reader","capabilities":["ocr"]}));
            serde_json::json!({"object":"list","data":models})
        })),
        "/app/v1/capabilities" => Ok(server_json(
            200,
            &serde_json::json!({"protocol_version":1,"server_id":format!("smalltalkai-reader-{}",std::process::id()),"warmup_leases":true,"jobs":true,"job_events":true,"cancel_jobs":true,"tts":[{"id":"kokoro-v1","voices":reader_core::kokoro::voices().iter().map(|voice| voice.id.as_str()).collect::<Vec<_>>(),"languages":["en-us","en-gb","es","fr","it","pt-br","hi","zh"],"formats":["pcm","wav"],"pcm":{"encoding":"s16le","sample_rate_hz":24000,"channels":1},"timing":"sentence"}],"ocr":[{"id":"paddle-ar-en","languages":["eng"],"word_boxes":false}]}),
        )),
        "/app/v1/warmups" if *request.method() == tiny_http::Method::Post => {
            anyhow::ensure!(
                uuid::Uuid::parse_str(&client_session).is_ok(),
                "X-SmallTalkAI-Session must be a UUID"
            );
            let value: serde_json::Value = serde_json::from_slice(&body)?;
            let models = value
                .get("models")
                .and_then(|v| v.as_array())
                .context("warmup requires models")?;
            anyhow::ensure!(
                models
                    .iter()
                    .all(|v| matches!(v.as_str(), Some("kokoro-v1" | "paddle-ar-en"))),
                "warmup requested an uninstalled model alias"
            );
            let lease_ms = value
                .get("lease_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(15_000)
                .clamp(1_000, 300_000);
            let lease = Uuid::new_v4().to_string();
            let mut retained = true;
            if models.iter().any(|v| v.as_str() == Some("kokoro-v1")) {
                let _queue = app
                    .inner
                    .server_job_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *app.inner
                    .active_server_job
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(lease.clone());
                let language = if config.speech.selection.mode
                    == reader_core::routing::SelectionMode::FollowKeyboard
                {
                    query_keyboard_language().ok()
                } else {
                    None
                };
                let prepared =
                    reading_hint::prewarm(&config, language.as_deref()).and_then(|route| {
                        app.inner.tts.prepare_with_cancel(&route, None, None, || {
                            app.inner.server_unload_epoch.load(Ordering::Acquire) == unload_epoch
                        })
                    });
                *app.inner
                    .active_server_job
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                if let Err(error) = prepared {
                    let _ = retire_server_worker_if_idle_locked(&app.inner);
                    return Err(error);
                }
                app.inner.warmups.lock().unwrap().insert(
                    lease.clone(),
                    (
                        client_session.clone(),
                        Instant::now() + Duration::from_millis(lease_ms),
                    ),
                );
                let _ = retire_server_worker_if_idle_locked(&app.inner)?;
                retained = app.inner.warmups.lock().unwrap().contains_key(&lease);
            } else {
                app.inner.warmups.lock().unwrap().insert(
                    lease.clone(),
                    (
                        client_session.clone(),
                        Instant::now() + Duration::from_millis(lease_ms),
                    ),
                );
            }
            let inner = Arc::downgrade(&app.inner);
            let id = lease.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(lease_ms));
                if let Some(inner) = inner.upgrade() {
                    let _queue = inner
                        .server_job_gate
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut leases = inner.warmups.lock().unwrap();
                    leases.remove(&id);
                    leases.retain(|_, (_, expires)| *expires > Instant::now());
                    if leases.is_empty() {
                        drop(leases);
                        let _ = retire_server_worker_if_idle_locked(&inner);
                    }
                }
            });
            Ok(server_json(
                200,
                &serde_json::json!({"lease_id":lease,"lease_ms":if retained { lease_ms } else { 0 },"status":if retained { "prepared" } else { "released" }}),
            ))
        }
        _ if path.starts_with("/app/v1/warmups/")
            && *request.method() == tiny_http::Method::Delete =>
        {
            let _queue = app
                .inner
                .server_job_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let id = path.trim_start_matches("/app/v1/warmups/");
            let mut leases = app.inner.warmups.lock().unwrap();
            if leases
                .get(id)
                .is_some_and(|(owner, _)| owner == &client_session && !client_session.is_empty())
            {
                leases.remove(id);
            } else {
                return Ok(server_json(
                    404,
                    &serde_json::json!({"error":{"message":"warmup lease not found","type":"invalid_request_error"}}),
                ));
            }
            if leases.is_empty() {
                drop(leases);
                let _ = retire_server_worker_if_idle_locked(&app.inner);
            }
            Ok(server_json(200, &serde_json::json!({"released":true})))
        }
        "/app/v1/jobs" if *request.method() == tiny_http::Method::Post => {
            anyhow::ensure!(
                uuid::Uuid::parse_str(&client_session).is_ok(),
                "X-SmallTalkAI-Session must be a UUID"
            );
            let input: serde_json::Value = serde_json::from_slice(&body)?;
            let text = input
                .get("input")
                .and_then(|v| v.as_str())
                .context("request requires input text")?;
            anyhow::ensure!(
                text.len() <= config.server.max_text_bytes,
                "speech input exceeds configured text limit"
            );
            let voice = input
                .get("voice")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let speed = input
                .get("speed")
                .and_then(|v| v.as_f64())
                .unwrap_or(config.speech.speed as f64) as f32;
            anyhow::ensure!(
                speed.is_finite() && (0.5..=2.0).contains(&speed),
                "speed must be between 0.5 and 2.0"
            );
            let format = input
                .get("format")
                .and_then(|v| v.as_str())
                .unwrap_or("pcm")
                .to_owned();
            anyhow::ensure!(
                matches!(format.as_str(), "pcm" | "wav"),
                "format must be pcm or wav"
            );
            let config_for_thread = if input.get("model").is_some() {
                server_tts_route(&config, &input, text)?
            } else {
                routed_media_config(&config, text)?
            };
            let mut jobs = app.inner.server_jobs.lock().unwrap();
            jobs.retain(|_, job| {
                job.created.elapsed() < Duration::from_secs(600)
                    || matches!(job.state.lock().unwrap().as_str(), "queued" | "running")
            });
            anyhow::ensure!(
                jobs.len() < MAX_SERVER_JOBS,
                "server job retention limit reached"
            );
            anyhow::ensure!(
                jobs.values()
                    .filter(|job| matches!(
                        job.state.lock().unwrap().as_str(),
                        "queued" | "running"
                    ))
                    .count()
                    < MAX_ACTIVE_SERVER_JOBS,
                "server job queue is full"
            );
            let id = lifetime.request_id().to_owned();
            let generation = app
                .inner
                .server_job_generation
                .fetch_add(1, Ordering::Relaxed)
                + 1;
            let job = Arc::new(ServerJob {
                id: id.clone(),
                generation,
                owner: client_session.clone(),
                state: Mutex::new("queued".into()),
                events: Mutex::new(Vec::new()),
                manifest: Mutex::new(None),
                audio: Mutex::new(None),
                created: Instant::now(),
                lifetime: lifetime.clone(),
            });
            push_job_event(&job, "queued", serde_json::json!({}));
            jobs.insert(id.clone(), Arc::clone(&job));
            drop(jobs);
            let job_for_thread = Arc::clone(&job);
            let app_for_thread = app.clone();
            let text = text.to_owned();
            std::thread::spawn(move || {
                let _queue_guard = match acquire_server_job_gate(
                    &app_for_thread.inner,
                    &job_for_thread.lifetime,
                ) {
                    Ok(guard) => guard,
                    Err(error) => {
                        *job_for_thread.state.lock().unwrap() = "failed".into();
                        push_job_event(
                            &job_for_thread,
                            "failed",
                            serde_json::json!({"message":error.to_string()}),
                        );
                        job_for_thread.lifetime.finish();
                        return;
                    }
                };
                let started = {
                    let mut state = job_for_thread.state.lock().unwrap();
                    if *state == "queued"
                        && app_for_thread
                            .inner
                            .server_unload_epoch
                            .load(Ordering::Acquire)
                            == unload_epoch
                    {
                        *state = "running".into();
                        true
                    } else {
                        if *state == "queued" {
                            *state = "cancelled".into();
                            push_job_event(&job_for_thread, "cancelled", serde_json::json!({}));
                        }
                        false
                    }
                };
                if !started {
                    job_for_thread.lifetime.finish();
                    let _ = retire_server_worker_if_idle_locked(&app_for_thread.inner);
                    return;
                }
                *app_for_thread.inner.active_server_job.lock().unwrap() =
                    Some(job_for_thread.id.clone());
                push_job_event(&job_for_thread, "started", serde_json::json!({}));
                let generated =
                    (|| -> Result<(Vec<i16>, u32, Vec<serde_json::Value>, AppConfig)> {
                        let mut manifest = Vec::new();
                        let is_current = || {
                            *job_for_thread.state.lock().unwrap() == "running"
                                && job_for_thread.lifetime.check().is_ok()
                        };
                        let (samples, last_route) = collect_routed_media(
                            &app_for_thread.inner.tts,
                            config_for_thread,
                            &text,
                            MediaOptions {
                                voice: voice.as_deref(),
                                speed,
                                max_samples: MAX_SERVER_JOB_AUDIO / 2,
                                request_id: Some(&job_for_thread.id),
                                lifetime: Some(&job_for_thread.lifetime),
                                current: &is_current,
                            },
                            |unit, start, count| {
                                job_for_thread.lifetime.set_stage(
                                    reader_core::request_budget::RequestStage::Streaming,
                                );
                                job_for_thread.lifetime.progress();
                                let index = manifest.len();
                                manifest.push(serde_json::json!({"utterance_index":index,"sentence_index":unit.sentence_index,"unit_index":unit.unit_index,"text":unit.text,"sample_offset":start,"sample_count":count,"duration_seconds":count as f64/media_routing::OUTPUT_RATE as f64}));
                                push_job_event(
                                    &job_for_thread,
                                    "utterance_ready",
                                    serde_json::json!({"utterance_index":index,"sentence_index":unit.sentence_index,"unit_index":unit.unit_index,"sample_offset":start,"sample_count":count}),
                                );
                            },
                        )?;
                        Ok((samples, media_routing::OUTPUT_RATE, manifest, last_route))
                    })();
                match generated {
                    Ok((samples, rate, utterances, last_route))
                        if *job_for_thread.state.lock().unwrap() == "running" =>
                    {
                        let manifest = serde_json::json!({"job_id":job_for_thread.id,"generation":job_for_thread.generation,"encoding":"s16le","sample_rate_hz":rate,"channels":1,"utterances":utterances});
                        let audio = if format == "wav" {
                            let mut cursor = std::io::Cursor::new(Vec::new());
                            let mut writer = hound::WavWriter::new(
                                &mut cursor,
                                hound::WavSpec {
                                    channels: 1,
                                    sample_rate: rate,
                                    bits_per_sample: 16,
                                    sample_format: hound::SampleFormat::Int,
                                },
                            )
                            .expect("valid PCM WAV spec");
                            for sample in samples {
                                if let Err(error) = writer.write_sample(sample) {
                                    *job_for_thread.state.lock().unwrap() = "failed".into();
                                    push_job_event(
                                        &job_for_thread,
                                        "failed",
                                        serde_json::json!({"message":error.to_string()}),
                                    );
                                    break;
                                }
                            }
                            let _ = writer.finalize();
                            cursor.into_inner()
                        } else {
                            let mut bytes = Vec::with_capacity(samples.len() * 2);
                            for sample in samples {
                                bytes.extend_from_slice(&sample.to_le_bytes())
                            }
                            bytes
                        };
                        let retained = app_for_thread
                            .inner
                            .server_jobs
                            .lock()
                            .unwrap()
                            .values()
                            .map(|other| {
                                other
                                    .audio
                                    .lock()
                                    .unwrap()
                                    .as_ref()
                                    .map_or(0, |(data, _)| data.len())
                            })
                            .sum::<usize>();
                        if audio.len() > MAX_SERVER_JOB_AUDIO
                            || retained.saturating_add(audio.len()) > MAX_SERVER_AUDIO_STORAGE
                        {
                            *job_for_thread.state.lock().unwrap() = "failed".into();
                            push_job_event(
                                &job_for_thread,
                                "failed",
                                serde_json::json!({"message":"server audio retention limit reached"}),
                            );
                        } else {
                            *job_for_thread.manifest.lock().unwrap() = Some(manifest);
                            *job_for_thread.audio.lock().unwrap() = Some((
                                audio,
                                if format == "wav" {
                                    "audio/wav".into()
                                } else {
                                    format!("audio/pcm;rate={rate};channels=1")
                                },
                            ));
                            if *job_for_thread.state.lock().unwrap() == "running" {
                                *job_for_thread.state.lock().unwrap() = "completed".into();
                                if let Err(error) = reading_hint::record(&last_route) {
                                    tracing::debug!(%error, "could not save last voice route");
                                }
                                push_job_event(
                                    &job_for_thread,
                                    "completed",
                                    serde_json::json!({"manifest_url":format!("/app/v1/jobs/{}/manifest",job_for_thread.id),"audio_url":format!("/app/v1/jobs/{}/audio",job_for_thread.id)}),
                                );
                            }
                        }
                    }
                    Err(error) if *job_for_thread.state.lock().unwrap() == "running" => {
                        *job_for_thread.state.lock().unwrap() = "failed".into();
                        push_job_event(
                            &job_for_thread,
                            "failed",
                            serde_json::json!({"message":error.to_string()}),
                        );
                    }
                    _ => {}
                }
                *app_for_thread.inner.active_server_job.lock().unwrap() = None;
                job_for_thread.lifetime.finish();
                let _ = retire_server_worker_if_idle_locked(&app_for_thread.inner);
            });
            finish_guard.transferred = true;
            Ok(server_json(
                202,
                &serde_json::json!({"id":id,"generation":generation,"status":"queued","events_url":format!("/app/v1/jobs/{id}/events"),"manifest_url":format!("/app/v1/jobs/{id}/manifest"),"audio_url":format!("/app/v1/jobs/{id}/audio")}),
            ))
        }
        _ if path.starts_with("/app/v1/jobs/") => {
            let tail = path.trim_start_matches("/app/v1/jobs/");
            let mut parts = tail.split('/');
            let id = parts.next().unwrap_or("");
            let sub = parts.next();
            let job = app
                .inner
                .server_jobs
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .filter(|job| job.owner == client_session && !client_session.is_empty());
            let Some(job) = job else {
                return Ok(server_json(
                    404,
                    &serde_json::json!({"error":{"message":"job not found","type":"invalid_request_error"}}),
                ));
            };
            match (sub, request.method()) {
                (None, &tiny_http::Method::Get) => Ok(server_json(
                    200,
                    &serde_json::json!({"id":id,"status":*job.state.lock().unwrap()}),
                )),
                (Some("events"), &tiny_http::Method::Get) => {
                    let after = request
                        .url()
                        .split_once("after=")
                        .and_then(|(_, v)| v.split('&').next())
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    let events = job.events.lock().unwrap();
                    Ok(server_json(
                        200,
                        &serde_json::json!({"events":events.iter().filter(|event|event.get("sequence").and_then(|v|v.as_u64()).unwrap_or(0)>=after as u64).cloned().collect::<Vec<_>>()}),
                    ))
                }
                (Some("manifest"), &tiny_http::Method::Get) => {
                    let manifest = job.manifest.lock().unwrap();
                    Ok(server_json(
                        200,
                        manifest.as_ref().context("job manifest is not ready")?,
                    ))
                }
                (Some("audio"), &tiny_http::Method::Get) => {
                    let audio = job.audio.lock().unwrap();
                    let (data, content_type) = audio.as_ref().context("job audio is not ready")?;
                    Ok(tiny_http::Response::from_data(data.clone())
                        .with_header(
                            tiny_http::Header::from_bytes("Content-Type", content_type.as_str())
                                .unwrap(),
                        )
                        .with_header(
                            tiny_http::Header::from_bytes("Cache-Control", "no-store").unwrap(),
                        ))
                }
                (None, &tiny_http::Method::Delete) => {
                    let cancelled = {
                        let mut state = job.state.lock().unwrap();
                        if matches!(state.as_str(), "queued" | "running") {
                            *state = "cancelled".into();
                            true
                        } else {
                            false
                        }
                    };
                    if cancelled {
                        job.lifetime.cancel();
                        // The shared worker is owned by whichever utterance is
                        // currently running. The job's state fences its next
                        // chunk; cancellation must not kill another owner's
                        // in-flight desktop utterance.
                        push_job_event(&job, "cancelled", serde_json::json!({}));
                    }
                    job.audio.lock().unwrap().take();
                    job.manifest.lock().unwrap().take();
                    job.events.lock().unwrap().clear();
                    app.inner.server_jobs.lock().unwrap().remove(id);
                    Ok(server_json(
                        200,
                        &serde_json::json!({"id":id,"status":*job.state.lock().unwrap()}),
                    ))
                }
                _ => Ok(server_json(
                    404,
                    &serde_json::json!({"error":{"message":"job endpoint not found","type":"invalid_request_error"}}),
                )),
            }
        }
        "/v1/audio/speech" => {
            let ApiSpeech {
                route,
                text,
                voice,
                speed,
                format,
                ..
            } = speech.context("speech requires POST")?;
            let (samples, last_route) = with_server_worker(&app.inner, &lifetime, |worker| {
                let is_current = || {
                    !app.inner.shutdown.load(Ordering::Acquire)
                        && app.inner.server_unload_epoch.load(Ordering::Acquire) == unload_epoch
                        && lifetime.check().is_ok()
                };
                collect_routed_media(
                    worker,
                    route,
                    text,
                    MediaOptions {
                        voice,
                        speed,
                        max_samples: MAX_SERVER_JOB_AUDIO / 2,
                        request_id: Some(lifetime.request_id()),
                        lifetime: Some(&lifetime),
                        current: &is_current,
                    },
                    |_, _, _| {},
                )
            })?;
            let rate = media_routing::OUTPUT_RATE;
            if format == "pcm" {
                let mut data = Vec::with_capacity(samples.len() * 2);
                for sample in samples {
                    data.extend_from_slice(&sample.to_le_bytes())
                }
                if let Err(error) = reading_hint::record(&last_route) {
                    tracing::debug!(%error, "could not save last voice route");
                }
                Ok(tiny_http::Response::from_data(data)
                    .with_header(
                        tiny_http::Header::from_bytes(
                            "Content-Type",
                            format!("audio/pcm;rate={rate};channels=1"),
                        )
                        .unwrap(),
                    )
                    .with_header(
                        tiny_http::Header::from_bytes("X-Audio-Encoding", "s16le").unwrap(),
                    ))
            } else {
                let mut cursor = std::io::Cursor::new(Vec::new());
                {
                    let mut writer = hound::WavWriter::new(
                        &mut cursor,
                        hound::WavSpec {
                            channels: 1,
                            sample_rate: rate,
                            bits_per_sample: 16,
                            sample_format: hound::SampleFormat::Int,
                        },
                    )?;
                    for sample in samples {
                        writer.write_sample(sample)?
                    }
                    writer.finalize()?;
                }
                if let Err(error) = reading_hint::record(&last_route) {
                    tracing::debug!(%error, "could not save last voice route");
                }
                Ok(
                    tiny_http::Response::from_data(cursor.into_inner()).with_header(
                        tiny_http::Header::from_bytes("Content-Type", "audio/wav").unwrap(),
                    ),
                )
            }
        }
        "/v1/chat/completions" => {
            let value: serde_json::Value = serde_json::from_slice(&body)?;
            let model = requested_server_model(
                &value,
                "smalltalkai-ocr",
                &["smalltalkai-ocr", "paddle-ar-en"],
            )?;
            let messages = value
                .get("messages")
                .and_then(|v| v.as_array())
                .context("request requires messages")?;
            let mut image_url = None;
            let mut prompt = String::new();
            for message in messages {
                if let Some(content) = message.get("content") {
                    if let Some(text) = content.as_str() {
                        prompt.push_str(text)
                    } else if let Some(parts) = content.as_array() {
                        for part in parts {
                            if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                                prompt.push_str(text)
                            }
                            if let Some(url) = part
                                .pointer("/image_url/url")
                                .and_then(|v| v.as_str())
                                .or_else(|| part.get("image_url").and_then(|v| v.as_str()))
                            {
                                image_url = Some(url.to_owned())
                            }
                        }
                    }
                }
            }
            let url = image_url.context("chat completion requires an image_url")?;
            let encoded = url
                .split_once(",")
                .map(|v| v.1)
                .context("image_url must be a base64 data URL")?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
            let text = ocr_server_image(app, &bytes, unload_epoch, &lifetime)?;
            Ok(server_json(
                200,
                &serde_json::json!({"id":format!("chatcmpl-{}",Uuid::new_v4()),"object":"chat.completion","created":0,"model":model,"choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}]}),
            ))
        }
        "/v1/responses" => {
            let value: serde_json::Value = serde_json::from_slice(&body)?;
            let model = requested_server_model(
                &value,
                "smalltalkai-ocr",
                &["smalltalkai-ocr", "paddle-ar-en"],
            )?;
            let input = value
                .get("input")
                .and_then(|v| v.as_array())
                .context("OCR Responses input must be an array")?;
            let mut image_url = None;
            for message in input {
                if let Some(parts) = message.get("content").and_then(|v| v.as_array()) {
                    for part in parts {
                        if let Some(url) = part
                            .get("image_url")
                            .and_then(|v| v.as_str())
                            .or_else(|| part.pointer("/image_url/url").and_then(|v| v.as_str()))
                        {
                            image_url = Some(url.to_owned())
                        }
                    }
                }
            }
            let url = image_url.context("Responses input requires an input_image")?;
            let encoded = url
                .split_once(',')
                .map(|v| v.1)
                .context("input_image must be a base64 data URL")?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
            let text = ocr_server_image(app, &bytes, unload_epoch, &lifetime)?;
            Ok(server_json(
                200,
                &serde_json::json!({"id":format!("resp_{}",Uuid::new_v4()),"object":"response","status":"completed","model":model,"output":[{"id":format!("msg_{}",Uuid::new_v4()),"type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":text,"annotations":[]}]}]}),
            ))
        }
        _ => bail!("no OpenAI-compatible route exists at {path}"),
    })();
    let response=result.unwrap_or_else(|error|{tracing::warn!(%error,"API request rejected");server_json(400,&serde_json::json!({"error":{"message":error.to_string(),"type":"invalid_request_error"}}))});
    let _ = request.respond(response);
    Ok(())
}

pub(crate) struct AudioUpload {
    pub(crate) audio: Vec<u8>,
    pub(crate) language: Option<String>,
    pub(crate) extension: String,
    pub(crate) format: TranscriptFormat,
    pub(crate) processing: audio_http::Processing,
}

/// The formats of the OpenAI transcription API.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TranscriptFormat {
    #[default]
    Json,
    Text,
    Srt,
    Vtt,
    VerboseJson,
}
impl TranscriptFormat {
    fn parse(name: &str) -> Result<Self> {
        serde_json::from_value(name.into())
            .context("response_format must be json, text, srt, vtt or verbose_json")
    }
    fn content_type(self) -> &'static str {
        match self {
            Self::Json | Self::VerboseJson => "application/json",
            Self::Vtt => "text/vtt; charset=utf-8",
            Self::Text | Self::Srt => "text/plain; charset=utf-8",
        }
    }
}

pub(crate) fn audio_extension(value: &str) -> bool {
    matches!(
        value,
        "wav"
            | "mp3"
            | "m4a"
            | "flac"
            | "ogg"
            | "webm"
            | "mp4"
            | "mpeg"
            | "mpga"
            | "opus"
            | "aac"
            | "mkv"
            | "mov"
            | "avi"
            | "wma"
            | "wmv"
            | "m4v"
            | "aiff"
    )
}

pub(crate) fn parse_audio_upload(content_type: &str, body: &[u8]) -> Result<AudioUpload> {
    use base64::Engine;
    let parsed = if content_type
        .split(';')
        .next()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
    {
        let request: serde_json::Value = serde_json::from_slice(body)?;
        let input = &request["input_audio"];
        let data = input["data"]
            .as_str()
            .context("input_audio.data must contain base64 audio")?;
        let extension = input["format"]
            .as_str()
            .context("input_audio.format is required")?
            .to_ascii_lowercase();
        anyhow::ensure!(
            audio_extension(&extension),
            "unsupported input_audio.format"
        );
        AudioUpload {
            audio: base64::engine::general_purpose::STANDARD.decode(data)?,
            extension,
            language: request["language"].as_str().map(str::to_owned),
            format: request["response_format"]
                .as_str()
                .map_or(Ok(TranscriptFormat::Json), TranscriptFormat::parse)?,
            processing: audio_http::Processing::new(
                request["processing_mode"].as_str(),
                request["stream"].as_bool().unwrap_or(false),
            )?,
        }
    } else {
        parse_transcription_multipart(content_type, body)?
    };
    anyhow::ensure!(
        !parsed.audio.is_empty() && parsed.audio.len() <= 25 * 1024 * 1024,
        "audio must be nonempty and at most 25 MiB"
    );
    anyhow::ensure!(
        parsed.language.as_ref().is_none_or(|language| language.len() <= 128 && !language.chars().any(char::is_control)),
        "language field is invalid"
    );
    Ok(parsed)
}

pub(crate) fn parse_transcription_multipart(
    content_type: &str,
    body: &[u8],
) -> Result<AudioUpload> {
    anyhow::ensure!(
        content_type
            .split(';')
            .next()
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("multipart/form-data")),
        "Content-Type must be multipart/form-data"
    );
    let boundary = content_type
        .split(';')
        .skip(1)
        .filter_map(|part| part.trim().strip_prefix("boundary="))
        .map(|value| value.trim().trim_matches('"'))
        .next()
        .context("multipart boundary is missing")?;
    anyhow::ensure!(
        !boundary.is_empty()
            && boundary.len() <= 70
            && boundary.bytes().all(|byte| byte.is_ascii_graphic()),
        "multipart boundary is invalid"
    );
    let delimiter = [b"--".as_slice(), boundary.as_bytes()].concat();
    let separator = [b"\r\n".as_slice(), delimiter.as_slice()].concat();
    let mut cursor = 0usize;
    let mut file = None;
    let mut extension = "wav".to_owned();
    let mut language = None;
    let mut mode = None;
    let mut format = TranscriptFormat::Json;
    let mut stream = false;
    while cursor < body.len() {
        anyhow::ensure!(
            body[cursor..].starts_with(&delimiter),
            "multipart boundary is malformed"
        );
        cursor += delimiter.len();
        if body.get(cursor..cursor + 2) == Some(b"--") {
            break;
        }
        anyhow::ensure!(
            body.get(cursor..cursor + 2) == Some(b"\r\n"),
            "multipart boundary is malformed"
        );
        cursor += 2;
        let headers_end = find_bytes(body, b"\r\n\r\n", cursor)
            .context("multipart part headers are incomplete")?;
        let headers = std::str::from_utf8(&body[cursor..headers_end])
            .context("multipart headers are not UTF-8")?;
        cursor = headers_end + 4;
        let part_end = find_bytes(body, &separator, cursor)
            .context("multipart closing boundary is missing")?;
        let part = &body[cursor..part_end];
        let disposition = headers
            .lines()
            .find(|line| {
                line.split_once(':')
                    .is_some_and(|(name, _)| name.eq_ignore_ascii_case("Content-Disposition"))
            })
            .and_then(|line| line.split_once(':').map(|(_, value)| value.trim()))
            .context("multipart part has no Content-Disposition")?;
        anyhow::ensure!(
            disposition.to_ascii_lowercase().starts_with("form-data;"),
            "multipart part must use form-data"
        );
        let name = disposition_parameter(disposition, "name")
            .context("multipart part has no field name")?;
        match name.as_str() {
            "file" => {
                anyhow::ensure!(
                    file.is_none(),
                    "multipart request has more than one file field"
                );
                anyhow::ensure!(!part.is_empty(), "audio file is empty");
                if let Some(filename) = disposition_parameter(disposition, "filename") {
                    if let Some(candidate) = Path::new(&filename)
                        .extension()
                        .and_then(|value| value.to_str())
                        .map(str::to_ascii_lowercase)
                        .filter(|value| audio_extension(value))
                    {
                        extension = candidate;
                    }
                }
                file = Some(part.to_vec());
            }
            "language" => {
                let value = std::str::from_utf8(part)
                    .context("language field is not UTF-8")?
                    .trim();
                anyhow::ensure!(
                    value.len() <= 128 && !value.chars().any(char::is_control),
                    "language field is invalid"
                );
                language = (!value.is_empty()).then(|| value.to_owned());
            }
            "response_format" => {
                format = TranscriptFormat::parse(std::str::from_utf8(part)?.trim())?
            }
            "processing_mode" => mode = Some(std::str::from_utf8(part)?.trim()),
            "stream" => {
                stream = std::str::from_utf8(part)?
                    .trim()
                    .parse()
                    .context("stream must be true or false")?
            }
            "model" => {} // The selected speech configuration is authoritative.
            _ => {}
        }
        cursor = part_end + 2;
    }
    Ok(AudioUpload {
        audio: file.context("multipart request requires a file field")?,
        language,
        extension,
        format,
        processing: audio_http::Processing::new(mode, stream)?,
    })
}

pub(crate) fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    haystack
        .get(start..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| start + offset)
}

pub(crate) fn disposition_parameter(disposition: &str, key: &str) -> Option<String> {
    disposition
        .split(';')
        .skip(1)
        .filter_map(|parameter| parameter.trim().split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(key))
        .map(|(_, value)| value.trim().trim_matches('"').to_owned())
}

pub(crate) fn server_json(
    status: u16,
    value: &serde_json::Value,
) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    tiny_http::Response::from_data(value.to_string().into_bytes())
        .with_status_code(status)
        .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap())
        .with_header(tiny_http::Header::from_bytes("Cache-Control", "no-store").unwrap())
}

impl App {
    pub(crate) fn start_server(&self) -> Result<()> {
        let mut active = self.inner.server.lock().unwrap();
        if active.is_some() {
            return Ok(());
        };
        let config = self.inner.store.load()?;
        anyhow::ensure!(
            config.server.enabled,
            "enable server mode in settings before starting it"
        );
        let host = config.server.bind_address()?;
        let token = if let Ok(value) = std::env::var("SMALLTALKAI_SERVER_TOKEN") {
            anyhow::ensure!(
                !value.trim().is_empty() && value.len() <= 512,
                "SMALLTALKAI_SERVER_TOKEN must contain 1 to 512 non-whitespace bytes"
            );
            value
        } else {
            match reader_core::secrets::server_key()? {
                Some(value) => value,
                None => {
                    let value = Uuid::new_v4().to_string() + &Uuid::new_v4().to_string();
                    reader_core::secrets::set_server_key(&value)?;
                    value
                }
            }
        };
        let listener = std::net::TcpListener::bind(host).context("binding server listener")?;
        let server = tiny_http::Server::from_listener(listener, None)
            .map_err(anyhow::Error::from_boxed)
            .context("starting HTTP server")?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_requested = Arc::clone(&stop);
        let app = self.clone();
        let max = config.server.max_clients.max(1) as usize;
        let dispatch = std::thread::spawn(move || {
            let clients = Arc::new(AtomicUsize::new(0));
            while !stop_requested.load(Ordering::Acquire) {
                let Some(request) = server
                    .recv_timeout(Duration::from_millis(250))
                    .ok()
                    .flatten()
                else {
                    continue;
                };
                if stop_requested.load(Ordering::Acquire) {
                    break;
                }
                if clients.fetch_add(1, Ordering::Relaxed) >= max {
                    clients.fetch_sub(1, Ordering::Relaxed);
                    let _=request.respond(server_json(429,&serde_json::json!({"error":{"message":"server client limit reached","type":"rate_limit_error"}})));
                    continue;
                }
                let app = app.clone();
                let token = token.clone();
                let clients = clients.clone();
                std::thread::spawn(move || {
                    if let Err(error) = handle_server_request(&app, &token, request) {
                        tracing::warn!(%error,"headless API request failed");
                    }
                    clients.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        *active = Some(ApiServer { stop, dispatch });
        Ok(())
    }
    pub(crate) fn stop_server_workers(&self) -> Result<()> {
        let mut active = self
            .inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(server) = active.take() {
            server.stop.store(true, Ordering::Release);
            server
                .dispatch
                .join()
                .map_err(|_| anyhow::anyhow!("API server thread failed"))?;
        }
        let result = self.unload_server_workers();
        // The server threads can keep App alive after the command returns.
        // Retire the API-owned transcription bridge while its parent can reap it.
        let bridge = self
            .inner
            .media_bridge
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        drop(bridge);
        result
    }
    pub(crate) fn unload_server_workers(&self) -> Result<()> {
        self.inner
            .server_unload_epoch
            .fetch_add(1, Ordering::AcqRel);
        let jobs: Vec<_> = self
            .inner
            .server_jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for job in jobs {
            job.lifetime.cancel();
            let cancelled = {
                let mut state = job
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if matches!(state.as_str(), "queued" | "running") {
                    *state = "cancelled".into();
                    true
                } else {
                    false
                }
            };
            if cancelled {
                push_job_event(&job, "cancelled", serde_json::json!({}));
            }
        }
        self.inner
            .warmups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        // Server jobs observe their own cancellation state at utterance
        // boundaries. Never terminate the shared TTS child here: it may be
        // producing desktop playback for a different owner.
        let _gate = self
            .inner
            .server_job_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if desktop_tts_in_use(&self.inner) {
            return Ok(());
        }
        self.inner.tts.shutdown()
    }
}
