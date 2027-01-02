//! Results of work that ran on other threads.
use super::*;

pub(crate) fn handle_background(result: BackgroundResult, context: &mut BackgroundContext<'_>) {
    match result {
        BackgroundResult::Subtitles(_, subtitles::News::Warning(text)) => {
            context.overlay.notify_warning(text, Duration::from_secs(8));
        }
        BackgroundResult::Subtitles(_, subtitles::News::InMemory(loaded)) => {
            context
                .in_memory
                .worker(loaded, context.overlay, context.events);
        }
        BackgroundResult::Subtitles(_, subtitles::News::Ready) => {
            context
                .overlay
                .notify_info(tr("live_talk.on"), Some(Duration::from_secs(3)));
        }
        BackgroundResult::Subtitles(_, subtitles::News::Locked) => {
            context
                .overlay
                .notify_info(tr("subtitles.locked"), Some(Duration::from_secs(4)));
        }
        BackgroundResult::Subtitles(words, subtitles::News::Failed(text)) => {
            context.overlay.notify_error(text, Duration::from_secs(8));
            // Ending a busy worker takes a moment.
            let ended = context.subtitles.slot(words).take();
            std::thread::spawn(move || drop(ended));
            subtitles_state(words, context.subtitles, context.events);
        }
        BackgroundResult::CliTranscription {
            generation,
            job_id,
            result,
        } => {
            let cancelled = context.cancel_generation.load(Ordering::SeqCst) != generation;
            if !cancelled {
                context.transcribing.remove(&job_id);
            }
            let mut event = ServiceEvent::simple("cli_transcription");
            event.values.insert("job_id".into(), job_id.to_string());
            match if cancelled {
                Err("transcription cancelled".to_owned())
            } else {
                result
            } {
                Ok(said) => {
                    let all = serde_json::to_string(&said).unwrap_or_default();
                    event.values.insert("transcript".into(), all);
                    event.values.insert("text".into(), said.text);
                }
                Err(error) => {
                    event.values.insert("error".into(), error);
                }
            }
            context.events.push(event);
        }
        BackgroundResult::Transcript {
            generation,
            session_id,
            result,
            screen_context,
            silent,
        } => {
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                tracing::info!(
                    session_id,
                    generation,
                    "discarding stale transcript after cancellation"
                );
                return;
            }
            context.transcribing.remove(&session_id);
            let has_pending_work = !context.transcribing.is_empty()
                || !context.cleaning.is_empty()
                || !context.delivering.is_empty();
            match result {
                Ok(text) if text.trim().is_empty() => {
                    let notice = if silent {
                        "notice.microphoneSilent"
                    } else {
                        "notice.noSpeech"
                    };
                    context
                        .overlay
                        .notify_warning(tr(notice), Duration::from_secs(4));
                    restore_overlay_work_state(
                        context.overlay,
                        context.active_recording,
                        has_pending_work,
                    );
                    context.events.push(terminal_notice_event_for_session(
                        NoticeLevel::Warning,
                        notice,
                        session_id,
                    ));
                }
                Ok(text) => {
                    if context.log_transcripts {
                        tracing::info!(target: "smalltalkai_privacy", session_id, privacy_opt_in = true, transcript = %text, "transcript content logging enabled by user");
                    }
                    if context.cleanup_config.enabled {
                        context.cleaning.insert(session_id);
                        if !context.active_recording {
                            context.overlay.set_primary(OverlayPrimary::Cleaning);
                        }
                        let heard = truncate_notice(&text, 72);
                        context.overlay.notify_info(
                            smalltalkai::localization::format("notice.heard", &[("text", &heard)]),
                            None,
                        );
                        let mut event = ServiceEvent::simple("cleanup_started");
                        event.session_id = Some(session_id);
                        context.events.push(event);
                        let tx = context.background_tx.clone();
                        let config = context.cleanup_config.clone();
                        let raw = text;
                        std::thread::spawn(move || {
                            let result =
                                cleanup::clean_transcript(&config, &raw, screen_context.as_ref())
                                    .map_err(|error| error.to_string());
                            let _ = tx.send(BackgroundResult::CleanupFinished {
                                generation,
                                session_id,
                                raw,
                                result,
                            });
                        });
                    } else {
                        context.delivering.insert(session_id);
                        restore_overlay_after_success(
                            context.overlay,
                            context.active_recording,
                            true,
                            context.delivery_mode,
                        );
                        push_transcript_event(context.events, session_id, text);
                    }
                }
                Err(error) => {
                    tracing::error!(session_id, %error, "speech engine failed");
                    if let Some(stuck) = StuckError::parse(&error) {
                        let event = stuck_notice(context.overlay, stuck, Some(session_id));
                        context.events.push(event);
                        restore_overlay_work_state(
                            context.overlay,
                            context.active_recording,
                            has_pending_work,
                        );
                        return;
                    }
                    let notice = dictation_failure_id(&error);
                    context
                        .overlay
                        .notify_error(tr(notice), Duration::from_secs(5));
                    restore_overlay_work_state(
                        context.overlay,
                        context.active_recording,
                        has_pending_work,
                    );
                    context.events.push(terminal_notice_event_for_session(
                        NoticeLevel::Error,
                        notice,
                        session_id,
                    ));
                }
            }
        }
        BackgroundResult::CleanupFinished {
            generation,
            session_id,
            raw,
            result,
        } => {
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                tracing::info!(
                    session_id,
                    generation,
                    "discarding stale AI cleanup after cancellation"
                );
                return;
            }
            context.cleaning.remove(&session_id);
            match result {
                Ok(cleaned) => {
                    tracing::info!(target: "smalltalkai_privacy", session_id, raw_chars = raw.chars().count(), cleaned_chars = cleaned.text.chars().count(), latency_ms = cleaned.latency_ms, model = %cleaned.model, "AI cleanup complete");
                    context.delivering.insert(session_id);
                    restore_overlay_after_success(
                        context.overlay,
                        context.active_recording,
                        true,
                        context.delivery_mode,
                    );
                    push_transcript_event(context.events, session_id, cleaned.text);
                }
                Err(error) => {
                    tracing::warn!(session_id, %error, "AI cleanup failed; delivering original transcript");
                    let failure_notice =
                        cleanup_failure_notice(&error, context.cleanup_config.timeout_ms);
                    context
                        .overlay
                        .notify_warning(&failure_notice, Duration::from_secs(5));
                    let id = smalltalkai::cleanup::failure_id(&error);
                    let args = [(
                        "seconds",
                        timeout_ms_seconds(context.cleanup_config.timeout_ms),
                    )];
                    let mut event = notice_event_for_session(NoticeLevel::Warning, id, session_id);
                    event.text = failure_notice;
                    event
                        .values
                        .extend(smalltalkai::localization::message_values(
                            id,
                            &[(args[0].0, &args[0].1)],
                        ));
                    context.events.push(event);
                    context.delivering.insert(session_id);
                    restore_overlay_work_state(context.overlay, context.active_recording, true);
                    push_transcript_event(context.events, session_id, raw);
                }
            }
        }
        BackgroundResult::ModelUnloaded { result } => match result {
            Ok(()) => {
                context
                    .overlay
                    .notify_info(tr("notice.modelUnloaded"), Some(Duration::from_secs(2)));
            }
            Err(error) => {
                tracing::warn!(%error, "worker shutdown failed");
                context
                    .overlay
                    .notify_error(tr("notice.actionFailed"), Duration::from_secs(6));
            }
        },
        BackgroundResult::InMemory(loaded) => {
            context
                .in_memory
                .worker(loaded, context.overlay, context.events);
        }
        BackgroundResult::ReaderMemory(loaded) => {
            context
                .in_memory
                .reader(loaded, context.overlay, context.events);
        }
        BackgroundResult::WorkerConfigReplaced { result } => match result {
            Ok(()) => tracing::info!("disposable inference-worker configuration applied"),
            Err(error) => {
                tracing::error!(%error, "applying inference-worker configuration failed");
                context
                    .overlay
                    .notify_error(tr("notice.workerFailed"), Duration::from_secs(6));
                context
                    .events
                    .push(notice_event(NoticeLevel::Error, "notice.workerFailed"));
            }
        },
        BackgroundResult::ModelLoading {
            generation,
            session_id,
            language,
        } => {
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            context
                .overlay
                .notify_info(speech_lifecycle_notice("loading", &language), None);
            let mut loading = ServiceEvent::simple("model_loading");
            loading.session_id = Some(session_id);
            context.events.push(loading);
        }
        BackgroundResult::ModelLoaded {
            generation,
            session_id,
            language,
        } => {
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                tracing::info!(
                    generation,
                    "discarding stale model-loaded event after cancellation"
                );
                return;
            }
            tracing::info!("speech model loaded; priming inference engine");
            context
                .overlay
                .notify_info(speech_lifecycle_notice("warming", &language), None);
            let mut loaded = ServiceEvent::simple("model_loaded");
            loaded.session_id = session_id;
            context.events.push(loaded);
        }
        BackgroundResult::ModelWarmed {
            generation,
            session_id,
            language,
            result,
        } => {
            if let Some(session_id) = session_id {
                context.warming.remove(&session_id);
            }
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                tracing::info!(
                    generation,
                    "discarding stale model-warmed event after cancellation"
                );
                return;
            }
            match result {
                Ok(true) => {
                    tracing::info!("speech model warmed while recording");
                    context.overlay.notify_info(
                        speech_lifecycle_notice("ready", &language),
                        Some(Duration::from_secs(2)),
                    );
                    let mut ready = ServiceEvent::simple("model_ready");
                    ready.session_id = session_id;
                    context.events.push(ready);
                }
                Ok(false) => {
                    tracing::debug!("reusing ready speech model; no warm-up needed");
                    let mut reused = ServiceEvent::simple("model_reused");
                    reused.session_id = session_id;
                    context.events.push(reused);
                }
                Err(error) => {
                    tracing::warn!(%error, "speech-model warm-up failed; transcription will retry");
                    if let Some(stuck) = StuckError::parse(&error) {
                        let event = stuck_notice(context.overlay, stuck, None);
                        context.events.push(event);
                        return;
                    }
                    let notice = if error.contains("gpu_unavailable") {
                        "notice.gpuUnavailable"
                    } else {
                        "notice.modelRetry"
                    };
                    context
                        .overlay
                        .notify_warning(tr(notice), Duration::from_secs(5));
                }
            }
        }
        BackgroundResult::ModelTested { generation, result } => {
            *context.pending_model_tests = context.pending_model_tests.saturating_sub(1);
            if context.cancel_generation.load(Ordering::SeqCst) != generation {
                tracing::info!(
                    generation,
                    "discarding stale model-test event after cancellation"
                );
                return;
            }
            match result {
                Ok((text, speed)) => {
                    tracing::info!(target: "smalltalkai_privacy", model_test = true, transcript_chars = text.chars().count(), "model-test transcript ready");
                    if context.log_transcripts {
                        tracing::info!(target: "smalltalkai_privacy", model_test = true, privacy_opt_in = true, transcript = %text, "model-test transcript content logging enabled by user");
                    }
                    context
                        .overlay
                        .notify_info(tr("notice.testPassed"), Some(Duration::from_secs(2)));
                    let mut event = ServiceEvent::simple("model_test_complete");
                    event.text = smalltalkai::localization::format(
                        "notice.testResult",
                        &[("count", &text.chars().count().to_string())],
                    );
                    event
                        .values
                        .extend(smalltalkai::localization::message_values(
                            "notice.testResult",
                            &[("count", &text.chars().count().to_string())],
                        ));
                    if let Some((audio, took)) = speed {
                        event
                            .values
                            .insert("audio_seconds".into(), audio.to_string());
                        event
                            .values
                            .insert("seconds".into(), took.as_secs_f64().to_string());
                    }
                    context.events.push(event);
                }
                Err(error) => {
                    tracing::error!(%error, "model test failed");
                    context
                        .overlay
                        .notify_error(tr("notice.testFailed"), Duration::from_secs(3));
                    context
                        .events
                        .push(notice_event(NoticeLevel::Error, "notice.testFailed"));
                }
            }
        }
        BackgroundResult::Download(news) => {
            if context.downloads.news(news, context.events) {
                *context.reload_config = true;
            }
        }
    }
}
