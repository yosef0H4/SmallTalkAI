#[cfg(any(target_os = "linux", windows))]
#[test]
fn ocr_copy_feedback_keeps_text_on_clipboard_failure_and_expires() {
    let directory = tempfile::tempdir().unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(
        directory.path().join("config.json"),
    ));
    super::finish_ocr_copy(&app, "  \n ", || panic!("blank OCR must not copy"));
    let empty = app.status();
    assert_eq!(empty["notice_text"], "reader.ocr_empty");
    assert!(empty["notice_preview"].is_null());

    let text = "السطر الأول\nSecond line";
    super::finish_ocr_copy(&app, text, || anyhow::bail!("clipboard busy"));
    let failed = app.status();
    assert_eq!(failed["notice_text"], "reader.ocr_clipboard_failed");
    assert_eq!(failed["notice_preview"], "السطر الأول Second line");

    super::finish_ocr_copy(&app, &text.repeat(30), || Ok(()));
    let copied = app.status();
    assert_eq!(copied["notice_text"], "Text copied");
    let preview = copied["notice_preview"].as_str().unwrap();
    assert!(preview.chars().count() <= 241 && preview.ends_with('…'));
    app.inner.notice.lock().unwrap().expires = Some(std::time::Instant::now());
    let expired = app.status();
    assert_eq!(expired["notice_text"], "");
    assert!(expired["notice_preview"].is_null());
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn aborted_ocr_copy_cannot_publish_late_text() {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    };
    let gate = Mutex::new(());
    let epoch = AtomicU64::new(1);
    let mut clipboard = String::from("original");
    {
        let _abort = gate.lock().unwrap();
        epoch.fetch_add(1, Ordering::AcqRel);
    }
    assert!(super::commit_current_ocr(
        &gate,
        || epoch.load(Ordering::Acquire) == 1,
        || {
            clipboard = "stale OCR".into();
            Ok(())
        }
    )
    .is_err());
    assert_eq!(clipboard, "original");
    super::commit_current_ocr(
        &gate,
        || epoch.load(Ordering::Acquire) == 2,
        || {
            clipboard = "new OCR".into();
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(clipboard, "new OCR");
}
#[test]
fn selected_image_invalidates_queued_prewarm_without_discarding_ready_cache() {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    };
    let intent = Arc::new(Mutex::new(()));
    let epoch = Arc::new(AtomicU64::new(1));
    let cache = Arc::new(Mutex::new(None));
    let (queued_tx, queued_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let gate = Arc::clone(&intent);
    let phase = Arc::clone(&epoch);
    let slot = Arc::clone(&cache);
    let late = std::thread::spawn(move || {
        queued_tx.send(()).unwrap();
        go_rx.recv().unwrap();
        super::commit_current_ocr(
            &gate,
            || phase.load(Ordering::Acquire) == 1,
            || {
                *slot.lock().unwrap() = Some("late worker");
                Ok(())
            },
        )
    });
    queued_rx.recv().unwrap();
    super::end_ocr_prewarm_phase(&intent, &epoch, || true).unwrap();
    go_tx.send(()).unwrap();
    assert!(late.join().unwrap().is_err());
    assert_eq!(*cache.lock().unwrap(), None);

    // A completed prewarm stays available for recognition.
    *cache.lock().unwrap() = Some("ready worker");
    super::end_ocr_prewarm_phase(&intent, &epoch, || true).unwrap();
    assert_eq!(*cache.lock().unwrap(), Some("ready worker"));
    let before = epoch.load(Ordering::Acquire);
    assert!(super::end_ocr_prewarm_phase(&intent, &epoch, || false).is_err());
    assert_eq!(epoch.load(Ordering::Acquire), before);
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn copy_prewarm_cleanup_only_arms_its_own_published_worker() {
    assert!(!super::copy_prewarm_should_arm(0, 0));
    assert!(!super::copy_prewarm_should_arm(0, 7));
    assert!(super::copy_prewarm_should_arm(7, 7));
    assert!(!super::copy_prewarm_should_arm(7, 8));
}

#[test]
fn ocr_prewarm_preserves_until_capture_and_completed_jobs_use_idle_timeout() {
    use super::{ocr_cache_decision, OcrCacheDecision};
    assert_eq!(
        ocr_cache_decision(true),
        OcrCacheDecision::PreserveForCapture
    );
    assert_eq!(ocr_cache_decision(false), OcrCacheDecision::RetainUntilIdle);
}

#[test]
fn aborted_ocr_prewarm_cannot_publish_after_abort_cleanup() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    };
    let gate = Arc::new(Mutex::new(()));
    let current = Arc::new(AtomicBool::new(true));
    let cache = Arc::new(Mutex::new(None));
    let lock = gate.lock().unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let g = Arc::clone(&gate);
    let c = Arc::clone(&current);
    let slot = Arc::clone(&cache);
    let publication = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        super::commit_current_ocr(
            &g,
            || c.load(Ordering::SeqCst),
            || {
                *slot.lock().unwrap() = Some("worker");
                Ok(())
            },
        )
    });
    started_rx.recv().unwrap();
    current.store(false, Ordering::SeqCst);
    *cache.lock().unwrap() = None;
    drop(lock);
    assert!(publication.join().unwrap().is_err());
    assert_eq!(*cache.lock().unwrap(), None);
}

#[test]
fn abort_after_ocr_publication_can_clear_the_published_worker() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    };
    let gate = Arc::new(Mutex::new(()));
    let current = Arc::new(AtomicBool::new(true));
    let cache = Arc::new(Mutex::new(None));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let g = Arc::clone(&gate);
    let c = Arc::clone(&current);
    let slot = Arc::clone(&cache);
    let publication = std::thread::spawn(move || {
        super::commit_current_ocr(
            &g,
            || c.load(Ordering::SeqCst),
            || {
                *slot.lock().unwrap() = Some("worker");
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(())
            },
        )
    });
    entered_rx.recv().unwrap();
    let g = Arc::clone(&gate);
    let c = Arc::clone(&current);
    let slot = Arc::clone(&cache);
    let abort = std::thread::spawn(move || {
        let _guard = g.lock().unwrap();
        c.store(false, Ordering::SeqCst);
        *slot.lock().unwrap() = None;
    });
    release_tx.send(()).unwrap();
    publication.join().unwrap().unwrap();
    abort.join().unwrap();
    assert_eq!(*cache.lock().unwrap(), None);
}

#[test]
#[ignore = "run scripts/test-read-along-remote.py with built helper binaries and a private profile"]
fn remote_read_along_chunks_overlap_independent_ocr() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    };
    use std::time::Duration;
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let base = format!("http://{}", server.server_addr());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let captured = observed.clone();
    let (blocked_tx, blocked_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let serving = std::thread::spawn(move || {
        let mut children = Vec::new();
        let mut speech = 0;
        for _ in 0..3 {
            let mut request = server
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
                .expect("client request missing");
            let path = request.url().to_owned();
            let body: serde_json::Value = serde_json::from_reader(request.as_reader()).unwrap();
            let is_speech = path.contains("audio/speech");
            if is_speech {
                assert_eq!(body["instructions"], "Use a calm voice.");
                speech += 1;
            } else {
                assert_eq!(
                    body["messages"][0]["content"],
                    "Return the visible words only."
                );
            }
            let block = is_speech && speech == 2;
            captured.lock().unwrap().push((path, body));
            let blocked_tx = blocked_tx.clone();
            let release_rx = release_rx.clone();
            children.push(std::thread::spawn(move || {
                if block { blocked_tx.send(()).unwrap(); release_rx.lock().unwrap().recv_timeout(Duration::from_secs(15)).unwrap(); }
                if is_speech {
                    request.respond(tiny_http::Response::from_data(vec![0;4800]).with_header(tiny_http::Header::from_bytes("Content-Type", "audio/pcm;rate=24000;channels=1").unwrap())).unwrap();
                } else {
                    request.respond(super::server_json(200, &serde_json::json!({"choices":[{"message":{"content":"Next page OCR completed during speech synthesis."}}]}))).unwrap();
                }
            }));
        }
        for child in children {
            child.join().unwrap();
        }
    });
    let mut config = super::AppConfig::default();
    config.speech.selection.mode = reader_core::routing::SelectionMode::SingleModel;
    config.speech.provider = reader_core::SpeechProvider::OpenAiCompatible {
        base_url: format!("{base}/tts/v1"),
        model: "remote-tts".into(),
        voice: "test-voice".into(),
        format: "pcm".into(),
        instructions: "Use a calm voice.".into(),
    };
    config.speech.use_feature_key = false;
    config.speech.fallback_to_local = false;
    config.speech.excluded_words = vec!["SKIPME".into()];
    config.ocr.provider = reader_core::OcrProvider::OpenAiCompatible {
        base_url: format!("{base}/ocr/v1"),
        model: "remote-ocr".into(),
        api: reader_core::config::OcrApi::ChatCompletions,
        prompt: "Return the visible words only.".into(),
    };
    config.ocr.fallback_to_local = false;
    let path = reader_core::config::config_path();
    std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(path));
    app.inner.desktop_enabled.store(false, Ordering::Release);
    let units =
        reader_core::text::plan_units(&format!("{}.", "SKIPME ordinaryword ".repeat(80)), 240)
            .unwrap();
    assert!(units.len() > 2);
    let first = app
        .prepare_read_along_chunk(&config, &units[0], 0, false, &|| true)
        .unwrap();
    assert_eq!(first.samples.len(), 2400);
    let producer = app.clone();
    let unit = units[1].clone();
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let producer_config = config.clone();
    let second = std::thread::spawn(move || {
        let result = producer.prepare_read_along_chunk(&producer_config, &unit, 0, true, &|| true);
        finished.store(true, Ordering::Release);
        result
    });
    blocked_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let image = reader_core::config::data_dir().join("capture/mock.png");
    let started = std::time::Instant::now();
    let text = super::run_ocr(&app, &config, &image, 20_000_000, false, || true, None).unwrap();
    assert!(text.contains("Next page OCR"));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        !done.load(Ordering::Acquire),
        "OCR must complete while TTS is still blocked"
    );
    release_tx.send(()).unwrap();
    let next = second.join().unwrap().unwrap();
    assert_eq!(next.samples.len(), 2400);
    assert_eq!(next.unit.unit_index, units[1].unit_index);
    serving.join().unwrap();
    let requests = observed.lock().unwrap();
    let speech: Vec<_> = requests
        .iter()
        .filter(|(path, _)| path.contains("audio/speech"))
        .collect();
    assert_eq!(speech.len(), 2);
    for (_, body) in speech {
        let input = body["input"].as_str().unwrap();
        assert!(input.len() <= 240);
        assert!(!input.contains("SKIPME"));
        assert_eq!(body["model"], "remote-tts");
    }
    app.action_unload().unwrap();
}

#[test]
fn failed_new_read_does_not_publish_the_previous_session_as_live() {
    let directory = tempfile::tempdir().unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(
        directory.path().join("config.json"),
    ));
    app.inner
        .desktop_enabled
        .store(false, std::sync::atomic::Ordering::Release);
    let old = app.inner.generation.advance();
    *app.inner.session.lock().unwrap() = Some(super::Session {
        kept: None,
        options: Default::default(),
        job_id: "old".into(),
        generation: old,
        source: "read-along".into(),
        units: reader_core::text::plan_units("Old page.", 240).unwrap(),
        preparation: std::sync::Arc::new(super::chunk_stream::Progress::new(1)),
    });
    let current = app.inner.generation.advance();
    app.inner.activity.lock().unwrap().begin(current);
    app.report_intent_failure(
        current,
        "Read-along OCR failed",
        &anyhow::anyhow!("provider returned HTTP 400"),
        false,
    );
    let status = app.status();
    assert_eq!(status["state"], "idle");
    assert_eq!(status["chunk_total"], 0);
    assert_eq!(status["chunk_text"], "");
    app.inner.notice.lock().unwrap().expires = Some(std::time::Instant::now());
    assert_eq!(app.status()["notice_text"], "");
    assert!(!app.failed_read_along_area_is_saved());
    let revision = app.begin_repeat_action("read-along");
    assert!(!app.failed_read_along_area_is_saved());
    app.complete_repeat_action(
        revision,
        super::repeat::RepeatPayload::ReadAlong {
            target: super::read_along_capture::Target {
                window: super::read_along_capture::WindowId::X11(77),
                reference_size: None,
                region: super::read_along_capture::Rect {
                    x: 2,
                    y: 3,
                    width: 400,
                    height: 200,
                },
            },
        },
    );
    assert!(app.failed_read_along_area_is_saved());
    app.inner.activity.lock().unwrap().begin(current + 1);
    assert!(!app.failed_read_along_area_is_saved());
}
#[test]
fn read_along_hotkey_stops_an_active_run_without_selecting_again() {
    let directory = tempfile::tempdir().unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(
        directory.path().join("config.json"),
    ));
    app.inner
        .desktop_enabled
        .store(false, std::sync::atomic::Ordering::Release);
    app.inner
        .read_along_active
        .store(true, std::sync::atomic::Ordering::Release);
    assert!(app.action_read_along().unwrap().contains("stopped"));
    assert!(!app
        .inner
        .read_along_active
        .load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn exclusions_apply_to_remote_speech_without_mutating_source_text() {
    let mut config = super::AppConfig::default();
    config.speech.provider = reader_core::SpeechProvider::OpenAiCompatible {
        base_url: "https://example.com/v1".into(),
        model: "tts".into(),
        voice: "voice".into(),
        format: "wav".into(),
        instructions: String::new(),
    };
    config.speech.excluded_words = vec!["marker".into()];
    let original = "Read MARKER this.".to_owned();
    assert_eq!(
        reader_core::launch::prepare_speech_text(&config, &original, false),
        "Read  this."
    );
    assert_eq!(original, "Read MARKER this.");
    assert!(reader_core::launch::prepare_speech_text(&config, "marker", false).is_empty());
}

#[test]
fn prepared_speech_reaches_the_wire_after_model_selection() {
    let mut config = super::AppConfig::default();
    config.speech.selection.single.model = Some("kokoro".into());
    config.speech.selection.single.lowercase = true;
    let text = reader_core::launch::prepare_speech_text(&config, "NASA 42!", false);
    let request = reader_core::wire::WorkerRequest::Synthesize {
        job_id: "job".into(),
        generation: 1,
        sentence: 0,
        unit: 0,
        text,
        voice: "af_heart".into(),
        steps: None,
        language: "en".into(),
        speed: 1.0,
        device: "cpu".into(),
    };
    assert_eq!(serde_json::to_value(request).unwrap()["text"], "nasa 42!");
    config.speech.provider = reader_core::SpeechProvider::LocalSupertonic;
    assert_eq!(
        reader_core::launch::prepare_speech_text(&config, "NASA 42!", false),
        "NASA 42!"
    );
    config.speech.language = "ar".into();
    config.speech.selection.single.model = Some("supertonic3".into());
    let text = reader_core::launch::prepare_speech_text(&config, "٥$ ۱۲۳", false);
    let request = reader_core::wire::WorkerRequest::Synthesize {
        job_id: "job".into(),
        generation: 1,
        sentence: 0,
        unit: 0,
        text,
        voice: "sid:0".into(),
        steps: None,
        language: "ar".into(),
        speed: 1.0,
        device: "cpu".into(),
    };
    assert_eq!(
        serde_json::to_value(request).unwrap()["text"],
        "خمسة دولارات 123"
    );
}
#[test]
fn repeated_page_fingerprint_ignores_spacing_and_ocr_case_jitter() {
    assert_eq!(
        super::text_fingerprint("Dialogue BOX\n Next line"),
        super::text_fingerprint("dialogue box next LINE")
    );
    assert_ne!(
        super::text_fingerprint("First page"),
        super::text_fingerprint("Second page")
    );
}

#[test]
fn generation_options_do_not_change_worker_fingerprint() {
    let mut config = super::AppConfig::default();
    let original = super::fingerprint(&config);
    config.speech.voice = "sid:3".into();
    config.speech.selection.single.voice = Some("sid:3".into());
    config.speech.selection.single.steps = Some(9);
    config.speech.selection.single.speed_percent = Some(130);
    config.speech.speed = 1.3;
    assert_eq!(super::fingerprint(&config), original);
}
#[test]
fn clipboard_privacy_hints_are_exact_and_value_sensitive() {
    use super::{clipboard_dword_disallows, clipboard_has_format, clipboard_kde_hint_is_secret};
    assert!(clipboard_has_format(
        "text/plain\nX-KDE-PASSWORDMANAGERHINT\n",
        "x-kde-passwordManagerHint"
    ));
    assert!(!clipboard_has_format(
        "x-kde-passwordManagerHint-extra\n",
        "x-kde-passwordManagerHint"
    ));
    assert!(clipboard_kde_hint_is_secret(b"secret"));
    assert!(clipboard_kde_hint_is_secret(b" SECRET\n"));
    assert!(!clipboard_kde_hint_is_secret(b"none"));
    assert!(!clipboard_kde_hint_is_secret(b"secret-extra"));
    assert!(clipboard_dword_disallows(&[0, 0, 0, 0]));
    assert!(!clipboard_dword_disallows(&[1, 0, 0, 0]));
    assert!(!clipboard_dword_disallows(&[0, 0, 0]));
}
use super::{next_job_event_sequence, requested_server_model, wait_until_modifiers_released};
use std::time::Duration;

#[cfg(target_os = "linux")]
fn fake_media_bridge(script: &str) -> super::MediaBridge {
    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    super::start_media_bridge_command(command).unwrap()
}

fn test_lifetime(
    total: Duration,
    queue: Duration,
    cold_load: Duration,
) -> super::request_lifetime::RequestLifetime {
    let budgets = reader_core::request_budget::RequestBudgets {
        total,
        queue,
        cold_model_load: cold_load,
        ..Default::default()
    };
    super::request_lifetime::RequestLifetime::new("test", true, budgets)
}

#[cfg(target_os = "linux")]
#[test]
fn stalled_media_bridge_is_killed_and_next_request_reconnects() {
    let bridge = fake_media_bridge("IFS= read -r request; sleep 30");
    let pid = bridge.child.id();
    let lifetime = test_lifetime(
        Duration::from_secs(2),
        Duration::from_millis(100),
        Duration::from_millis(40),
    );
    lifetime.set_stage(reader_core::request_budget::RequestStage::LoadingModel);
    assert!(bridge
        .transcribe(serde_json::json!({"path":"unused"}), &lifetime, |_| Ok(()))
        .is_err());
    drop(bridge);
    for _ in 0..50 {
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());

    let bridge = fake_media_bridge(
        "while IFS= read -r request; do printf '{\"text\":\"ok\",\"pid\":%s}\\n' \"$$\"; done",
    );
    let first = test_lifetime(
        Duration::from_secs(1),
        Duration::from_secs(1),
        Duration::from_secs(1),
    );
    let second = test_lifetime(
        Duration::from_secs(1),
        Duration::from_secs(1),
        Duration::from_secs(1),
    );
    let a = bridge
        .transcribe(serde_json::json!({"path":"one"}), &first, |_| Ok(()))
        .unwrap();
    let b = bridge
        .transcribe(serde_json::json!({"path":"two"}), &second, |_| Ok(()))
        .unwrap();
    assert_eq!(a["text"], "ok");
    assert_eq!(
        a["pid"], b["pid"],
        "the bridge remains warm across requests"
    );
}

#[test]
fn media_bridge_queue_wait_observes_request_deadline() {
    let mutex = std::sync::Mutex::new(None);
    let _held = mutex.lock().unwrap();
    let lifetime = test_lifetime(
        Duration::from_secs(1),
        Duration::from_millis(30),
        Duration::from_secs(1),
    );
    let started = std::time::Instant::now();
    assert!(super::acquire_media_bridge(&mutex, &lifetime).is_err());
    assert!(started.elapsed() < Duration::from_millis(250));
}

#[test]
fn screenshot_settling_begins_after_the_recorded_action_finishes() {
    use reader_core::recorded_action::{KeyEvent, Playback, RecordedAction};
    struct TimedPlayback {
        start: std::time::Instant,
        released: Option<std::time::Instant>,
    }
    impl Playback for TimedPlayback {
        fn wait_until(&mut self, at_ms: u32) -> anyhow::Result<()> {
            std::thread::sleep(
                std::time::Duration::from_millis(u64::from(at_ms))
                    .saturating_sub(self.start.elapsed()),
            );
            Ok(())
        }
        fn key(&mut self, _: &str, down: bool) -> anyhow::Result<()> {
            if !down {
                self.released = Some(std::time::Instant::now());
            }
            Ok(())
        }
    }
    let action = RecordedAction {
        events: vec![
            KeyEvent {
                key: "Space".into(),
                down: true,
                at_ms: 0,
            },
            KeyEvent {
                key: "Space".into(),
                down: false,
                at_ms: 20,
            },
            KeyEvent {
                key: "Space".into(),
                down: true,
                at_ms: 40,
            },
            KeyEvent {
                key: "Space".into(),
                down: false,
                at_ms: 60,
            },
        ],
    };
    let mut playback = TimedPlayback {
        start: std::time::Instant::now(),
        released: None,
    };
    reader_core::recorded_action::replay(&action, &mut playback).unwrap();
    let advanced = std::time::Instant::now();
    super::wait_read_along_settle(advanced, 30, &|| true).unwrap();
    let screenshot = std::time::Instant::now();
    assert!(
        screenshot.duration_since(playback.released.unwrap())
            >= std::time::Duration::from_millis(30)
    );
    assert!(screenshot.duration_since(playback.start) >= std::time::Duration::from_millis(90));
}

#[test]
fn failed_next_page_finishes_and_notice_expires() {
    let directory = tempfile::tempdir().unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(
        directory.path().join("config.json"),
    ));
    app.inner
        .desktop_enabled
        .store(false, std::sync::atomic::Ordering::Release);
    let app_generation = app.inner.generation.advance();
    let mut controller = super::read_along::Controller::new(1);
    let generation = controller.generation();
    controller.set_current_page(generation, 10);
    controller.request_prefetch(generation);
    controller.audio_finished(generation);
    let mut preparation = super::read_along::Preparation::new(true);
    preparation.text = Some("pending speech text".into());
    let target = super::read_along_capture::Target {
        window: super::read_along_capture::WindowId::X11(1),
        reference_size: None,
        region: super::read_along_capture::Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        },
    };
    let revision = app.begin_repeat_action("read-along");
    app.complete_repeat_action(
        revision,
        super::repeat::RepeatPayload::ReadAlong {
            target: target.clone(),
        },
    );
    *app.inner.read_along.lock().unwrap() = Some(super::ReadAlongRun {
        controller,
        target,
        app_generation,
        settings: Default::default(),
        prepared: None,
        next_progress: None,
        next_activity: Some(super::ReadAlongNextActivity {
            phase: "capturing",
            waiting_until: None,
        }),
        first_advance: None,
        preparation,
        active_stream: None,
    });
    app.read_along_failed(
        generation,
        app_generation,
        anyhow::anyhow!("mock transport failure"),
    );
    assert!(app.inner.read_along.lock().unwrap().is_none());
    assert_eq!(app.status()["read_along_active"], false);
    assert!(app
        .inner
        .notice
        .lock()
        .unwrap()
        .text
        .contains("Retry last action"));
    app.inner.notice.lock().unwrap().expires = Some(std::time::Instant::now());
    assert_eq!(app.status()["notice_text"], "");
    assert_eq!(app.status()["state"], "idle");
    assert!(app.failed_read_along_area_is_saved());
    app.inner.activity.lock().unwrap().begin(app_generation + 1);
    assert!(!app.failed_read_along_area_is_saved());
}

#[test]
fn read_along_failure_clears_pending_and_keeps_generation_actionable() {
    let directory = tempfile::tempdir().unwrap();
    let app = super::App::new(reader_core::ConfigStore::new(
        directory.path().join("reader-config.json"),
    ));
    app.inner
        .desktop_enabled
        .store(false, std::sync::atomic::Ordering::Release);
    let generation = app.inner.generation.advance();
    app.inner.activity.lock().unwrap().begin(generation);
    app.inner
        .read_pending
        .store(true, std::sync::atomic::Ordering::Release);
    app.report_intent_failure(
        generation,
        "Read-along selection failed",
        &anyhow::anyhow!("window query was refused"),
        false,
    );
    assert!(!app
        .inner
        .read_pending
        .load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(app.inner.activity.lock().unwrap().phase, "error");
    assert!(app
        .inner
        .notice
        .lock()
        .unwrap()
        .text
        .contains("window query was refused"));
}

#[test]
fn unused_playback_does_not_prevent_render_only_worker_expiry() {
    let audio = super::AudioOutput::new();
    assert!(super::audio_is_idle(&audio));
    audio.inner.state.lock().unwrap().producer_done = false;
    assert!(
        !super::audio_is_idle(&audio),
        "an active producer must retain its worker"
    );
}

#[test]
fn a_client_voice_or_language_fixes_every_chunk() {
    let language = |input| super::server_speech_language(&input);
    assert_eq!(
        language(serde_json::json!({"voice":"af_heart"})).as_deref(),
        Some("en")
    );
    assert_eq!(
        language(serde_json::json!({"voice":"sid:0","language":"ar"})).as_deref(),
        Some("ar")
    );
    assert_eq!(language(serde_json::json!({"model":"kokoro-v1"})), None);
}
#[test]
fn model_validation_defaults_and_rejects_unknown_ids() {
    let request = serde_json::json!({});
    assert_eq!(
        requested_server_model(&request, "kokoro-v1", &["kokoro-v1"]).unwrap(),
        "kokoro-v1"
    );
    let request = serde_json::json!({"model":"smalltalkai-ocr"});
    assert_eq!(
        requested_server_model(
            &request,
            "smalltalkai-ocr",
            &["smalltalkai-ocr", "paddle-ar-en"]
        )
        .unwrap(),
        "smalltalkai-ocr"
    );
    let request = serde_json::json!({"model":"not-installed"});
    assert!(requested_server_model(&request, "kokoro-v1", &["kokoro-v1"]).is_err());
    let request = serde_json::json!({"model":17});
    assert!(requested_server_model(&request, "kokoro-v1", &["kokoro-v1"]).is_err());
}

#[test]
fn pruned_job_events_keep_a_monotonic_sequence() {
    let mut events = Vec::new();
    for _ in 0..300 {
        let sequence = next_job_event_sequence(&events);
        events.push(serde_json::json!({"sequence": sequence}));
        if events.len() > 128 {
            events.remove(0);
        }
    }
    assert_eq!(events.len(), 128);
    let sequences = events
        .iter()
        .map(|event| event["sequence"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert!(sequences.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(sequences.last().copied(), Some(299));
}

#[test]
fn modifier_wait_is_cancellable_and_requires_a_stable_release() {
    assert!(wait_until_modifiers_released(|| false, || Ok(false), Duration::from_secs(2)).is_err());

    let mut states = [true, false, false, false].into_iter();
    let result = wait_until_modifiers_released(
        || true,
        || Ok(states.next().unwrap_or(false)),
        Duration::from_secs(1),
    );
    assert!(result.is_ok());
}
