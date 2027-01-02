use anyhow::{Context, Result};
use clap::Parser;
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender};
use reader_core::processing::ProcessingMode;
use smalltalkai::capture::audio::{self, AudioEvent};
use smalltalkai::capture::downloads::{self, Downloads};
use smalltalkai::capture::events::{
    message as message_response, notice as notice_event, EventBuffer,
};
use smalltalkai::capture::inference_supervisor::{
    nonzero_pid, shutdown_shared, shutdown_shared_if_current, WorkerConfig, WorkerSupervisor,
};
use smalltalkai::capture::ipc_server::{self, ControlRequest};
use smalltalkai::capture::overlay::{OverlayHandle, OverlayPrimary};
use smalltalkai::capture::recording_chunks::RecordingChunks;
use smalltalkai::capture::screen_context;
use smalltalkai::capture::state::ServiceState;
use smalltalkai::capture::watchdog::{Phase as WatchdogPhase, StuckError, Watchdog};
use smalltalkai::cleanup;
use smalltalkai::common::shell_protocol::{NoticeLevel, ServiceEvent, ShellCommand, ShellResponse};
use smalltalkai::config::{AppConfig, CleanupConfig, ModelSelectionMode};
use smalltalkai::infer::chunks::speech_has_ended;
use smalltalkai::infer::chunks::transcribe_pcm_chunks;
use smalltalkai::localization::tr;
use smalltalkai::subtitles::{self, Listening, Subtitles, Words};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};

mod background;
mod control;
mod notices;
mod overlay_state;
mod recording;
mod screen;

use background::*;
use control::*;
use notices::*;
use overlay_state::*;
use recording::*;
use screen::*;

/// 100 ms at 16 kHz, besides the lead-in.
const MIN_RECORDING_SAMPLES: usize = 1_600 + audio::LEAD_IN_MS * 16;
/// Up to this finish delay it only protects the last syllable, so it ends once the speaker
/// has. A longer one was chosen to keep listening and always runs in full.
const SYLLABLE_GRACE_MS: u64 = 500;
// Bound pending audio when no chunk can be retired, including one-shot recording.
const MAX_PENDING_SAMPLES: usize = audio::OUTPUT_SAMPLE_RATE as usize * 30 * 60;
const DEVICE_RETRY_DELAYS: [Duration; 5] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

#[derive(Debug, Parser)]
#[command(
    name = "smalltalkai-capture",
    about = "Persistent lightweight SmallTalkAI audio capture service"
)]
struct Args {
    #[arg(
        long,
        required_unless_present = "token_file",
        conflicts_with = "token_file"
    )]
    token: Option<String>,
    #[arg(long, required_unless_present = "token")]
    token_file: Option<PathBuf>,
    #[arg(long)]
    state_file: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
    /// Window of the desktop shell, for commands and events without helper processes.
    #[cfg(windows)]
    #[arg(long)]
    shell_window: Option<isize>,
}

#[derive(Debug)]
enum BackgroundResult {
    CliTranscription {
        generation: u64,
        job_id: u64,
        result: Result<smalltalkai::transcript::Transcript, String>,
    },
    Transcript {
        generation: u64,
        session_id: u64,
        result: Result<String, String>,
        screen_context: Option<cleanup::CleanupImage>,
        /// The microphone sent nothing but zeros.
        silent: bool,
    },
    CleanupFinished {
        generation: u64,
        session_id: u64,
        raw: String,
        result: Result<cleanup::CleanupResult, String>,
    },
    ModelUnloaded {
        result: Result<(), String>,
    },
    /// A model of dictation, subtitles or live talking is in memory now, or no longer.
    InMemory(bool),
    /// The same for the voices and the OCR of the Reader.
    ReaderMemory(bool),
    WorkerConfigReplaced {
        result: Result<(), String>,
    },
    ModelLoading {
        generation: u64,
        session_id: u64,
        language: String,
    },
    ModelLoaded {
        generation: u64,
        session_id: Option<u64>,
        language: String,
    },
    ModelWarmed {
        generation: u64,
        session_id: Option<u64>,
        language: String,
        result: Result<bool, String>,
    },
    /// The text, with the seconds of speech and how long they took on this computer.
    ModelTested {
        generation: u64,
        result: Result<(String, Option<(f64, Duration)>), String>,
    },
    Download(downloads::News),
    Subtitles(Words, subtitles::News),
}

#[derive(Default)]
struct LastDeliveryCache(Option<(u64, String, u64)>);
impl LastDeliveryCache {
    fn remember(&mut self, session_id: u64, text: String, pending: bool) -> bool {
        if !pending || text.is_empty() || text.len() > 1024 * 1024 {
            return false;
        }
        if self
            .0
            .as_ref()
            .is_none_or(|(previous, _, _)| session_id >= *previous)
        {
            let remembered_at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64;
            self.0 = Some((
                session_id,
                text,
                remembered_at_ms.max(self.remembered_at_ms().saturating_add(1)),
            ));
        }
        true
    }
    fn remembered_at_ms(&self) -> u64 {
        self.0.as_ref().map_or(0, |(_, _, at)| *at)
    }
    fn text(&self) -> Option<&str> {
        self.0.as_ref().map(|(_, text, _)| text.as_str())
    }
}

struct ControlContext<'a> {
    config: &'a mut AppConfig,
    worker: &'a Arc<Mutex<WorkerSupervisor>>,
    worker_pid: &'a Arc<AtomicU32>,
    background_tx: &'a Sender<BackgroundResult>,
    downloads: &'a mut Downloads,
    overlay: &'a OverlayHandle,
    recording_active: &'a Arc<AtomicBool>,
    capture: &'a mut Option<audio::CaptureHandle>,
    capture_gain: &'a mut f32,
    frame_tx: &'a Sender<Vec<i16>>,
    audio_event_tx: &'a Sender<AudioEvent>,
    cancel_generation: &'a Arc<AtomicU64>,
    events: &'a mut EventBuffer,
    active: &'a mut Option<Recording>,
    transcribing: &'a mut HashSet<u64>,
    warming: &'a mut HashSet<u64>,
    pending_model_tests: &'a mut usize,
    cleaning: &'a mut HashSet<u64>,
    delivering: &'a mut HashSet<u64>,
    last_delivery: &'a mut LastDeliveryCache,
    shutting_down: &'a mut bool,
    subtitles: &'a mut Listening,
    in_memory: &'a mut ModelsInMemory,
}

struct BackgroundContext<'a> {
    reload_config: &'a mut bool,
    downloads: &'a mut Downloads,
    overlay: &'a OverlayHandle,
    events: &'a mut EventBuffer,
    log_transcripts: bool,
    cleanup_config: &'a CleanupConfig,
    delivery_mode: smalltalkai::config::TextDeliveryMode,
    background_tx: &'a Sender<BackgroundResult>,
    active_recording: bool,
    transcribing: &'a mut HashSet<u64>,
    warming: &'a mut HashSet<u64>,
    pending_model_tests: &'a mut usize,
    cleaning: &'a mut HashSet<u64>,
    delivering: &'a mut HashSet<u64>,
    cancel_generation: &'a AtomicU64,
    subtitles: &'a mut Listening,
    in_memory: &'a mut ModelsInMemory,
}

/// A client that asked for events before there were any. Holding its reply lets it
/// sleep, and hands it the next event at once.
struct EventWaiter {
    after_seq: u64,
    deadline: Instant,
    reply: Sender<ShellResponse>,
}
impl EventWaiter {
    /// The connection stops waiting for capture after 30 seconds.
    const LONGEST: u64 = 25_000;

    fn answered(&self, events: &EventBuffer) -> bool {
        // A higher number than ours was counted by an earlier capture process.
        let due = events.next_seq != self.after_seq || Instant::now() >= self.deadline;
        if due {
            let _ = self.reply.send(events.response(self.after_seq));
        }
        due
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let token = match (&args.token, &args.token_file) {
        (Some(token), None) => token.clone(),
        (None, Some(path)) => std::fs::read_to_string(path)
            .context("reading capture authentication token")?
            .trim()
            .to_owned(),
        _ => anyhow::bail!("provide one capture authentication source"),
    };
    anyhow::ensure!(!token.is_empty(), "capture authentication token is empty");
    if let Some(config) = &args.config {
        std::env::set_var("SMALLTALKAI_CONFIG", config);
    }
    let state_file = args
        .state_file
        .unwrap_or_else(AppConfig::service_state_path);
    let mut config = AppConfig::load()?;
    config.validate()?;
    let locale = smalltalkai::localization::set_language(config.general.ui_language);
    smalltalkai::logging::init_component(
        "capture",
        &AppConfig::capture_log_path(),
        &config.diagnostics.log_level,
    )?;
    tracing::info!(pid = std::process::id(), config = %AppConfig::config_path().display(), "capture service starting");

    std::thread::spawn(|| {
        if let Err(error) = smalltalkai::agent_skills::refresh() {
            tracing::warn!("the skills for agents could not be updated: {error:#}");
        }
    });
    let overlay = OverlayHandle::spawn()?;
    overlay.set_locale(locale);
    overlay.set_theme(config.general.ui_theme);
    overlay.set_shortcuts(
        smalltalkai::shortcuts::current(&config, locale),
        config.general.shortcut_reminders,
    );
    let recording_active = Arc::new(AtomicBool::new(false));
    let cancel_generation = Arc::new(AtomicU64::new(0));
    let (frame_tx, frame_rx) = bounded::<Vec<i16>>(4096);
    let (audio_event_tx, audio_event_rx) = unbounded::<AudioEvent>();
    let _device_notifications = audio::watch_device_changes(audio_event_tx.clone())
        .map_err(|error| {
            tracing::warn!(%error, "Audio endpoint notifications unavailable; recording-start recovery remains active");
            error
        })
        .ok();
    let mut capture = audio::start_capture(
        &config.audio.preferred_device_id,
        config.audio.gain,
        frame_tx.clone(),
        Some(overlay.waveform_cell()),
        Some(Arc::clone(&recording_active)),
        Some(audio_event_tx.clone()),
    )
    .map_err(|error| {
        tracing::warn!(%error, "no microphone available at capture-service startup; will retry when recording starts");
        error
    })
    .ok();
    if let Some(handle) = &capture {
        log_audio_selection(handle.selection());
    }
    let mut capture_gain = config.audio.gain;

    let (background_tx, background_rx) = unbounded::<BackgroundResult>();
    let mut supervisor = WorkerSupervisor::new(idle_worker_config(&config)?);
    supervisor.when_loaded({
        let tx = background_tx.clone();
        move |loaded| {
            let _ = tx.send(BackgroundResult::InMemory(loaded));
        }
    });
    let worker_pid = supervisor.pid_tracker();
    let watchdog = supervisor.watchdog();
    let worker = Arc::new(Mutex::new(supervisor));
    let (control_tx, control_rx) = unbounded::<ControlRequest>();
    #[cfg(windows)]
    let _capture_token = if state_file == AppConfig::service_state_path() {
        Some(smalltalkai::capture::state::PublishedCaptureToken::new(
            &token,
        )?)
    } else {
        None
    };
    #[cfg(windows)]
    let shell_link = args
        .shell_window
        .map(|window| (window, token.clone(), control_tx.clone()));
    let settings_control = control_tx.clone();
    let settings_notices = overlay.clone();
    let server = ipc_server::spawn(token, control_tx)?;
    ServiceState::new(server.address.clone()).save_atomic(&state_file)?;
    #[cfg(windows)]
    if let Some((window, token, control)) = shell_link {
        let notices = overlay.clone();
        let _ = smalltalkai::reader::WARN.set(Box::new(move |text| {
            notices.notify_warning(text, Duration::from_secs(6));
        }));
        // The shell launches smalltalkai-ctl instead while there is no link.
        if let Err(error) = smalltalkai::capture::shell_link::spawn(window, token, control) {
            tracing::warn!(%error, "direct shell link unavailable");
        }
    }
    tracing::info!(address = %server.address, state_file = %state_file.display(), "capture service ready");
    smalltalkai::vr::follow(None, &config.vr);

    let mut events = EventBuffer::default();
    let mut downloads = Downloads::new({
        let tx = background_tx.clone();
        Arc::new(move |news| {
            let _ = tx.send(BackgroundResult::Download(news));
        })
    });
    events.push(ServiceEvent::simple("service_ready"));
    smalltalkai::common::settings_watch::spawn(AppConfig::config_path(), move || {
        let (reply, response) = bounded(1);
        let (_written, response_written) = bounded(1);
        let request = ipc_server::ControlRequest {
            command: ShellCommand::ReloadConfig,
            reply,
            response_written,
        };
        if settings_control.send(request).is_err() {
            return false;
        }
        let Ok(response) = response.recv() else {
            return false;
        };
        if !response.ok {
            settings_notices.notify_warning(
                format!("{}\n{}", tr("notice.settingsMistake"), response.message),
                Duration::from_secs(8),
            );
        }
        true
    });
    let mut next_tick = Instant::now();
    let mut active: Option<Recording> = None;
    let mut transcribing = HashSet::<u64>::new();
    let mut warming = HashSet::<u64>::new();
    let mut pending_model_tests = 0usize;
    let mut cleaning = HashSet::<u64>::new();
    let mut delivering = HashSet::<u64>::new();
    let mut last_delivery = LastDeliveryCache::default();
    let mut shutting_down = false;
    let mut subtitles = Listening::default();
    let mut in_memory = ModelsInMemory::new(
        cfg!(target_os = "linux").then(|| AppConfig::model_memory_path(&state_file)),
    );
    let mut preferred_detected_notice_sent = false;
    let mut device_recovery: Option<DeviceRecovery> = None;
    let mut watchdog_countdown: Option<u64> = None;

    let mut event_waiters = Vec::<EventWaiter>::new();

    while !shutting_down {
        event_waiters.retain(|waiter| !waiter.answered(&events));
        let stop_due = active
            .as_ref()
            .filter(|recording| !recording.stop_ready)
            .and_then(|recording| recording.stop_deadline)
            .map(|deadline| {
                crossbeam_channel::after(deadline.saturating_duration_since(Instant::now()))
            })
            .unwrap_or_else(crossbeam_channel::never);
        // Housekeeping runs only while there is something to look after. An idle service
        // sleeps until a command, an event, or a microphone change arrives.
        let busy = active.is_some()
            || device_recovery.is_some()
            || !transcribing.is_empty()
            || !warming.is_empty()
            || !cleaning.is_empty()
            || pending_model_tests > 0
            || nonzero_pid(&worker_pid).is_some();
        let timer = if busy {
            crossbeam_channel::at(next_tick)
        } else {
            preferred_detected_notice_sent = false;
            crossbeam_channel::never()
        };
        select! {
            recv(stop_due) -> _ => {
                if let GraceTick::Finish(session_id) = advance_stop_grace(&mut active, &frame_rx, Instant::now()) {
                    let _ = handle_control(ShellCommand::StopRecording { session_id }, ControlContext {
                        config: &mut config, worker: &worker, worker_pid: &worker_pid,
                        background_tx: &background_tx, downloads: &mut downloads, overlay: &overlay,
                        recording_active: &recording_active, capture: &mut capture,
                        capture_gain: &mut capture_gain, frame_tx: &frame_tx,
                        audio_event_tx: &audio_event_tx, cancel_generation: &cancel_generation,
                        events: &mut events, active: &mut active, transcribing: &mut transcribing,
                        warming: &mut warming, pending_model_tests: &mut pending_model_tests,
                        cleaning: &mut cleaning, delivering: &mut delivering,
                        last_delivery: &mut last_delivery,
                        shutting_down: &mut shutting_down,
                        subtitles: &mut subtitles,
                        in_memory: &mut in_memory,
                    });
                }
            },
            recv(frame_rx) -> message => if let (Some(recording), Ok(frame)) = (&mut active, message) {
                let warming = warming.contains(&recording.session_id);
                recording.capture_frame(&frame, &worker, &cancel_generation, warming, &overlay);
                if !recording.pending_limit_reached && recording.samples.len() == MAX_PENDING_SAMPLES {
                    recording.pending_limit_reached = true;
                    let notice = "notice.recordingBufferFull";
                    events.push(notice_event_for_session(NoticeLevel::Warning, notice, recording.session_id));
                    overlay.notify_warning(tr(notice), Duration::from_secs(5));
                    if !recording.preview {
                        recording.stop_deadline = Some(Instant::now());
                    }
                }
            },
            recv(audio_event_rx) -> message => if let Ok(audio_event) = message {
                match audio_event {
                    AudioEvent::StreamError { generation, error } => {
                        if audio_error_is_current(capture.as_ref().map(|handle| handle.generation()), generation) {
                            tracing::error!(%error, generation, "audio service stream failure");
                            capture = None;
                            device_recovery = Some(DeviceRecovery::new(Instant::now()));
                            overlay.notify_warning(tr("notice.microphoneDisconnected"), Duration::from_secs(3));
                            events.push(notice_event(NoticeLevel::Warning, "notice.microphoneDisconnected"));
                        } else {
                            tracing::debug!(%error, generation, "ignoring stale audio-stream error");
                        }
                    }
                    AudioEvent::DeviceTopologyChanged => {
                        tracing::debug!("audio endpoint topology changed");
                        subtitles.running().for_each(Subtitles::sound_changed);
                        if device_recovery.is_none() {
                            device_recovery = Some(DeviceRecovery::new(Instant::now()));
                        }
                    }
                }
            },
            recv(background_rx) -> message => if let Ok(result) = message {
                let mut reload_config = false;
                handle_background(result, &mut BackgroundContext {
                    reload_config: &mut reload_config,
                    downloads: &mut downloads,
                    overlay: &overlay,
                    events: &mut events,
                    log_transcripts: config.diagnostics.log_transcripts,
                    cleanup_config: &config.cleanup,
                    delivery_mode: config.output.delivery_mode,
                    background_tx: &background_tx,
                    active_recording: active.is_some(),
                    transcribing: &mut transcribing,
                    warming: &mut warming,
                    pending_model_tests: &mut pending_model_tests,
                    cleaning: &mut cleaning,
                    delivering: &mut delivering,
                    cancel_generation: &cancel_generation,
                    subtitles: &mut subtitles,
                    in_memory: &mut in_memory,
                });
                if reload_config {
                    match AppConfig::load() {
                        Ok(next) => {
                            config = next;
                            events.push(ServiceEvent::simple("configuration_reloaded"));
                        }
                        Err(error) => tracing::warn!(%error, "could not reload automatic selections"),
                    }
                }
            },
            recv(control_rx) -> message => if let Ok(request) = message {
                if let ShellCommand::PollEvents { after_seq, wait_ms } = request.command {
                    event_waiters.push(EventWaiter {
                        after_seq,
                        deadline: Instant::now() + Duration::from_millis(wait_ms.min(EventWaiter::LONGEST)),
                        reply: request.reply,
                    });
                    continue;
                }
                let response_written = request.response_written;
                let starts = matches!(
                    request.command,
                    ShellCommand::StartRecording { preview_language: None, .. }
                );
                let stops = matches!(request.command, ShellCommand::StopRecording { .. });
                let mut response = handle_control(request.command, ControlContext {
                    config: &mut config,
                    worker: &worker,
                    worker_pid: &worker_pid,
                    background_tx: &background_tx,
                    downloads: &mut downloads,
                    overlay: &overlay,
                    recording_active: &recording_active,
                    capture: &mut capture,
                    capture_gain: &mut capture_gain,
                    frame_tx: &frame_tx,
                    audio_event_tx: &audio_event_tx,
                    cancel_generation: &cancel_generation,
                    events: &mut events,
                    active: &mut active,
                    transcribing: &mut transcribing,
                    warming: &mut warming,
                    pending_model_tests: &mut pending_model_tests,
                    cleaning: &mut cleaning,
                    delivering: &mut delivering,
                    last_delivery: &mut last_delivery,
                    shutting_down: &mut shutting_down,
                    subtitles: &mut subtitles,
                    in_memory: &mut in_memory,
                });
                if starts || stops {
                    // A second stop is no news: the recording ended by itself before the keys did.
                    tell_refusal(stops, &overlay, &mut response);
                }
                let _ = request.reply.send(response);
                if shutting_down {
                    let _ = response_written.recv_timeout(Duration::from_secs(5));
                }
            },
            recv(timer) -> _ => {
                next_tick = Instant::now() + Duration::from_millis(250);
                show_watchdog_countdown(&watchdog, &overlay, &mut watchdog_countdown);
                if active.as_ref().is_some_and(|recording| {
                    recording.preview && recording.started.elapsed() >= Duration::from_secs(45)
                }) {
                    active = None;
                    recording_active.store(false, Ordering::Relaxed);
                }
                let finish_session = match advance_stop_grace(&mut active, &frame_rx, Instant::now()) {
                    GraceTick::Countdown(milliseconds) => {
                        overlay.notify_info(smalltalkai::localization::format(
                            "notice.recordingCountdownMs", &[("milliseconds", &milliseconds.to_string())]
                        ), None);
                        None
                    }
                    GraceTick::Finish(session_id) => Some(session_id),
                    GraceTick::None => None,
                };
                if let Some(session_id) = finish_session {
                    let _ = handle_control(ShellCommand::StopRecording { session_id }, ControlContext {
                        config: &mut config, worker: &worker, worker_pid: &worker_pid,
                        background_tx: &background_tx, downloads: &mut downloads, overlay: &overlay,
                        recording_active: &recording_active, capture: &mut capture,
                        capture_gain: &mut capture_gain, frame_tx: &frame_tx,
                        audio_event_tx: &audio_event_tx, cancel_generation: &cancel_generation,
                        events: &mut events, active: &mut active, transcribing: &mut transcribing,
                        warming: &mut warming, pending_model_tests: &mut pending_model_tests, cleaning: &mut cleaning, delivering: &mut delivering,
                        last_delivery: &mut last_delivery,
                        shutting_down: &mut shutting_down,
                        subtitles: &mut subtitles,
                        in_memory: &mut in_memory,
                    });
                }
                if active.is_none() {
                    preferred_detected_notice_sent = false;
                }
                if device_recovery.as_ref().is_some_and(|retry| Instant::now() >= retry.next_attempt) {
                    let now = Instant::now();
                    let recovered = if active.is_some() {
                        if config.audio.preferred_device_id.trim().is_empty() {
                            true
                        } else {
                            audio::resolve_input_device(&config.audio.preferred_device_id).is_ok_and(|desired| {
                                let preferred_ready = !desired.using_default_fallback;
                                if preferred_ready && !preferred_detected_notice_sent {
                                    preferred_detected_notice_sent = true;
                                    overlay.notify_info(
                                        tr("notice.microphoneReturn"),
                                        Some(Duration::from_secs(4)),
                                    );
                                    events.push(notice_event(
                                        NoticeLevel::Info,
                                        "notice.microphoneReturn",
                                    ));
                                }
                                preferred_ready
                            })
                        }
                    } else {
                        match refresh_audio_capture(
                            &config,
                            &mut capture,
                            &mut capture_gain,
                            &frame_tx,
                            &audio_event_tx,
                            &overlay,
                            &recording_active,
                        ) {
                            Ok(preferred_restored) => {
                                if preferred_restored {
                                    overlay.notify_info(
                                        tr("notice.microphoneReady"),
                                        Some(Duration::from_secs(3)),
                                    );
                                    events.push(notice_event(
                                        NoticeLevel::Info,
                                        "notice.microphoneReady",
                                    ));
                                } else if capture.as_ref().is_some_and(|handle| {
                                    handle.selection().using_default_fallback
                                }) && device_recovery
                                    .as_ref()
                                    .is_some_and(|recovery| !recovery.fallback_notice_sent)
                                {
                                    if let Some(recovery) = device_recovery.as_mut() {
                                        recovery.fallback_notice_sent = true;
                                    }
                                    overlay.notify_warning(
                                        tr("notice.microphoneFallback"),
                                        Duration::from_secs(4),
                                    );
                                    events.push(notice_event(
                                        NoticeLevel::Warning,
                                        "notice.microphoneFallback",
                                    ));
                                }
                                config.audio.preferred_device_id.trim().is_empty()
                                    || capture.as_ref().is_some_and(|handle| !handle.selection().using_default_fallback)
                            }
                            Err(error) => {
                                tracing::debug!(%error, "microphone not ready after endpoint change");
                                false
                            }
                        }
                    };
                    if recovered {
                        device_recovery = None;
                    } else if !device_recovery.as_mut().is_some_and(|retry| retry.retry(now)) {
                        tracing::debug!("preferred microphone did not become ready during bounded endpoint-change retries");
                        device_recovery = None;
                    }
                }
                // Check the actual busy state in the capture event loop. A
                // delayed background snapshot could otherwise unload a worker
                // after a new recording or model test has already started.
                let busy = active.is_some() || !transcribing.is_empty() || !warming.is_empty() || !cleaning.is_empty() || pending_model_tests > 0;
                if nonzero_pid(&worker_pid).is_some() {
                    if let Ok(mut supervisor) = worker.try_lock() {
                        let language = supervisor.speech_language().to_owned();
                        match supervisor.shutdown_if_idle(busy) {
                            Ok(true) => {
                                overlay.notify_info(speech_lifecycle_notice("unloaded", &language), Some(Duration::from_secs(2)));
                                events.push(notice_event(NoticeLevel::Info, "notice.modelUnloaded"));
                            }
                            Ok(false) => {}
                            Err(error) => tracing::warn!(%error, "worker shutdown failed"),
                        }
                    }
                }
            }
        }
    }

    if let Some(recording) = active.take() {
        tracing::warn!(
            session_id = recording.session_id,
            "recording cancelled: capture service shutting down"
        );
    }
    overlay.hide();
    drop(subtitles);
    if let Err(error) = shutdown_shared(
        Arc::clone(&worker),
        Arc::clone(&worker_pid),
        Duration::from_millis(config.speech.worker_shutdown_grace_ms),
    ) {
        tracing::error!(%error, "inference-worker shutdown failed while capture service was stopping");
    }
    if state_file.exists() {
        fs::remove_file(&state_file).ok();
    }
    tracing::info!(pid = std::process::id(), "capture service stopped");
    Ok(())
}

#[cfg(test)]
mod tests;
