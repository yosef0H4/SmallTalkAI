use super::*;
use smalltalkai::capture::events::HISTORY;

fn test_recording(session_id: u64) -> Recording {
    Recording {
        session_id,
        preview: false,
        remote_stt: false,
        processing_mode: ProcessingMode::Chunked,
        worker_config: idle_worker_config(&AppConfig::default()).unwrap(),
        screen_context: Arc::new(ScreenCaptureSlot {
            value: Mutex::new(ScreenCaptureState::Complete(None)),
            ready: Condvar::new(),
        }),
        samples: vec![1],
        chunks: RecordingChunks::default(),
        started: Instant::now(),
        stop_deadline: None,
        stop_ready: false,
        countdown_shown: None,
        stop_when_quiet: false,
        pending_limit_reached: false,
        peak: 0,
    }
}

#[test]
fn a_model_for_every_language_is_announced_in_whole_words() {
    assert_eq!(
        speech_lifecycle_notice("ready", "en-US"),
        "English model loaded"
    );
    for language in ["", "auto"] {
        assert_eq!(
            speech_lifecycle_notice("loading", language),
            "Loading the model…"
        );
        assert_eq!(speech_lifecycle_notice("ready", language), "Model loaded");
    }
}

#[test]
fn stop_grace_keeps_final_samples_and_duplicate_stop_does_not_extend_deadline() {
    let now = Instant::now();
    let mut recording = test_recording(1);
    assert!(recording.schedule_stop(now, 2000));
    recording.samples.extend_from_slice(&[2, 3]);
    assert!(recording.schedule_stop(now + Duration::from_secs(1), 2000));
    assert_eq!(recording.stop_deadline, Some(now + Duration::from_secs(2)));
    assert_eq!(recording.samples, vec![1, 2, 3]);
    recording.stop_ready = true;
    assert!(!recording.schedule_stop(now + Duration::from_secs(2), 2000));
}

#[test]
fn cancelled_or_replaced_recording_does_not_transfer_stop_deadline() {
    let now = Instant::now();
    let mut active = Some(test_recording(1));
    assert!(active.as_mut().unwrap().schedule_stop(now, 2000));
    let cancelled = active.take().unwrap();
    assert_eq!(cancelled.session_id, 1);
    active = Some(test_recording(2));
    assert!(active.as_ref().unwrap().stop_deadline.is_none());
    assert!(!active.as_mut().unwrap().schedule_stop(now, 0));
}

#[test]
fn queued_audio_is_drained_at_deadline_and_only_finishes_once() {
    let now = Instant::now();
    let (tx, rx) = bounded(8);
    let mut active = Some(test_recording(7));
    assert!(active.as_mut().unwrap().schedule_stop(now, 2000));
    tx.send(vec![2, 3]).unwrap();
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(1)),
        GraceTick::Countdown(1000)
    );
    tx.send(vec![4, 5]).unwrap();
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(2)),
        GraceTick::Finish(7)
    );
    assert_eq!(active.as_ref().unwrap().samples, vec![1, 2, 3, 4, 5]);
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(3)),
        GraceTick::None
    );
    active.take();
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(3)),
        GraceTick::None
    );
}

#[test]
fn subsecond_countdown_tracks_the_grace_interval() {
    let now = Instant::now();
    let (_, rx) = bounded(8);
    let mut active = Some(test_recording(9));
    assert!(active.as_mut().unwrap().schedule_stop(now, 750));
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_millis(250)),
        GraceTick::Countdown(500)
    );
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_millis(500)),
        GraceTick::Countdown(250)
    );
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_millis(750)),
        GraceTick::Finish(9)
    );
}

#[test]
fn pending_deadline_is_discarded_on_cancel_or_new_recording() {
    let now = Instant::now();
    let (_, rx) = bounded(8);
    let mut active = Some(test_recording(7));
    assert!(active.as_mut().unwrap().schedule_stop(now, 2000));
    active.take();
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(2)),
        GraceTick::None
    );
    active = Some(test_recording(8));
    assert_eq!(
        advance_stop_grace(&mut active, &rx, now + Duration::from_secs(2)),
        GraceTick::None
    );
    assert_eq!(active.unwrap().session_id, 8);
}

#[test]
fn single_model_uses_global_device_and_keyboard_mode_uses_language_device() {
    use smalltalkai::config::InferenceDevice;
    let mut config = AppConfig::default();
    config.speech.selection_mode = ModelSelectionMode::SingleModel;
    config.speech.inference_device = InferenceDevice::Cpu;
    config
        .speech
        .language_devices
        .insert("single".into(), InferenceDevice::Gpu);
    config
        .speech
        .language_devices
        .insert("en".into(), InferenceDevice::Gpu);
    assert_eq!(
        WorkerConfig::for_model(&config, "single", PathBuf::new())
            .unwrap()
            .inference_device,
        InferenceDevice::Cpu
    );
    config.speech.selection_mode = ModelSelectionMode::FollowKeyboard;
    assert_eq!(
        WorkerConfig::for_model(&config, "en", PathBuf::new())
            .unwrap()
            .inference_device,
        InferenceDevice::Gpu
    );
}

#[test]
fn retry_cache_preserves_final_unicode_payload_and_rejects_obsolete_empty_or_large_writes() {
    let mut cache = LastDeliveryCache::default();
    assert_eq!(cache.text(), None);
    assert_eq!(cache.remembered_at_ms(), 0);
    let final_text = "مرحبا world 🙂 ";
    assert!(cache.remember(42, final_text.into(), true));
    let first_at = cache.remembered_at_ms();
    assert!(first_at > 0);
    assert!(!cache.remember(43, "cancelled".into(), false));
    assert!(!cache.remember(43, String::new(), true));
    assert!(!cache.remember(43, "x".repeat(1024 * 1024 + 1), true));
    assert!(cache.remember(41, "older".into(), true));
    assert_eq!(cache.text(), Some(final_text));
    assert_eq!(cache.remembered_at_ms(), first_at);
    assert!(cache.remember(44, "new target text".into(), true));
    assert_eq!(cache.text(), Some("new target text"));
    assert!(cache.remembered_at_ms() > first_at);
    assert_eq!(
        LastDeliveryCache::default().text(),
        None,
        "new service has no persisted transcript"
    );
}

#[test]
fn inactive_selections_skip_before_keyboard_or_worker_setup() {
    let mut config = AppConfig::default();
    assert!(
        resolve_recording_model(&config, || panic!("single model must ignore keyboard"))
            .unwrap()
            .is_none()
    );
    config.speech.single_model_filename = Some("missing.gguf".into());
    assert!(
        resolve_recording_model(&config, || panic!("missing model must skip"))
            .unwrap()
            .is_none()
    );
    config.speech.selection_mode = ModelSelectionMode::FollowKeyboard;
    config.speech.language_models.insert("ar".into(), None);
    assert!(
        resolve_recording_model(&config, || panic!("all None must skip"))
            .unwrap()
            .is_none()
    );
    config
        .speech
        .language_models
        .insert("en".into(), Some("missing.gguf".into()));
    for language in ["en", "ar", "fr"] {
        assert!(resolve_recording_model(&config, || Ok(language.into()))
            .unwrap()
            .is_none());
    }
    let response = skipped_recording_response();
    assert!(response.ok);
    assert_eq!(response.values["recording"], "skipped");
    assert!(response.events.is_empty());
}

#[test]
fn selection_is_permissive_and_recording_worker_is_frozen() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("arabic.gguf"), b"fixture").unwrap();
    let mut config = AppConfig::default();
    config.speech.model_dir = directory.path().to_string_lossy().into();
    config.speech.selection_mode = ModelSelectionMode::FollowKeyboard;
    config
        .speech
        .language_models
        .insert("fr".into(), Some("arabic.gguf".into()));
    let (language, path) = resolve_recording_model(&config, || Ok("fr".into()))
        .unwrap()
        .unwrap();
    let frozen = WorkerConfig::for_model(&config, &language, path.clone()).unwrap();
    config.speech.language_models.insert("fr".into(), None);
    config.speech.inference_device = smalltalkai::config::InferenceDevice::Cpu;
    assert_eq!(frozen.model_path, path);
    assert_eq!(frozen.speech_language, "fr");
    assert!(resolve_recording_model(&config, || Ok("fr".into()))
        .unwrap()
        .is_none());
}

#[test]
fn event_buffer_assigns_monotonic_sequences() {
    let mut events = EventBuffer::default();
    events.push(ServiceEvent::simple("first"));
    events.push(ServiceEvent::simple("second"));
    assert_eq!(
        events
            .after(0)
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        events
            .after(1)
            .iter()
            .map(|event| event.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["second"]
    );
}

#[test]
fn event_buffer_discards_oldest_items_at_the_history_limit() {
    let mut events = EventBuffer::default();
    for index in 0..=HISTORY {
        events.push(ServiceEvent::simple(format!("event-{index}")));
    }
    let kept = events.after(0);
    assert_eq!(kept.len(), HISTORY);
    assert_eq!(kept[0].seq, 2);
}

#[test]
fn newer_overlay_work_survives_older_transcript_completion() {
    assert_eq!(
        overlay_primary_for_work(true, false),
        OverlayPrimary::Recording
    );
    assert_eq!(
        overlay_primary_for_work(false, true),
        OverlayPrimary::Transcribing
    );
    assert_eq!(
        overlay_primary_for_work(false, false),
        OverlayPrimary::Hidden
    );
}

#[test]
fn stale_audio_error_does_not_invalidate_replacement_stream() {
    assert!(audio_error_is_current(Some(7), 7));
    assert!(!audio_error_is_current(Some(8), 7));
    assert!(!audio_error_is_current(None, 7));
}

#[test]
fn retry_registers_delivery_before_progress_and_rejects_newer_work() {
    let mut delivering = HashSet::new();
    assert!(begin_delivery_session(42, &mut delivering, false));
    assert!(
        delivering.contains(&42),
        "retry progress must have a live session"
    );
    assert!(!begin_delivery_session(43, &mut delivering, true));
    assert!(!begin_delivery_session(41, &mut delivering, false));
    assert_eq!(delivering, HashSet::from([42]));
    assert!(begin_delivery_session(43, &mut delivering, false));
    assert_eq!(delivering, HashSet::from([43]));
}

#[test]
fn endpoint_recovery_retries_are_bounded() {
    let start = Instant::now();
    let mut recovery = DeviceRecovery::new(start);
    assert_eq!(recovery.next_attempt, start + DEVICE_RETRY_DELAYS[0]);
    for (attempt, delay) in DEVICE_RETRY_DELAYS.iter().enumerate().skip(1) {
        let now = start + Duration::from_secs(attempt as u64);
        assert!(recovery.retry(now));
        assert_eq!(recovery.next_attempt, now + *delay);
    }
    assert!(!recovery.retry(start + Duration::from_secs(10)));
}

#[test]
fn screen_context_waits_for_async_capture() {
    let slot = Arc::new(ScreenCaptureSlot {
        value: Mutex::new(ScreenCaptureState::Pending),
        ready: Condvar::new(),
    });
    let producer = Arc::clone(&slot);
    std::thread::spawn(move || {
        producer.complete(Some(cleanup::CleanupImage {
            mime_type: "image/jpeg".into(),
            base64_data: "test".into(),
        }));
    })
    .join()
    .unwrap();
    assert_eq!(
        slot.wait(Duration::from_secs(1))
            .expect("screen context")
            .base64_data,
        "test"
    );
}

#[test]
fn cleanup_failures_explain_the_actionable_reason() {
    assert_eq!(
        cleanup_failure_notice("operation timed out", 30_000),
        "The AI took over 30 seconds — using your original text"
    );
    assert!(
        cleanup_failure_notice("cleanup provider returned HTTP 401", 30_000)
            .contains("did not accept your API key")
    );
    assert!(
        cleanup_failure_notice("cleanup output reached the configured token limit", 30_000)
            .contains("too long for the AI")
    );
}

#[test]
fn a_failed_dictation_names_the_reason() {
    for (error, id) in [
        (
            "gpu_unavailable: Vulkan could not initialize",
            "notice.gpuUnavailable",
        ),
        ("ggml: failed to allocate buffer", "notice.outOfMemory"),
        ("the engine returned null", "notice.engineFailed"),
        (
            "remote STT failed; remote STT returned HTTP 401",
            "notice.serverKey",
        ),
        (
            "remote STT failed; error trying to connect",
            "notice.serverUnreachable",
        ),
        (
            "remote STT failed: HTTP 401; local STT fallback failed: broken",
            "notice.engineFailed",
        ),
    ] {
        assert_eq!(dictation_failure_id(error), id, "{error}");
        assert!(smalltalkai::localization::contains(id));
    }
}

#[test]
fn a_muted_microphone_is_not_a_quiet_room() {
    let mut recording = test_recording(1);
    recording.append_samples(&[0; 1600]);
    assert!(recording.is_silent());
    recording.append_samples(&[0, -3, 2, 0]);
    assert!(!recording.is_silent());
}

#[test]
fn localized_notices_keep_identity_and_terminal_metadata() {
    let event = terminal_notice_event_for_session(NoticeLevel::Warning, "notice.noSpeech", 42);
    assert_eq!(
        event.values.get("message_id").map(String::as_str),
        Some("notice.noSpeech")
    );
    assert_eq!(
        event.values.get("terminal").map(String::as_str),
        Some("true")
    );
    assert_eq!(event.text, "No speech detected");
    let response = message_response(true, "capture.modelTestQueued");
    assert_eq!(
        response.values.get("message_id").map(String::as_str),
        Some("capture.modelTestQueued")
    );
}

#[test]
fn screenshot_progress_is_nonterminal_but_recording_failures_are_terminal() {
    let screenshot = notice_event_for_session(NoticeLevel::Info, "Screen context requested", 42);
    assert!(!screenshot.values.contains_key("terminal"));

    let no_speech =
        terminal_notice_event_for_session(NoticeLevel::Warning, "No speech detected", 42);
    assert_eq!(
        no_speech.values.get("terminal").map(String::as_str),
        Some("true")
    );
}
