use smalltalkai::capture::inference_supervisor::{
    nonzero_pid, shutdown_shared, shutdown_shared_if_current, WorkerConfig, WorkerSupervisor,
};
use smalltalkai::capture::recording_chunks::RecordingChunks;
use smalltalkai::capture::watchdog::{Phase, StuckError};
use smalltalkai::config::{InferenceDevice, LogLevel};
use smalltalkai::infer::chunks::SAMPLE_RATE;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn mock_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_smalltalkai_mock_infer"))
}

fn worker_config(model_name: &str, idle: Duration, grace: Duration) -> WorkerConfig {
    let root =
        std::env::temp_dir().join(format!("smalltalkai-worker-tests-{}", std::process::id()));
    WorkerConfig {
        threads: None,
        urgent: true,
        executable: mock_binary(),
        runtime_dir: root.join("runtime"),
        model_path: root.join(model_name),
        log_path: root.join("smalltalkai-mock-infer.log"),
        log_level: LogLevel::Debug,
        inference_device: InferenceDevice::Cpu,
        vulkan_adapter: None,
        speech_language: "en".into(),
        transcription_language: "auto".into(),
        idle_timeout: idle,
        shutdown_grace: grace,
        watchdog: smalltalkai::config::WatchdogConfig::default(),
    }
}

#[test]
fn worker_launches_lazily_and_reuses_warm_process() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    assert_eq!(worker.worker_pid(), None);
    assert_eq!(
        worker.transcribe_pcm(1, &[1, 2, 3]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    let warm_pid = worker.worker_pid().unwrap();
    assert_eq!(
        worker.transcribe_pcm(2, &[4, 5, 6]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    assert_eq!(worker.worker_pid(), Some(warm_pid));
    worker.shutdown_now().unwrap();
    assert_eq!(worker.worker_pid(), None);
}

#[test]
fn live_chunk_and_final_audio_reuse_one_worker() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    let mut recording = RecordingChunks::default();
    let mut samples = vec![1; 40 * SAMPLE_RATE as usize];
    let task = recording.queue(&samples).unwrap();
    let decoded = worker.transcribe_pcm(1, &task.samples);
    task.result.send(decoded).unwrap();
    let (number, first) = recording.poll(&mut samples).unwrap().unwrap();
    assert_eq!(number, 1);
    let pid = worker.worker_pid().unwrap();
    let final_text = recording
        .finish(samples, |chunk| worker.transcribe_pcm(1, chunk))
        .unwrap();
    assert_eq!(final_text, format!("{first} {first}"));
    assert_eq!(worker.worker_pid(), Some(pid));
}

#[test]
fn warm_up_loads_and_primes_worker_before_first_transcript() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    let mut model_loaded = false;
    worker.warm_up(|| model_loaded = true).unwrap();
    assert!(model_loaded);
    let warm_pid = worker.worker_pid().unwrap();
    assert_eq!(
        worker.transcribe_pcm(1, &[1, 2, 3]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    assert_eq!(worker.worker_pid(), Some(warm_pid));
    worker.shutdown_now().unwrap();
}

#[test]
fn repeated_recordings_skip_priming_and_progress_until_worker_replacement() {
    let config = worker_config(
        "normal.gguf",
        Duration::from_millis(20),
        Duration::from_millis(300),
    );
    let mut worker = WorkerSupervisor::new(config.clone());
    let mut loading = 0;
    let mut loaded = 0;
    assert!(worker
        .warm_up_with_progress(|| loading += 1, || loaded += 1)
        .unwrap());
    let pid = worker.worker_pid();
    worker.transcribe_pcm(1, &[1, 2, 3]).unwrap();
    for _ in 0..3 {
        assert!(!worker
            .warm_up_with_progress(|| loading += 1, || loaded += 1)
            .unwrap());
        assert_eq!(worker.worker_pid(), pid);
    }
    assert_eq!((loading, loaded), (1, 1));
    // Regional/language changes with the same model keep its readiness too.
    let mut next = config;
    next.speech_language = "ar".into();
    worker.replace_config(next).unwrap();
    assert!(!worker
        .warm_up_with_progress(|| loading += 1, || loaded += 1)
        .unwrap());
    assert_eq!(worker.worker_pid(), pid);
    thread::sleep(Duration::from_millis(40));
    assert!(worker.shutdown_if_idle(false).unwrap());
    assert!(worker
        .warm_up_with_progress(|| loading += 1, || loaded += 1)
        .unwrap());
    assert_ne!(worker.worker_pid(), pid);
    assert_eq!((loading, loaded), (2, 2));
    worker.shutdown_now().unwrap();
}

#[test]
fn successful_transcription_already_primes_the_worker() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    worker.transcribe_pcm(1, &[1, 2, 3]).unwrap();
    let pid = worker.worker_pid();
    assert!(!worker
        .warm_up_with_progress(
            || panic!("unexpected loading"),
            || panic!("unexpected loaded")
        )
        .unwrap());
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let sound = hound::WavWriter::create(&file, spec).unwrap();
    sound.finalize().unwrap();
    let said = worker.transcribe_wav(2, &file).unwrap();
    assert_eq!(said.text, "mock مرحبا 世界 🙂");
    assert!(!worker
        .warm_up_with_progress(
            || panic!("unexpected loading"),
            || panic!("unexpected loaded")
        )
        .unwrap());
    assert_eq!(worker.worker_pid(), pid);
    worker.shutdown_now().unwrap();
}

#[test]
fn obsolete_queued_shutdown_preserves_the_current_ready_worker() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let shared = Arc::new(Mutex::new(WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ))));
    let mut held = shared.lock().unwrap();
    held.warm_up(|| {}).unwrap();
    let pid = held.worker_pid();
    let tracker = held.pid_tracker();
    let current = Arc::new(AtomicBool::new(true));
    let still_current = Arc::clone(&current);
    let pending_worker = Arc::clone(&shared);
    let pending = thread::spawn(move || {
        shutdown_shared_if_current(
            pending_worker,
            tracker,
            Duration::from_millis(300),
            move || still_current.load(Ordering::SeqCst),
        )
    });
    thread::sleep(Duration::from_millis(30));
    current.store(false, Ordering::SeqCst);
    drop(held);
    pending.join().unwrap().unwrap();
    let mut worker = shared.lock().unwrap();
    assert_eq!(worker.worker_pid(), pid);
    assert!(!worker
        .warm_up_with_progress(
            || panic!("unexpected loading"),
            || panic!("unexpected loaded")
        )
        .unwrap());
    worker.shutdown_now().unwrap();
}

#[test]
fn worker_exits_after_idle_timeout() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_millis(20),
        Duration::from_millis(300),
    ));
    worker.transcribe_pcm(1, &[1]).unwrap();
    thread::sleep(Duration::from_millis(60));
    assert!(worker.shutdown_if_idle(false).unwrap());
    assert_eq!(worker.worker_pid(), None);
}

#[test]
fn says_when_a_model_comes_into_memory_and_when_it_leaves() {
    let (tell, told) = std::sync::mpsc::channel();
    let heard = || told.try_iter().collect::<Vec<bool>>();
    let grace = Duration::from_millis(300);
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_millis(20),
        grace,
    ));
    worker.when_loaded(move |loaded| tell.send(loaded).unwrap());
    worker.transcribe_pcm(1, &[1]).unwrap();
    assert_eq!(heard(), [true]);
    worker.transcribe_pcm(2, &[1]).unwrap();
    assert!(heard().is_empty(), "the same model is still there");
    thread::sleep(Duration::from_millis(60));
    assert!(worker.shutdown_if_idle(false).unwrap());
    assert_eq!(heard(), [false]);
    worker
        .replace_config(worker_config("crash.gguf", Duration::from_secs(10), grace))
        .unwrap();
    assert!(worker.transcribe_pcm(3, &[1]).is_err());
    assert_ne!(
        heard().last(),
        Some(&true),
        "a crashed model is not in memory"
    );
}

#[test]
fn active_work_defers_worker_idle_timeout() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_millis(20),
        Duration::from_millis(300),
    ));
    worker.transcribe_pcm(1, &[1]).unwrap();
    let warm_pid = worker.worker_pid();
    thread::sleep(Duration::from_millis(60));
    assert!(!worker.shutdown_if_idle(true).unwrap());
    assert_eq!(worker.worker_pid(), warm_pid);
    thread::sleep(Duration::from_millis(10));
    assert!(!worker.shutdown_if_idle(false).unwrap());
    assert_eq!(worker.worker_pid(), warm_pid);
    thread::sleep(Duration::from_millis(30));
    assert!(worker.shutdown_if_idle(false).unwrap());
    assert_eq!(worker.worker_pid(), None);
}

#[test]
fn model_switch_recycles_worker_before_next_request() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "first.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    worker.transcribe_pcm(1, &[1]).unwrap();
    assert!(worker.worker_pid().is_some());
    worker
        .replace_config(worker_config(
            "second.gguf",
            Duration::from_secs(10),
            Duration::from_millis(300),
        ))
        .unwrap();
    assert_eq!(worker.worker_pid(), None);
    assert_eq!(
        worker.transcribe_pcm(2, &[2]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    worker.shutdown_now().unwrap();
}

#[test]
fn saving_assignments_does_not_replace_the_warm_selected_model() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    worker.transcribe_pcm(1, &[1]).unwrap();
    let pid = worker.worker_pid().unwrap();
    worker
        .update_runtime_config(worker_config(
            "another-saved-selection.gguf",
            Duration::from_secs(10),
            Duration::from_millis(300),
        ))
        .unwrap();
    assert_eq!(worker.worker_pid(), Some(pid));
    worker.transcribe_pcm(2, &[1]).unwrap();
    assert_eq!(worker.worker_pid(), Some(pid));
    worker.shutdown_now().unwrap();
}

#[test]
fn device_switch_recycles_worker_before_next_request() {
    let mut first = worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    );
    first.inference_device = InferenceDevice::Cpu;

    let mut worker = WorkerSupervisor::new(first);
    worker.transcribe_pcm(1, &[1]).unwrap();
    let first_pid = worker.worker_pid().unwrap();

    let mut second = worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    );
    second.inference_device = InferenceDevice::Gpu;

    worker.replace_config(second).unwrap();
    assert_eq!(worker.worker_pid(), None);

    worker.transcribe_pcm(2, &[2]).unwrap();
    assert_ne!(worker.worker_pid(), Some(first_pid));
    worker.shutdown_now().unwrap();
}

#[test]
fn language_switch_reuses_worker_when_model_path_is_unchanged() {
    let first = worker_config(
        "normal.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    );
    let mut worker = WorkerSupervisor::new(first.clone());
    worker.transcribe_pcm(1, &[1]).unwrap();
    let first_pid = worker.worker_pid().unwrap();
    let mut second = first;
    second.speech_language = "ar".into();
    worker.replace_config(second).unwrap();
    assert_eq!(worker.worker_pid(), Some(first_pid));
    worker.transcribe_pcm(2, &[2]).unwrap();
    assert_eq!(worker.worker_pid(), Some(first_pid));
    worker.shutdown_now().unwrap();
}

#[test]
fn transcription_language_change_reuses_worker() {
    let first = worker_config(
        "echo-language.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    );
    let mut worker = WorkerSupervisor::new(first.clone());
    assert_eq!(worker.transcribe_pcm(1, &[1]).unwrap(), "auto");
    let first_pid = worker.worker_pid().unwrap();
    let mut second = first;
    second.transcription_language = "ar".into();
    // Saving Settings keeps the warm worker; the next recording applies it.
    worker.update_runtime_config(second.clone()).unwrap();
    assert_eq!(worker.worker_pid(), Some(first_pid));
    worker.replace_config(second).unwrap();
    assert_eq!(worker.transcribe_pcm(2, &[2]).unwrap(), "ar");
    assert_eq!(worker.worker_pid(), Some(first_pid));
    worker.shutdown_now().unwrap();
}

#[test]
fn crashed_worker_is_discarded_and_recoverable() {
    let mut worker = WorkerSupervisor::new(worker_config(
        "crash.gguf",
        Duration::from_secs(10),
        Duration::from_millis(300),
    ));
    assert!(worker.transcribe_pcm(1, &[1]).is_err());
    assert_eq!(worker.worker_pid(), None);
    worker
        .replace_config(worker_config(
            "normal.gguf",
            Duration::from_secs(10),
            Duration::from_millis(300),
        ))
        .unwrap();
    assert_eq!(
        worker.transcribe_pcm(2, &[2]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    worker.shutdown_now().unwrap();
}

#[test]
fn blocked_inference_is_force_terminated_by_exact_pid() {
    let shared = Arc::new(Mutex::new(WorkerSupervisor::new(worker_config(
        "hang.gguf",
        Duration::from_secs(10),
        Duration::from_millis(100),
    ))));
    let tracker = shared.lock().unwrap().pid_tracker();
    let request_worker = Arc::clone(&shared);
    let request = thread::spawn(move || request_worker.lock().unwrap().transcribe_pcm(1, &[1]));
    let deadline = Instant::now() + Duration::from_secs(3);
    while nonzero_pid(&tracker).is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        nonzero_pid(&tracker).is_some(),
        "mock worker did not launch"
    );
    thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    shutdown_shared(
        Arc::clone(&shared),
        Arc::clone(&tracker),
        Duration::from_millis(100),
    )
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(4));
    let _ = request.join().unwrap();
    assert_eq!(nonzero_pid(&tracker), None);
}

fn quick_watchdog_worker(model_name: &str, device: InferenceDevice) -> WorkerSupervisor {
    let mut config = worker_config(
        model_name,
        Duration::from_secs(10),
        Duration::from_millis(300),
    );
    config.inference_device = device;
    let worker = WorkerSupervisor::new(config);
    // The CPU limits are minutes long; shrink them to about half a second.
    worker.watchdog().scale_deadlines_for_tests(0.005);
    worker
}

#[test]
fn stuck_transcription_is_ended_by_the_watchdog_and_recoverable() {
    let mut worker = quick_watchdog_worker("hang.gguf", InferenceDevice::Cpu);
    let started = Instant::now();
    let error = worker.transcribe_pcm(1, &[1]).unwrap_err();
    let stuck = StuckError::parse(&error.to_string()).expect("a stuck report");
    assert_eq!(stuck.phase, Phase::Transcribing);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the hang was ended quickly"
    );
    assert_eq!(worker.worker_pid(), None, "the stuck worker is gone");
    assert!(
        worker.watchdog().snapshot().is_none(),
        "nothing is timed after the failure"
    );
    worker
        .replace_config(worker_config(
            "normal.gguf",
            Duration::from_secs(10),
            Duration::from_millis(300),
        ))
        .unwrap();
    assert_eq!(
        worker.transcribe_pcm(2, &[2]).unwrap(),
        "mock مرحبا 世界 🙂"
    );
    worker.shutdown_now().unwrap();
}

#[test]
fn stuck_model_startup_is_reported_as_loading() {
    let mut worker = quick_watchdog_worker("hang-handshake.gguf", InferenceDevice::Cpu);
    let error = worker.transcribe_pcm(1, &[1]).unwrap_err();
    let stuck = StuckError::parse(&error.to_string()).expect("a stuck report");
    assert_eq!(stuck.phase, Phase::Loading);
    assert_eq!(worker.worker_pid(), None);
}

#[test]
fn a_chosen_device_is_never_overridden_after_a_hang() {
    let mut worker = quick_watchdog_worker("hang.gguf", InferenceDevice::Gpu);
    assert!(worker.transcribe_pcm(1, &[1]).is_err());
    assert_eq!(
        worker.worker_pid(),
        None,
        "nothing else was started in its place"
    );
}
