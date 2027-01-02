//! What the other programs ask the service to do.
use super::*;

pub(crate) fn handle_control(command: ShellCommand, context: ControlContext<'_>) -> ShellResponse {
    let ControlContext {
        config,
        worker,
        worker_pid,
        background_tx,
        downloads,
        overlay,
        recording_active,
        capture,
        capture_gain,
        frame_tx,
        audio_event_tx,
        cancel_generation,
        events,
        active,
        transcribing,
        warming,
        pending_model_tests,
        cleaning,
        delivering,
        last_delivery,
        shutting_down,
        subtitles,
        in_memory,
    } = context;
    match command {
        ShellCommand::Ping => {
            let mut response = ShellResponse::ok("pong");
            response
                .values
                .insert("service_pid".into(), std::process::id().to_string());
            for words in Words::ALL {
                let state = subtitles.state(words);
                response.values.insert(words.id().into(), state.into());
            }
            if let Some(pid) = nonzero_pid(worker_pid) {
                response.values.insert("worker_pid".into(), pid.to_string());
            }
            response
        }
        ShellCommand::StartRecording {
            session_id,
            target_window,
            preview_language,
        } => {
            let preview = preview_language.is_some();
            if preview
                && (active.is_some()
                    || !transcribing.is_empty()
                    || !warming.is_empty()
                    || !cleaning.is_empty()
                    || !delivering.is_empty())
            {
                return ShellResponse::error(tr("capture.previewBusy"));
            }
            // Every start supersedes prior work, including a queued cancellation.
            let generation = cancel_generation.fetch_add(1, Ordering::SeqCst) + 1;
            let mut obsolete_shutdown = None;
            let mut superseded = transcribing.iter().copied().collect::<HashSet<_>>();
            superseded.extend(warming.iter().copied());
            superseded.extend(cleaning.iter().copied());
            superseded.extend(delivering.iter().copied());
            let mut cancel_worker = !transcribing.is_empty() || !warming.is_empty();
            if let Some(recording) = active.take() {
                superseded.insert(recording.session_id);
                cancel_worker |= recording.chunks.is_pending();
            }
            if !superseded.is_empty() {
                recording_active.store(false, Ordering::Relaxed);
                transcribing.clear();
                warming.clear();
                cleaning.clear();
                delivering.clear();
                for old_session in superseded {
                    events.push(terminal_notice_event_for_session(
                        NoticeLevel::Info,
                        "notice.superseded",
                        old_session,
                    ));
                }
                tracing::info!(
                    generation,
                    session_id,
                    "new recording superseded older work"
                );
                if cancel_worker {
                    let worker = Arc::clone(worker);
                    let tracker = Arc::clone(worker_pid);
                    let grace = Duration::from_millis(config.speech.worker_shutdown_grace_ms);
                    let cancelled = Arc::clone(cancel_generation);
                    obsolete_shutdown = Some(std::thread::spawn(move || {
                        shutdown_shared_if_current(worker, tracker, grace, move || {
                            cancelled.load(Ordering::SeqCst) == generation
                        })
                    }));
                }
            }
            let language = if preview {
                preview_language
            } else if config.speech.selection_mode == ModelSelectionMode::FollowKeyboard
                && (config.speech.has_remote_routes()
                    || config.speech.assigned_models().next().is_some())
            {
                smalltalkai::capture::input_language::active_keyboard_language().ok()
            } else {
                None
            };
            let requested_language = language.as_deref().filter(|_| !preview);
            let fallback = requested_language
                .and_then(|id| smalltalkai::modules::keyboard_fallback(config, id));
            let fallback_from = requested_language
                .filter(|_| fallback.is_some())
                .map(str::to_owned);
            let language = fallback.map(str::to_owned).or(language);
            let route_language = language.as_deref().unwrap_or("single");
            let remote_stt = !preview
                && config.speech.provider_for(route_language)
                    == smalltalkai::config::SpeechProvider::RemoteOpenAiCompatible;
            let (language, model_path) = if remote_stt {
                let language = language.unwrap_or_else(|| "single".to_owned());
                (
                    language,
                    config.model_dir_path().join("__remote_stt__.gguf"),
                )
            } else {
                let runtime = config.model_path_for(route_language).map_or_else(
                    || smalltalkai::modules::stt_runtime(config, route_language),
                    |model| {
                        smalltalkai::modules::stt_runtime_for_model(config, route_language, &model)
                    },
                );
                let runtime_ready = smalltalkai::modules::runtime_ready(runtime.as_deref());
                let model_ready = smalltalkai::modules::stt_model_ready(config, route_language);
                if !runtime_ready || !model_ready {
                    let message = smalltalkai::modules::requirement_message(
                        "stt",
                        runtime_ready,
                        model_ready,
                        language.as_deref(),
                    );
                    if preview {
                        return ShellResponse::error(message);
                    }
                    overlay.notify_warning(message, std::time::Duration::from_secs(6));
                    return skipped_recording_response();
                }
                let resolved = match resolve_recording_model(config, || {
                    language
                        .clone()
                        .context("Keyboard language unavailable; choose one model in Settings")
                }) {
                    Ok(resolved) => resolved,
                    Err(error) => return ShellResponse::error(error.to_string()),
                };
                let Some((language, model_path)) = resolved else {
                    if preview {
                        return message_response(false, "error.noModel");
                    }
                    overlay.notify_warning(tr("error.noModel"), Duration::from_secs(5));
                    return skipped_recording_response();
                };
                (language, model_path)
            };
            if !preview {
                let _ = smalltalkai::reader::pause_for_dictation();
            }
            let frozen_worker = match WorkerConfig::for_model(config, &language, model_path) {
                Ok(worker) => worker,
                Err(error) => return ShellResponse::error(error.to_string()),
            };
            if !preview {
                // What went wrong before is over. What goes wrong from here on stays.
                overlay.clear_notice();
            }
            let preferred_restored = match refresh_audio_capture(
                config,
                capture,
                capture_gain,
                frame_tx,
                audio_event_tx,
                overlay,
                recording_active,
            ) {
                Ok(preferred_restored) => preferred_restored,
                Err(error) => {
                    tracing::error!(%error, "microphone unavailable when recording was requested");
                    return message_response(false, "notice.noMicrophone");
                }
            };
            overlay.waveform_cell().store(0, Ordering::Relaxed);
            recording_active.store(true, Ordering::Relaxed);
            *active = Some(Recording {
                session_id,
                preview,
                remote_stt,
                processing_mode: config.speech.processing_mode,
                worker_config: frozen_worker.clone(),
                screen_context: Arc::new(ScreenCaptureSlot {
                    value: Mutex::new(
                        if !preview && config.cleanup.enabled && config.cleanup.screenshot.enabled {
                            ScreenCaptureState::Pending
                        } else {
                            ScreenCaptureState::Complete(None)
                        },
                    ),
                    ready: Condvar::new(),
                }),
                samples: Vec::new(),
                chunks: RecordingChunks::default(),
                started: Instant::now(),
                stop_deadline: None,
                stop_ready: false,
                countdown_shown: None,
                stop_when_quiet: false,
                pending_limit_reached: false,
                peak: 0,
            });
            if preview {
                return message_response(true, "capture.recordingStarted");
            }
            overlay.start_recording(
                target_window.unwrap_or_default() as isize,
                smalltalkai::capture::overlay::RecordingIndicators {
                    ai_cleanup: config.cleanup.enabled,
                    screen_context: config.cleanup.enabled && config.cleanup.screenshot.enabled,
                },
            );
            if config.cleanup.enabled && config.cleanup.screenshot.enabled {
                let screenshot_config = config.cleanup.screenshot.clone();
                let screen_context = Arc::clone(
                    &active
                        .as_ref()
                        .expect("recording was just created")
                        .screen_context,
                );
                overlay.notify_info(tr("notice.screenContext"), Some(Duration::from_secs(2)));
                events.push(notice_event_for_session(
                    NoticeLevel::Info,
                    "notice.screenContext",
                    session_id,
                ));
                std::thread::spawn(move || {
                    match screen_context::capture(&screenshot_config, target_window) {
                        Ok(Some(image)) => {
                            screen_context.complete(Some(image));
                            tracing::info!(session_id, "screen context captured in memory");
                        }
                        Ok(None) => {
                            screen_context.complete(None);
                            tracing::info!(session_id, "screen context skipped or denied");
                        }
                        Err(error) => {
                            screen_context.complete(None);
                            tracing::warn!(session_id, %error, "screen context unavailable; continuing text-only")
                        }
                    }
                });
            }
            if preferred_restored {
                overlay.notify_info(
                    tr("notice.microphoneRestored"),
                    Some(Duration::from_secs(3)),
                );
                events.push(notice_event(NoticeLevel::Info, "notice.microphoneRestored"));
            }
            let mut event = ServiceEvent::simple("recording_started");
            event.session_id = Some(session_id);
            event
                .values
                .insert("language".into(), language.as_str().into());
            events.push(event);
            if let Some(requested) = fallback_from {
                let requested =
                    smalltalkai::capture::input_language::normalize_language(&requested)
                        .map_or(requested, |language| language.name);
                let fallback = smalltalkai::capture::input_language::normalize_language(&language)
                    .map_or_else(|| language.clone(), |language| language.name);
                let args = [
                    ("requested", requested.as_str()),
                    ("fallback", fallback.as_str()),
                ];
                let id = "notice.dictationLanguageFallback";
                let text = smalltalkai::localization::format(id, &args);
                overlay.notify_warning(&text, Duration::from_secs(4));
                let mut notice = notice_event_for_session(NoticeLevel::Warning, &text, session_id);
                notice
                    .values
                    .extend(smalltalkai::localization::message_values(id, &args));
                events.push(notice);
            }
            if !remote_stt {
                warming.insert(session_id);
                let worker = Arc::clone(worker);
                let cancel_generation = Arc::clone(cancel_generation);
                let tx = background_tx.clone();
                let route_language = frozen_worker.speech_language.clone();
                let next_worker: Result<WorkerConfig> = Ok(frozen_worker);
                std::thread::spawn(move || {
                    if let Some(shutdown) = obsolete_shutdown {
                        let result = shutdown
                            .join()
                            .map_err(|_| "worker shutdown thread panicked".to_owned())
                            .and_then(|result| result.map_err(|error| error.to_string()));
                        if let Err(error) = result {
                            let _ = tx.send(BackgroundResult::ModelWarmed {
                                generation,
                                session_id: Some(session_id),
                                language: route_language.clone(),
                                result: Err(error),
                            });
                            return;
                        }
                    }
                    if cancel_generation.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    let progress_tx = tx.clone();
                    let result = worker
                        .lock()
                        .map_err(|_| "inference-worker mutex poisoned".to_owned())
                        .and_then(|mut worker| {
                            if cancel_generation.load(Ordering::SeqCst) != generation {
                                return Ok(false);
                            }
                            worker
                                .replace_config(next_worker.map_err(|error| error.to_string())?)
                                .map_err(|error| error.to_string())?;
                            worker
                                .warm_up_with_progress(
                                    || {
                                        let _ = progress_tx.send(BackgroundResult::ModelLoading {
                                            generation,
                                            session_id,
                                            language: route_language.clone(),
                                        });
                                    },
                                    || {
                                        let _ = progress_tx.send(BackgroundResult::ModelLoaded {
                                            generation,
                                            session_id: Some(session_id),
                                            language: route_language.clone(),
                                        });
                                    },
                                )
                                .map_err(|error| error.to_string())
                        });
                    let _ = tx.send(BackgroundResult::ModelWarmed {
                        generation,
                        session_id: Some(session_id),
                        language: route_language,
                        result,
                    });
                });
            }
            tracing::info!(session_id, "recording start");
            message_response(true, "capture.recordingStarted")
        }
        ShellCommand::TranscribeFile {
            path,
            language,
            job_id,
        } => {
            if active.is_some()
                || !transcribing.is_empty()
                || !warming.is_empty()
                || !cleaning.is_empty()
                || !delivering.is_empty()
            {
                return ShellResponse::error(
                    "capture service is busy; retry after dictation finishes",
                );
            }
            if path.len() > 32_768 || path.contains('\0') {
                return ShellResponse::error("invalid audio path");
            }
            let audio = PathBuf::from(path);
            let metadata = match fs::metadata(&audio) {
                Ok(metadata)
                    if metadata.is_file()
                        && metadata.len() > 0
                        && metadata.len() <= 512 * 1024 * 1024 =>
                {
                    metadata
                }
                _ => {
                    return ShellResponse::error(
                        "audio must be a regular nonempty WAV file no larger than 512 MiB",
                    )
                }
            };
            let _ = metadata;
            let language = match language {
                Some(value) => {
                    let normalized = match value.to_ascii_lowercase().as_str() {
                        "english" => "en".to_owned(),
                        "arabic" => "ar".to_owned(),
                        _ => value.to_ascii_lowercase(),
                    };
                    if !smalltalkai::config::valid_language_id(&normalized) {
                        return ShellResponse::error("invalid language identifier");
                    }
                    normalized
                }
                None if config.speech.has_remote_routes() => {
                    if config.speech.selection_mode == ModelSelectionMode::SingleModel {
                        "single".to_owned()
                    } else {
                        smalltalkai::capture::input_language::active_keyboard_language()
                            .unwrap_or_else(|_| "single".to_owned())
                    }
                }
                None => match resolve_recording_model(
                    config,
                    smalltalkai::capture::input_language::active_keyboard_language,
                ) {
                    Ok(Some((language, _))) => language,
                    Ok(None) => {
                        return ShellResponse::error("no model assigned for the current language")
                    }
                    Err(error) => return ShellResponse::error(error.to_string()),
                },
            };
            if config.speech.provider_for(&language)
                == smalltalkai::config::SpeechProvider::RemoteOpenAiCompatible
            {
                let remote_config = config.speech.remote_for(&language);
                let language = if language == "single" {
                    None
                } else {
                    Some(language)
                };
                let fallback_enabled = remote_config.fallback_to_local;
                let fallback_config = config.clone();
                let local_worker = Arc::clone(worker);
                transcribing.insert(job_id);
                let generation = cancel_generation.load(Ordering::SeqCst);
                let cancelled = Arc::clone(cancel_generation);
                let tx = background_tx.clone();
                std::thread::spawn(move || {
                    let result = if cancelled.load(Ordering::SeqCst) != generation {
                        Err("transcription cancelled".to_owned())
                    } else {
                        let remote = smalltalkai::remote_stt::transcribe_wav(
                            &remote_config,
                            &audio,
                            language.as_deref(),
                        );
                        smalltalkai::remote_stt::with_local_fallback(
                            remote,
                            fallback_enabled,
                            || {
                                anyhow::ensure!(
                                    cancelled.load(Ordering::SeqCst) == generation,
                                    "transcription cancelled"
                                );
                                let fallback_language =
                                    smalltalkai::capture_cli::local_fallback_language(
                                        &fallback_config,
                                        language.as_deref(),
                                    )?;
                                let next = smalltalkai::capture_cli::local_fallback_worker_config(
                                    &fallback_config,
                                    &fallback_language,
                                )?;
                                let mut worker = local_worker.lock().map_err(|_| {
                                    anyhow::anyhow!("inference worker mutex poisoned")
                                })?;
                                worker.replace_config(next)?;
                                worker.transcribe_wav(job_id, &audio)
                            },
                        )
                        .map_err(|error| error.to_string())
                    };
                    let _ = tx.send(BackgroundResult::CliTranscription {
                        generation,
                        job_id,
                        result,
                    });
                });
                return ShellResponse::ok("transcription accepted");
            }
            let Some(model_path) = config
                .model_path_for(&language)
                .filter(|path| path.is_file())
            else {
                return ShellResponse::error(format!(
                    "no installed model assigned for language {language}"
                ));
            };
            let runtime =
                smalltalkai::modules::stt_runtime_for_model(config, &language, &model_path);
            if !smalltalkai::modules::runtime_ready(runtime.as_deref()) {
                return ShellResponse::error(format!(
                    "STT runtime is not ready for language {language}"
                ));
            }
            if language != "single" {
                if let Some(filename) = model_path.file_name().and_then(|name| name.to_str()) {
                    if let Some(model) = smalltalkai::models::catalog_for_config(config)
                        .into_iter()
                        .find(|model| model.file == filename)
                    {
                        let language_tag = format!("({language})");
                        if !model.languages.is_empty()
                            && !model
                                .languages
                                .iter()
                                .any(|item| item.ends_with(&language_tag))
                        {
                            return ShellResponse::error(format!(
                                "model {filename} does not support language {language}"
                            ));
                        }
                    }
                }
            }
            let next = match WorkerConfig::for_model(config, &language, model_path) {
                Ok(next) => next,
                Err(error) => return ShellResponse::error(error.to_string()),
            };
            transcribing.insert(job_id);
            let worker = Arc::clone(worker);
            let generation = cancel_generation.load(Ordering::SeqCst);
            let cancelled = Arc::clone(cancel_generation);
            let tx = background_tx.clone();
            std::thread::spawn(move || {
                let result = (|| {
                    let mut worker = worker
                        .lock()
                        .map_err(|_| "inference worker lock poisoned".to_owned())?;
                    if cancelled.load(Ordering::SeqCst) != generation {
                        return Err("transcription cancelled".to_owned());
                    }
                    worker
                        .replace_config(next)
                        .and_then(|_| worker.transcribe_wav(job_id, &audio))
                        .map_err(|error| error.to_string())
                })();
                let _ = tx.send(BackgroundResult::CliTranscription {
                    generation,
                    job_id,
                    result,
                });
            });
            ShellResponse::ok("transcription accepted")
        }
        command @ (ShellCommand::StopRecording { session_id }
        | ShellCommand::StopRecordingPreview { session_id }) => {
            let preview = matches!(command, ShellCommand::StopRecordingPreview { .. });
            if active
                .as_ref()
                .is_some_and(|recording| recording.preview != preview)
            {
                return message_response(false, "capture.sessionMismatch");
            }
            if let Some(recording) = active
                .as_mut()
                .filter(|recording| !recording.preview && recording.session_id == session_id)
            {
                let was_scheduled = recording.stop_deadline.is_some();
                let milliseconds = config.audio.stop_grace_ms;
                if recording.schedule_stop(Instant::now(), milliseconds) {
                    if recording.stop_when_quiet {
                        overlay.set_primary(OverlayPrimary::Transcribing);
                    } else if !was_scheduled {
                        overlay.notify_info(
                            smalltalkai::localization::format(
                                "notice.recordingCountdownMs",
                                &[(
                                    "milliseconds",
                                    &countdown_millis(Duration::from_millis(milliseconds))
                                        .to_string(),
                                )],
                            ),
                            None,
                        );
                    }
                    let remaining = recording
                        .stop_deadline
                        .map(|deadline| {
                            countdown_millis(deadline.saturating_duration_since(Instant::now()))
                        })
                        .unwrap_or(0)
                        .to_string();
                    let args = [("milliseconds", remaining.as_str())];
                    let mut response = ShellResponse::ok(smalltalkai::localization::format(
                        "notice.recordingCountdownMs",
                        &args,
                    ));
                    response
                        .values
                        .extend(smalltalkai::localization::message_values(
                            "notice.recordingCountdownMs",
                            &args,
                        ));
                    return response;
                }
            }
            let Some(recording) = active.take() else {
                return message_response(false, "capture.noRecording");
            };
            if recording.session_id != session_id {
                *active = Some(recording);
                return message_response(false, "capture.sessionMismatch");
            }
            recording_active.store(false, Ordering::Relaxed);
            let preview = recording.preview;
            if !preview {
                overlay.clear_progress();
            }
            let silent = recording.is_silent();
            let duration_ms = recording.started.elapsed().as_millis();
            let frozen_worker = recording.worker_config;
            let samples = recording.samples;
            let chunks = recording.chunks;
            let recorded_samples = chunks.recorded_samples(samples.len());
            let screen_context = Arc::clone(&recording.screen_context);
            tracing::info!(
                session_id,
                duration_ms,
                samples = recorded_samples,
                "recording stop"
            );
            if recorded_samples < MIN_RECORDING_SAMPLES as u64 {
                // The keys were held long enough, so it is the microphone that gave nothing.
                let notice = if duration_ms >= 1_000 {
                    "notice.microphoneSilent"
                } else {
                    "notice.recordingShort"
                };
                if preview {
                    return message_response(false, notice);
                }
                overlay.notify_warning(tr(notice), Duration::from_secs(4));
                restore_overlay_work_state(overlay, false, !transcribing.is_empty());
                events.push(terminal_notice_event_for_session(
                    NoticeLevel::Warning,
                    notice,
                    session_id,
                ));
                return message_response(true, "capture.recordingShort");
            }
            let remote_stt = recording.remote_stt;
            let mode = recording.processing_mode;
            if !remote_stt && !frozen_worker.model_path.is_file() {
                if preview {
                    return message_response(false, "error.modelMissing");
                }
                overlay.notify_error(tr("error.modelMissing"), Duration::from_secs(6));
                restore_overlay_work_state(overlay, false, !transcribing.is_empty());
                events.push(terminal_notice_event_for_session(
                    NoticeLevel::Error,
                    "error.modelMissing",
                    session_id,
                ));
                return skipped_recording_response();
            }
            transcribing.insert(session_id);
            if !preview {
                overlay.set_primary(OverlayPrimary::Transcribing);
                let mut event = ServiceEvent::simple("transcribing");
                event.session_id = Some(session_id);
                events.push(event);
            }
            if !preview && !remote_stt && nonzero_pid(worker_pid).is_none() {
                overlay.notify_info(
                    speech_lifecycle_notice("loading", &frozen_worker.speech_language),
                    None,
                );
                let mut loading = ServiceEvent::simple("model_loading");
                loading.session_id = Some(session_id);
                events.push(loading);
            }
            let worker = Arc::clone(worker);
            let generation = cancel_generation.load(Ordering::SeqCst);
            let cancel_generation = Arc::clone(cancel_generation);
            let tx = background_tx.clone();
            let remote_config = config.speech.remote_for(&frozen_worker.speech_language);
            let fallback_enabled = remote_config.fallback_to_local;
            let fallback_config = config.clone();
            let remote_language = (frozen_worker.speech_language != "single")
                .then(|| frozen_worker.speech_language.clone());
            std::thread::spawn(move || {
                if cancel_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let result = if remote_stt {
                    let submit = |audio: &[i16]| {
                        smalltalkai::remote_stt::transcribe_pcm(
                            &remote_config,
                            audio,
                            remote_language.as_deref(),
                        )
                    };
                    let remote = match mode {
                        ProcessingMode::OneShot => submit(&samples),
                        ProcessingMode::Chunked => transcribe_pcm_chunks(&samples, submit),
                    };
                    smalltalkai::remote_stt::with_local_fallback(remote, fallback_enabled, || {
                        if cancel_generation.load(Ordering::SeqCst) != generation {
                            anyhow::bail!("transcription superseded before local fallback");
                        }
                        let fallback_language = smalltalkai::capture_cli::local_fallback_language(
                            &fallback_config,
                            remote_language.as_deref(),
                        )?;
                        let next = smalltalkai::capture_cli::local_fallback_worker_config(
                            &fallback_config,
                            &fallback_language,
                        )?;
                        let mut worker = worker
                            .lock()
                            .map_err(|_| anyhow::anyhow!("inference worker mutex poisoned"))?;
                        worker.replace_config(next)?;
                        worker.transcribe_pcm_with_mode(session_id, &samples, mode)
                    })
                    .map_err(|error| error.to_string())
                } else {
                    chunks
                        .finish(samples, |samples| {
                            transcribe_recording_pcm(
                                &worker,
                                &frozen_worker,
                                &cancel_generation,
                                generation,
                                session_id,
                                samples,
                                mode,
                            )
                        })
                        .map_err(|error| error.to_string())
                };
                if preview {
                    let _ = tx.send(BackgroundResult::CliTranscription {
                        generation,
                        job_id: session_id,
                        result: result.map(Into::into),
                    });
                    return;
                }
                let screen_context = if result.is_ok() {
                    screen_context.wait(Duration::from_secs(15))
                } else {
                    None
                };
                let _ = tx.send(BackgroundResult::Transcript {
                    generation,
                    session_id,
                    result,
                    screen_context,
                    silent,
                });
            });
            message_response(true, "capture.transcriptionQueued")
        }
        ShellCommand::RecordingPreviewWaveform { session_id } => {
            if !active
                .as_ref()
                .is_some_and(|recording| recording.session_id == session_id)
            {
                return ShellResponse::error("Dictation preview is no longer recording");
            }
            let waveform = overlay.waveform_cell().load(Ordering::Relaxed);
            let mut response = ShellResponse::ok("Dictation preview waveform");
            response.values.insert(
                "waveform".into(),
                smalltalkai::capture::overlay::waveform_text(waveform),
            );
            if let Some(warning) = audio::preview_level_warning(waveform) {
                response
                    .values
                    .insert("level_warning".into(), warning.into());
            }
            response
        }
        ShellCommand::CancelRecordingPreview { session_id } => {
            if active
                .as_ref()
                .is_some_and(|recording| recording.preview && recording.session_id == session_id)
            {
                *active = None;
                recording_active.store(false, Ordering::Relaxed);
            }
            ShellResponse::ok("")
        }
        ShellCommand::RememberDelivery { session_id, text } => {
            if !last_delivery.remember(session_id, text, delivering.contains(&session_id)) {
                return message_response(false, "capture.rememberFailed");
            }
            ShellResponse::ok("dictation remembered in memory")
        }
        ShellCommand::LastDelivery => {
            let mut response = ShellResponse::ok("last dictation");
            response.values.insert(
                "remembered_at_ms".into(),
                last_delivery.remembered_at_ms().to_string(),
            );
            if let Some(text) = last_delivery.text() {
                response.values.insert("text".into(), text.to_owned());
            }
            response
        }
        ShellCommand::BeginDelivery { session_id } => {
            let busy = active.is_some()
                || !transcribing.is_empty()
                || !cleaning.is_empty()
                || !warming.is_empty();
            if !begin_delivery_session(session_id, delivering, busy) {
                return ShellResponse::error("delivery superseded by newer work");
            }
            overlay.clear_notice();
            overlay.set_primary(OverlayPrimary::WaitingForKeys);
            ShellResponse::ok("delivery started")
        }
        ShellCommand::DeliveryProgress { session_id, phase } => {
            // A late delivery must never replace a newer recording's waveform.
            if delivering.contains(&session_id)
                && active.is_none()
                && transcribing.is_empty()
                && cleaning.is_empty()
            {
                overlay.set_primary(OverlayPrimary::for_delivery(phase));
            }
            ShellResponse::ok("delivery progress")
        }
        ShellCommand::DeliveryComplete { session_id } => {
            let removed = delivering.remove(&session_id);
            let pending =
                !transcribing.is_empty() || !cleaning.is_empty() || !delivering.is_empty();
            if removed {
                restore_overlay_work_state(overlay, active.is_some(), pending);
            }
            tracing::info!(session_id, removed, "text delivery completed");
            ShellResponse::ok("delivery completed")
        }
        ShellCommand::Cancel => {
            // Do not start the optional reader just to stop it. Keep IPC and
            // model cancellation off the capture service's control thread.
            std::thread::spawn(|| {
                if let Err(error) = smalltalkai::reader::action("stop", "") {
                    tracing::debug!(%error, "could not stop reader during abort");
                }
            });
            let generation = cancel_generation.fetch_add(1, Ordering::SeqCst) + 1;
            let recording = active.take();
            let had_recording = recording.is_some();
            let had_recording_chunk =
                recording.is_some_and(|recording| recording.chunks.is_pending());
            let had_transcribing = !transcribing.is_empty();
            let had_warming = !warming.is_empty();
            let had_cleaning = !cleaning.is_empty();
            let had_delivering = !delivering.is_empty();
            transcribing.clear();
            warming.clear();
            cleaning.clear();
            delivering.clear();
            recording_active.store(false, Ordering::Relaxed);
            overlay.hide();
            if had_recording || had_transcribing || had_cleaning || had_delivering {
                overlay.notify_info(tr("notice.cancelled"), Some(Duration::from_secs(2)));
            }
            events.push(notice_event(NoticeLevel::Warning, "notice.cancelled"));
            tracing::warn!(
                generation,
                had_recording,
                had_transcribing,
                had_warming,
                had_cleaning,
                had_delivering,
                "global cancellation requested"
            );
            if had_transcribing || had_warming || had_recording_chunk {
                let worker = Arc::clone(worker);
                let tracker = Arc::clone(worker_pid);
                let tx = background_tx.clone();
                let grace = Duration::from_millis(config.speech.worker_shutdown_grace_ms);
                std::thread::spawn(move || {
                    let result =
                        shutdown_shared(worker, tracker, grace).map_err(|error| error.to_string());
                    let _ = tx.send(BackgroundResult::ModelUnloaded { result });
                });
            }
            message_response(true, "capture.cancelRequested")
        }
        ShellCommand::PollEvents { after_seq, .. } => events.response(after_seq),
        ShellCommand::ReloadConfig => match AppConfig::load() {
            // The settings watcher and the program that saved both ask for a reload.
            Ok(next) if next == *config => message_response(true, "capture.configReload"),
            Ok(next) => {
                let audio_changed = next.audio != config.audio
                    || next.diagnostics.log_level != config.diagnostics.log_level;
                match idle_worker_config(&next) {
                    Ok(next_worker) => {
                        smalltalkai::vr::follow(Some(&config.vr), &next.vr);
                        *config = next;
                        subtitles
                            .running()
                            .for_each(|running| running.configure(config));
                        let locale =
                            smalltalkai::localization::set_language(config.general.ui_language);
                        overlay.set_locale(locale);
                        overlay.set_theme(config.general.ui_theme);
                        overlay.set_shortcuts(
                            smalltalkai::shortcuts::current(config, locale),
                            config.general.shortcut_reminders,
                        );
                        if audio_changed {
                            let _ = audio_event_tx.send(AudioEvent::DeviceTopologyChanged);
                            overlay.notify_info(
                                tr("notice.microphoneSwitching"),
                                Some(Duration::from_secs(2)),
                            );
                            events.push(notice_event(
                                NoticeLevel::Info,
                                "notice.microphoneSwitching",
                            ));
                        }
                        let worker = Arc::clone(worker);
                        let tx = background_tx.clone();
                        if active.is_none() && transcribing.is_empty() && warming.is_empty() {
                            std::thread::spawn(move || {
                                let result = worker
                                    .lock()
                                    .map_err(|_| "inference-worker mutex poisoned".to_owned())
                                    .and_then(|mut worker| {
                                        worker
                                            .update_runtime_config(next_worker)
                                            .map_err(|error| error.to_string())
                                    });
                                let _ = tx.send(BackgroundResult::WorkerConfigReplaced { result });
                            });
                        }
                        tracing::info!(
                            audio_changed,
                            "configuration reload accepted; worker changes queued"
                        );
                        let mut response = message_response(true, "capture.configReload");
                        events.push(ServiceEvent::simple("configuration_reloaded"));
                        response
                            .values
                            .insert("restart_audio_service".into(), "false".into());
                        response
                    }
                    Err(error) => ShellResponse::error(error.to_string()),
                }
            }
            Err(error) => ShellResponse::error(error.root_cause().to_string()),
        },
        ShellCommand::PrepareFactoryReset => {
            if downloads.cancel_all() {
                return ShellResponse::error(
                    "Wait for the dictation download to stop, then try again",
                );
            }
            if active.is_some()
                || !transcribing.is_empty()
                || !warming.is_empty()
                || *pending_model_tests != 0
                || !cleaning.is_empty()
                || !delivering.is_empty()
            {
                return ShellResponse::error("Stop dictation before resetting SmallTalkAI");
            }
            let grace = Duration::from_millis(config.speech.worker_shutdown_grace_ms);
            match shutdown_shared(Arc::clone(worker), Arc::clone(worker_pid), grace) {
                Ok(()) => ShellResponse::ok("Ready to reset"),
                Err(error) => ShellResponse::error(error.to_string()),
            }
        }
        ShellCommand::UnloadModel => {
            if nonzero_pid(worker_pid).is_none() {
                // The models of reading aloud are asked at the same time, and tell it themselves.
                if !in_memory.any() {
                    overlay.notify_info(tr("notice.nothingLoaded"), Some(Duration::from_secs(2)));
                }
                return message_response(true, "capture.unloadRequested");
            }
            let worker = Arc::clone(worker);
            let tracker = Arc::clone(worker_pid);
            let tx = background_tx.clone();
            let grace = Duration::from_millis(config.speech.worker_shutdown_grace_ms);
            std::thread::spawn(move || {
                let result =
                    shutdown_shared(worker, tracker, grace).map_err(|error| error.to_string());
                let _ = tx.send(BackgroundResult::ModelUnloaded { result });
            });
            message_response(true, "capture.unloadRequested")
        }
        ShellCommand::TestModel { language, filename } => {
            let language_id = if language == smalltalkai::config::SpeechLanguage::Arabic {
                "ar"
            } else {
                "en"
            };
            if config.speech.provider_for(language_id)
                == smalltalkai::config::SpeechProvider::RemoteOpenAiCompatible
            {
                let audio = smalltalkai::models::smoke_audio_path_for(language);
                if let Err(error) = smalltalkai::models::ensure_smoke_audio(&audio) {
                    return ShellResponse::error(error.to_string());
                }
                let remote_config = config.speech.remote_for(language_id);
                let language = language_id.to_owned();
                let generation = cancel_generation.load(Ordering::SeqCst);
                let cancelled = Arc::clone(cancel_generation);
                let tx = background_tx.clone();
                *pending_model_tests += 1;
                std::thread::spawn(move || {
                    let result = if cancelled.load(Ordering::SeqCst) != generation {
                        Err("remote STT test cancelled".to_owned())
                    } else {
                        smalltalkai::remote_stt::transcribe_wav(
                            &remote_config,
                            &audio,
                            Some(&language),
                        )
                        .map(|said| (said.text, None))
                        .map_err(|error| error.to_string())
                    };
                    let _ = tx.send(BackgroundResult::ModelTested { generation, result });
                });
                return message_response(true, "capture.modelTestQueued");
            }
            let filename = filename.or_else(|| {
                config
                    .speech
                    .model_filename_for(language_id)
                    .map(str::to_owned)
            });
            let Some(filename) = filename else {
                return message_response(false, "error.noModel");
            };
            if let Err(error) = smalltalkai::config::validate_model_filename(&filename) {
                return ShellResponse::error(error.to_string());
            }
            let model_path = config.model_dir_path().join(&filename);
            if !model_path.is_file() {
                return message_response(false, "error.modelMissing");
            }
            let audio = smalltalkai::models::smoke_audio_path_for(language);
            if let Err(error) = smalltalkai::models::ensure_smoke_audio(&audio) {
                return ShellResponse::error(error.to_string());
            }
            if nonzero_pid(worker_pid).is_none() {
                overlay.notify_info(speech_lifecycle_notice("loading", language_id), None);
                events.push(ServiceEvent::simple("model_loading"));
            }
            let worker = Arc::clone(worker);
            let generation = cancel_generation.load(Ordering::SeqCst);
            let cancel_generation = Arc::clone(cancel_generation);
            let tx = background_tx.clone();
            let next_worker = WorkerConfig::for_model(config, language_id, model_path);
            *pending_model_tests += 1;
            std::thread::spawn(move || {
                if cancel_generation.load(Ordering::SeqCst) != generation {
                    let _ = tx.send(BackgroundResult::ModelTested {
                        generation,
                        result: Err("model test cancelled".into()),
                    });
                    return;
                }
                let result = next_worker
                    .map_err(|error| error.to_string())
                    .and_then(|next| {
                        let mut worker = worker.lock().unwrap();
                        if cancel_generation.load(Ordering::SeqCst) != generation {
                            return Err("model test cancelled".to_owned());
                        }
                        // The first run loads the model, so only the second one is timed.
                        worker
                            .replace_config(next)
                            .and_then(|_| worker.transcribe_wav(0, &audio))
                            .and_then(|_| {
                                let started = Instant::now();
                                let text = worker.transcribe_wav(0, &audio)?.text;
                                Ok((text, Some((wav_seconds(&audio), started.elapsed()))))
                            })
                            .map_err(|error| error.to_string())
                    });
                let _ = tx.send(BackgroundResult::ModelTested { generation, result });
            });
            message_response(true, "capture.modelTestQueued")
        }
        ShellCommand::DownloadModel { filename } => downloads.start(config, filename, events),
        ShellCommand::CancelModelDownload { filename } => downloads.cancel(filename, events),
        ShellCommand::RemoveModel { filename } => {
            for words in Words::ALL {
                let model = smalltalkai::subtitles::model(words.of(config));
                if subtitles.is_on(words) && model == filename {
                    return message_response(
                        false,
                        match words {
                            Words::Others => "capture.modelInSubtitles",
                            Words::Own => "capture.modelInLiveTalk",
                        },
                    );
                }
            }
            if active.is_some()
                || !transcribing.is_empty()
                || !warming.is_empty()
                || *pending_model_tests != 0
            {
                return message_response(false, "capture.modelBusy");
            }
            // Windows keeps the file of a loaded model.
            let grace = Duration::from_millis(config.speech.worker_shutdown_grace_ms);
            if let Err(error) = shutdown_shared(Arc::clone(worker), Arc::clone(worker_pid), grace) {
                return ShellResponse::error(error.to_string());
            }
            match downloads.remove_model(&filename) {
                Ok(next) => {
                    *config = next;
                    events.push(ServiceEvent::simple("configuration_reloaded"));
                    message_response(true, "capture.modelRemoved")
                }
                Err(response) => response,
            }
        }
        ShellCommand::ListInputs => match audio::list_input_devices() {
            Ok(devices) => {
                let mut response = ShellResponse::ok("microphone devices");
                for (index, device) in devices.into_iter().enumerate() {
                    response
                        .values
                        .insert(format!("input.{index:03}.label"), device.label);
                    response
                        .values
                        .insert(format!("input.{index:03}.id"), device.id);
                }
                response
            }
            Err(error) => ShellResponse::error(error.to_string()),
        },
        ShellCommand::ListModels => {
            let mut response = ShellResponse::ok("cached models");
            response.values.insert(
                "recommended_model".into(),
                smalltalkai::models::DEFAULT_RECOMMENDED_MODEL.into(),
            );
            for (index, model) in smalltalkai::models::installed_models(config)
                .into_iter()
                .enumerate()
            {
                response.values.insert(
                    format!("installed_model.{index:03}"),
                    format!(
                        "{}|{}|{}|{}",
                        model.file, model.size_mb, model.recommended, model.quant
                    ),
                );
            }
            for (index, model) in smalltalkai::models::downloadable_models(config)
                .into_iter()
                .enumerate()
            {
                response.values.insert(
                    format!("catalog_model.{index:03}"),
                    format!(
                        "{}|{}|{}|{}",
                        model.file, model.size_mb, model.recommended, model.quant
                    ),
                );
            }
            response
        }
        ShellCommand::RefreshModels => match smalltalkai::models::refresh_catalog_cache() {
            Ok(files) => {
                let mut response = message_response(true, "capture.catalogRefreshed");
                response
                    .values
                    .insert("count".into(), files.len().to_string());
                response
            }
            Err(error) => ShellResponse::error(error.to_string()),
        },
        // Normally answered before it comes here, by the thread of the program that asks.
        ShellCommand::Captions { after, .. } => {
            smalltalkai::subtitles::board::CAPTIONS.wait(after, Duration::ZERO)
        }
        ShellCommand::RefreshShortcuts | ShellCommand::ShowShortcuts => {
            let locale = smalltalkai::localization::resolve(config.general.ui_language);
            let text = smalltalkai::shortcuts::current(config, locale);
            overlay.set_shortcuts(text.clone(), config.general.shortcut_reminders);
            if matches!(command, ShellCommand::ShowShortcuts) {
                let notice = if text.is_empty() {
                    tr("shortcut.empty")
                } else {
                    format!("{}\n{text}", tr("shortcut.title"))
                };
                overlay.notify_info(notice, Some(Duration::from_secs(8)));
            }
            ShellResponse::ok("shortcuts refreshed")
        }
        ShellCommand::ShowReading => {
            smalltalkai::capture::reading_tooltip::show(overlay, {
                let tx = background_tx.clone();
                move |loaded| {
                    let _ = tx.send(BackgroundResult::ReaderMemory(loaded));
                }
            });
            ShellResponse::ok("")
        }
        ShellCommand::Subtitles { on } | ShellCommand::LiveTalk { on } => {
            let words = match command {
                ShellCommand::LiveTalk { .. } => Words::Own,
                _ => Words::Others,
            };
            let is_on = subtitles.is_on(words);
            let wanted = on.unwrap_or(!is_on);
            if wanted && !is_on {
                let tx = background_tx.clone();
                match Subtitles::start(words, config, move |news| {
                    let _ = tx.send(BackgroundResult::Subtitles(words, news));
                }) {
                    Ok(started) => *subtitles.slot(words) = Some(started),
                    Err(error) => {
                        let error = error.to_string();
                        overlay.notify_error(&error, Duration::from_secs(6));
                        return told_error(error);
                    }
                }
            } else if !wanted && is_on {
                // Ending a busy worker takes a moment. Dictation does not wait for it.
                let ended = subtitles.slot(words).take();
                std::thread::spawn(move || drop(ended));
                let notice = match words {
                    Words::Others => "subtitles.off",
                    Words::Own => "live_talk.off",
                };
                overlay.notify_info(tr(notice), Some(Duration::from_secs(2)));
            }
            subtitles_state(words, subtitles, events)
        }
        ShellCommand::SubtitlesLock { locked } => {
            let locked = locked.unwrap_or(!config.subtitles.locked);
            let saved = AppConfig::update(|saved| {
                for one in saved.listeners_mut() {
                    one.locked = locked;
                }
                Ok(())
            });
            if let Err(error) = saved {
                overlay.notify_error(tr("notice.deliveryFailed"), Duration::from_secs(6));
                return told_error(error.to_string());
            }
            for one in config.listeners_mut() {
                one.locked = locked;
            }
            subtitles
                .running()
                .for_each(|running| running.configure(config));
            let notice = if locked {
                "subtitles.locked"
            } else {
                "subtitles.unlocked"
            };
            overlay.notify_info(tr(notice), Some(Duration::from_secs(4)));
            subtitles_state(Words::Others, subtitles, events)
        }
        ShellCommand::ShowNotice { level, text } => {
            match level {
                NoticeLevel::Info => overlay.notify_info(&text, Some(Duration::from_secs(2))),
                // The tooltip keeps a long text longer.
                NoticeLevel::Warning => overlay.notify_warning(&text, Duration::from_secs(4)),
                NoticeLevel::Error => overlay.notify_error(&text, Duration::from_secs(6)),
            }
            message_response(true, "capture.noticeShown")
        }
        #[cfg(windows)]
        ShellCommand::RequestAppExit => {
            events.push(ServiceEvent::simple("app_exit_requested"));
            ShellResponse::ok("Desktop exit requested")
        }
        ShellCommand::Shutdown => {
            recording_active.store(false, Ordering::Relaxed);
            *shutting_down = true;
            message_response(true, "capture.shutdown")
        }
    }
}

/// Tells everyone who follows the events, and whoever asked.
pub(crate) fn subtitles_state(
    words: Words,
    subtitles: &Listening,
    events: &mut EventBuffer,
) -> ShellResponse {
    let state = subtitles.state(words);
    let mut event = ServiceEvent::simple(words.id());
    event.values.insert("state".into(), state.into());
    events.push(event);
    let mut response = ShellResponse::ok(state);
    response.values.insert(words.id().into(), state.into());
    response
}

pub(crate) fn resolve_recording_model(
    config: &AppConfig,
    keyboard: impl FnOnce() -> Result<String>,
) -> Result<Option<(String, PathBuf)>> {
    let language = match config.speech.selection_mode {
        ModelSelectionMode::SingleModel => "single".to_owned(),
        ModelSelectionMode::FollowKeyboard => {
            if !config.speech.language_models.values().any(Option::is_some) {
                return Ok(None);
            }
            keyboard()?
        }
    };
    Ok(config
        .model_path_for(&language)
        .filter(|path| path.is_file())
        .map(|path| (language, path)))
}

pub(crate) fn idle_worker_config(config: &AppConfig) -> Result<WorkerConfig> {
    let filename = config
        .speech
        .assigned_models()
        .next()
        .unwrap_or("__unassigned.gguf");
    WorkerConfig::for_model(config, "idle", config.model_dir_path().join(filename))
}

pub(crate) fn wav_seconds(path: &std::path::Path) -> f64 {
    hound::WavReader::open(path).map_or(0.0, |wav| {
        f64::from(wav.duration()) / f64::from(wav.spec().sample_rate.max(1))
    })
}
