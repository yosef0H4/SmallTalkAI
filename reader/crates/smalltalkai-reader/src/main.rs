mod activity;
mod audio_http;
mod chunk_stream;
mod clipboard;
mod daemon;
mod lease_timer;
mod live_talk;
mod media_routing;
mod model_events;
mod ocr_worker;
#[cfg(target_os = "linux")]
mod pinned;
mod playback;
#[cfg(target_os = "linux")]
mod portal_identity;
#[cfg(target_os = "linux")]
mod portal_input;
mod privacy;
mod read_along;
mod read_along_capture;
mod read_along_session;
mod reading_hint;
mod region;
#[cfg(target_os = "linux")]
mod region_capture;
mod repeat;
mod request_lifetime;
mod say;
mod selection;
#[cfg(target_os = "linux")]
mod selection_watch;
mod server;
mod shortcuts;
mod speaking;
mod tray;
#[cfg(target_os = "linux")]
mod wayland_input;
mod workers;
#[cfg(target_os = "linux")]
mod x11_input;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use clipboard::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use daemon::*;
use ocr_worker::*;
use playback::*;
use read_along_session::*;
#[cfg(any(unix, windows))]
use reader_core::config::data_dir;
#[cfg(target_os = "linux")]
use reader_core::config::SelectionCopyShortcut;
use reader_core::config::{config_path, AppConfig, ConfigStore, PlaybackSettings, SpeechProvider};
use reader_core::generation::{GenerationGate, WorkerIncarnation};
use reader_core::processing::ProcessingMode;
use reader_core::text::{chunk_progress, plan_speech, SpeechUnit, MAX_TEXT_BYTES};
use reader_core::wire::{
    read_json_frame, read_worker_frame, write_json_frame, WorkerEvent, WorkerFrame, WorkerRequest,
};
use region::*;
use selection::*;
use serde::{Deserialize, Serialize};
use server::*;
use shortcuts::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tray::*;
use uuid::Uuid;
use workers::*;

#[derive(Parser)]
#[command(
    name = "smalltalkai-reader",
    about = "SmallTalkAI Reader desktop controller"
)]
struct Args {
    #[command(subcommand)]
    command: Mode,
    #[arg(long, global = true)]
    config: Option<PathBuf>,
}
#[derive(Subcommand)]
enum Mode {
    Daemon {
        #[arg(long)]
        foreground: bool,
        #[arg(long)]
        no_desktop: bool,
    },
    Server,
    #[command(hide = true)]
    Media,
    ListOutputDevices,
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    FocusedApp,
    #[cfg(windows)]
    #[command(hide = true)]
    CaptureFrame {
        request: String,
        path: PathBuf,
    },
    #[cfg(windows)]
    #[command(hide = true)]
    CaptureWindow {
        hwnd: isize,
        process_id: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        path: PathBuf,
    },
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum MediaRequest {
    Render {
        input: String,
        output: String,
        processing_mode: Option<ProcessingMode>,
    },
    Play {
        input: String,
        processing_mode: Option<ProcessingMode>,
    },
    Ocr {
        path: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum LocalRequest {
    ReadStart {
        id: String,
        source: String,
        processing_mode: Option<ProcessingMode>,
    },
    ReadChunk {
        id: String,
        text: String,
    },
    ReadFinish {
        id: String,
    },
    ReadImage {
        path: String,
    },
    PreviewVoice {
        binding: Box<reader_core::routing::Binding>,
        language: String,
        text: String,
        session_id: Option<u64>,
    },
    PreviewVoiceLevel {
        session_id: u64,
    },
    RenderFile {
        input: String,
        output: String,
        processing_mode: Option<ProcessingMode>,
    },
    OcrFile {
        path: String,
    },
    /// What was typed into the box, to be said after what is waiting.
    Say {
        text: String,
        /// Keeps its sound, so it is heard at once the next time.
        #[serde(default)]
        keep: bool,
    },
    /// Loads the voice and keeps it while the program `window` runs.
    SayPrepare {
        window: u32,
    },
    /// Makes the sound of these sentences without playing them.
    SayMake {
        texts: Vec<String>,
    },
    /// Loads the voice of live talking and keeps it while the program `window` runs.
    LiveTalkStart {
        window: u32,
    },
    /// A piece of what the user is saying right now.
    LiveTalk {
        text: String,
    },
    LiveTalkStop,
    /// Only what the box shows. `watched` is whether the box is in front.
    SayStatus {
        watched: bool,
    },
    Action {
        action: String,
    },
    #[cfg(target_os = "linux")]
    Input {
        id: String,
        action: portal_input::Action,
    },
    #[cfg(target_os = "linux")]
    CancelInput {
        id: String,
    },
    /// `tooltip` is set by the app: whether its tooltip goes on asking.
    Status {
        #[serde(default)]
        tooltip: Option<bool>,
    },
    Shutdown,
}
#[derive(Debug, Serialize, Deserialize)]
struct LocalReply {
    ok: bool,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<serde_json::Value>,
}
impl LocalReply {
    fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            state: None,
        }
    }
    fn state(value: serde_json::Value) -> Self {
        Self {
            ok: true,
            message: "controller ready".into(),
            state: Some(value),
        }
    }
    fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            state: None,
        }
    }
}
#[derive(Debug)]
struct Draft {
    processing_mode: Option<ProcessingMode>,
    source: String,
    text: String,
    created: Instant,
    generation: u64,
    repeat_revision: u64,
}
#[derive(Debug, Clone)]
struct Session {
    job_id: String,
    generation: u64,
    source: String,
    units: Vec<SpeechUnit>,
    preparation: Arc<chunk_stream::Progress>,
    /// Where the sound of this text is kept, when it is said often.
    kept: Option<reader_core::phrases::Phrase>,
}

#[derive(Clone)]
struct App {
    inner: Arc<AppInner>,
}
struct IdleLeaseOnDrop<'a>(&'a App);
impl Drop for IdleLeaseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.schedule_idle_lease_if_current();
    }
}
struct ClipboardSuppressionGuard<'a>(&'a App);
impl Drop for ClipboardSuppressionGuard<'_> {
    fn drop(&mut self) {
        self.0.rebaseline_clipboard();
        self.0
            .inner
            .clipboard_suppression
            .fetch_sub(1, Ordering::AcqRel);
    }
}
struct ApiServer {
    stop: Arc<AtomicBool>,
    dispatch: std::thread::JoinHandle<()>,
}

struct AppInner {
    store: ConfigStore,
    model_events: model_events::ModelEvents,
    route_language: Mutex<Option<String>>,
    activity: Mutex<activity::Activity>,
    ocr_activity: Mutex<activity::Activity>,
    speculative_epoch: AtomicU64,
    copy_epoch: AtomicU64,
    region_gate: Mutex<()>,
    generation: GenerationGate,
    drafts: Mutex<HashMap<String, Draft>>,
    draft_timer: lease_timer::LeaseTimer,
    session: Mutex<Option<Session>>,
    audio: Arc<AudioOutput>,
    talker: std::sync::OnceLock<Arc<say::Talker>>,
    live_talker: std::sync::OnceLock<Arc<live_talk::LiveTalker>>,
    /// When the typing box last said it is in front.
    say_watched: Mutex<Option<Instant>>,
    tts: Arc<WorkerSupervisor>,
    media_bridge: Mutex<Option<MediaBridge>>,
    warmups: Mutex<HashMap<String, (String, Instant)>>,
    server_jobs: Mutex<HashMap<String, Arc<ServerJob>>>,
    server_job_gate: Mutex<()>,
    active_server_job: Mutex<Option<String>>,
    server_job_generation: AtomicU64,
    server_unload_epoch: AtomicU64,
    server_idle_epoch: AtomicU64,
    server_idle_timer: lease_timer::LeaseTimer,
    capture_kill: Mutex<Option<ChildKill>>,
    intent_gate: Mutex<()>,
    idle_deadline: Mutex<Option<Instant>>,
    idle_lease_epoch: AtomicU64,
    idle_timer: lease_timer::LeaseTimer,
    pause_timer: lease_timer::LeaseTimer,
    ocr_timer: lease_timer::LeaseTimer,
    capture_epoch: AtomicU64,
    ocr_prewarm_epoch: AtomicU64,
    #[cfg(target_os = "linux")]
    clipboard_owner: Mutex<Option<(ChildKill, Child)>>,
    clipboard_listening: AtomicBool,
    clipboard_listener_epoch: AtomicU64,
    #[cfg(windows)]
    clipboard_listener_thread: Mutex<u32>,
    clipboard_baseline: Mutex<Option<u64>>,
    clipboard_change_gate: Mutex<()>,
    clipboard_change_running: AtomicBool,
    clipboard_change_pending: AtomicBool,
    clipboard_suppression: AtomicUsize,
    clipboard_read_generation: AtomicU64,
    #[cfg(target_os = "linux")]
    clipboard_watch_kill: Mutex<Option<ChildKill>>,
    #[cfg(target_os = "linux")]
    tray_handle: Mutex<Option<ksni::blocking::Handle<Tray>>>,
    pause_lifecycle_gate: Mutex<()>,
    pause_lease_epoch: AtomicU64,
    paused_restart_generation: AtomicU64,
    ocr_kill: Mutex<Option<(ChildKill, bool)>>,
    ocr_worker: Mutex<Option<OcrWorker>>,
    ocr_residency: RwLock<Option<reader_core::residency::Estimate>>,
    ocr_epoch: AtomicU64,
    ocr_gate: Mutex<()>,
    shutdown: AtomicBool,
    server: Mutex<Option<ApiServer>>,
    /// When the app last asked what to show in its tooltip.
    tooltip_asked: Mutex<Option<Instant>>,
    /// The app is being told that there is something to show.
    tooltip_calling: AtomicBool,
    desktop_enabled: AtomicBool,
    notice: Mutex<ControllerNotice>,
    read_pending: AtomicBool,
    read_along_active: AtomicBool,
    read_along: Mutex<Option<ReadAlongRun>>,
    repeat_action: Mutex<repeat::RepeatActionState>,
}

struct MediaBridge {
    child: Child,
    requests: Sender<MediaBridgeRequest>,
    #[cfg(windows)]
    job: reader_core::windows_job::Job,
}

struct MediaBridgeRequest {
    value: serde_json::Value,
    reply: Sender<Result<serde_json::Value, String>>,
}

impl Drop for MediaBridge {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            #[cfg(windows)]
            self.job.terminate();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
struct ControllerNotice {
    text: String,
    preview: Option<String>,
    revision: u64,
    expires: Option<Instant>,
}

impl App {
    fn begin_repeat_action(&self, kind: &str) -> u64 {
        self.inner
            .repeat_action
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .begin(kind, unix_epoch_ms())
    }

    fn complete_repeat_action(&self, revision: u64, payload: repeat::RepeatPayload) {
        self.inner
            .repeat_action
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .complete(revision, payload);
    }

    #[cfg(target_os = "linux")]
    fn refresh_tray(&self) {
        if let Some(handle) = self
            .inner
            .tray_handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            let _ = handle.update(|_| {});
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn refresh_tray(&self) {}

    fn new(store: ConfigStore) -> Self {
        let events = model_events::ModelEvents::default();
        Self {
            inner: Arc::new(AppInner {
                store,
                model_events: events.clone(),
                route_language: Mutex::new(None),
                activity: Mutex::new(activity::Activity::default()),
                ocr_activity: Mutex::new(activity::Activity::default()),
                speculative_epoch: AtomicU64::new(0),
                copy_epoch: AtomicU64::new(0),
                region_gate: Mutex::new(()),
                generation: GenerationGate::default(),
                drafts: Mutex::new(HashMap::new()),
                draft_timer: lease_timer::LeaseTimer::default(),
                session: Mutex::new(None),
                audio: Arc::new(AudioOutput::new()),
                talker: Default::default(),
                live_talker: Default::default(),
                say_watched: Mutex::new(None),
                tts: Arc::new(WorkerSupervisor::new(events.clone())),
                media_bridge: Mutex::new(None),
                warmups: Mutex::new(HashMap::new()),
                server_jobs: Mutex::new(HashMap::new()),
                server_job_gate: Mutex::new(()),
                active_server_job: Mutex::new(None),
                server_job_generation: AtomicU64::new(0),
                server_unload_epoch: AtomicU64::new(0),
                server_idle_epoch: AtomicU64::new(0),
                server_idle_timer: lease_timer::LeaseTimer::default(),
                capture_kill: Mutex::new(None),
                intent_gate: Mutex::new(()),
                idle_deadline: Mutex::new(None),
                idle_lease_epoch: AtomicU64::new(0),
                idle_timer: lease_timer::LeaseTimer::default(),
                pause_timer: lease_timer::LeaseTimer::default(),
                ocr_timer: lease_timer::LeaseTimer::default(),
                capture_epoch: AtomicU64::new(0),
                ocr_prewarm_epoch: AtomicU64::new(0),
                #[cfg(target_os = "linux")]
                clipboard_owner: Mutex::new(None),
                clipboard_listening: AtomicBool::new(false),
                clipboard_listener_epoch: AtomicU64::new(0),
                #[cfg(windows)]
                clipboard_listener_thread: Mutex::new(0),
                clipboard_baseline: Mutex::new(None),
                clipboard_change_gate: Mutex::new(()),
                clipboard_change_running: AtomicBool::new(false),
                clipboard_change_pending: AtomicBool::new(false),
                clipboard_suppression: AtomicUsize::new(0),
                clipboard_read_generation: AtomicU64::new(0),
                #[cfg(target_os = "linux")]
                clipboard_watch_kill: Mutex::new(None),
                #[cfg(target_os = "linux")]
                tray_handle: Mutex::new(None),
                pause_lifecycle_gate: Mutex::new(()),
                pause_lease_epoch: AtomicU64::new(0),
                paused_restart_generation: AtomicU64::new(0),
                ocr_kill: Mutex::new(None),
                ocr_worker: Mutex::new(None),
                ocr_residency: RwLock::new(None),
                ocr_epoch: AtomicU64::new(0),
                ocr_gate: Mutex::new(()),
                shutdown: AtomicBool::new(false),
                server: Mutex::new(None),
                tooltip_asked: Mutex::new(None),
                tooltip_calling: AtomicBool::new(false),
                desktop_enabled: AtomicBool::new(true),
                notice: Mutex::new(ControllerNotice {
                    text: String::new(),
                    preview: None,
                    revision: 0,
                    expires: None,
                }),
                read_pending: AtomicBool::new(false),
                read_along_active: AtomicBool::new(false),
                read_along: Mutex::new(None),
                repeat_action: Mutex::new(repeat::RepeatActionState::default()),
            }),
        }
    }
    fn set_notice(&self, text: String, duration: Duration) {
        self.set_notice_with_preview(text, duration, None);
    }
    fn set_notice_with_preview(&self, text: String, duration: Duration, preview: Option<String>) {
        let mut notice = self
            .inner
            .notice
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        notice.revision = notice.revision.wrapping_add(1).max(1);
        notice.text = text;
        notice.preview = preview;
        notice.expires = if duration.is_zero() {
            None
        } else {
            Some(Instant::now() + duration)
        };
    }
    fn suppress_clipboard_watcher(&self) -> ClipboardSuppressionGuard<'_> {
        self.inner
            .clipboard_suppression
            .fetch_add(1, Ordering::AcqRel);
        ClipboardSuppressionGuard(self)
    }
    fn clear_idle_lease(&self) {
        self.inner.idle_lease_epoch.fetch_add(1, Ordering::AcqRel);
        self.inner.idle_timer.cancel();
        *self
            .inner
            .idle_deadline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
    fn idle_worker_incarnation(&self) -> Option<String> {
        if self.inner.read_pending.load(Ordering::Acquire)
            || self
                .inner
                .session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some()
            || !self
                .inner
                .drafts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
            || !audio_is_idle(&self.inner.audio)
            || self
                .inner
                .capture_kill
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some()
        {
            return None;
        }
        #[cfg(target_os = "linux")]
        if self
            .inner
            .clipboard_owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        {
            return None;
        }
        self.inner.tts.idle_incarnation()
    }
    fn report_intent_failure(
        &self,
        generation: u64,
        label: &str,
        error: &anyhow::Error,
        keep_pending: bool,
    ) {
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.inner.generation.accepts(generation) {
            return;
        }
        let read_along_failed = label.starts_with("Read-along");
        if read_along_failed {
            self.inner.read_along_active.store(false, Ordering::Release);
        }
        self.clear_idle_lease();
        if !keep_pending {
            self.inner.read_pending.store(false, Ordering::Release);
        }
        {
            let mut activity = self.inner.activity.lock().unwrap();
            activity.set(generation, "error");
            activity.recover_read_along = read_along_failed;
        }
        tracing::warn!(%error, label, "reader request failed");
        let gpu_unavailable = error
            .chain()
            .any(|cause| cause.to_string().contains("gpu_unavailable"));
        let detail = error.to_string();
        let detail: String = detail.chars().take(320).collect();
        let hint = if read_along_failed {
            " Resume or Retry last action retries the saved area."
        } else {
            ""
        };
        let notice = if gpu_unavailable {
            "notice.gpuUnavailable".into()
        } else {
            format!("{label}: {detail}{hint}")
        };
        self.set_notice(notice, Duration::from_secs(6));
        drop(intent);
        self.show_hud();
        if !keep_pending {
            self.schedule_idle_lease_if_current();
        }
    }
    fn show_read_phase(&self, generation: u64, phase: &'static str) {
        self.inner.activity.lock().unwrap().set(generation, phase);
        self.show_hud();
    }

    /// The app draws the only tooltip. It is told once, and then asks for the status by itself.
    fn show_hud(&self) {
        if !self.inner.desktop_enabled.load(Ordering::Relaxed) {
            return;
        }
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let asked = *self
            .inner
            .tooltip_asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if asked.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            || self.inner.tooltip_calling.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || {
            if let Ok(exe) = sibling("smalltalkai-ctl") {
                let mut command = Command::new(exe);
                #[cfg(windows)]
                std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
                let _ = command
                    .arg("show-reading")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            inner.tooltip_calling.store(false, Ordering::Release);
        });
    }
    fn begin_read_intent(&self) -> Result<u64> {
        self.begin_read_intent_with_pending(false)
    }
    fn begin_read_intent_with_pending(&self, pending: bool) -> Result<u64> {
        self.begin_read_intent_if_generation(pending, None)
    }
    fn begin_read_intent_if_generation(&self, pending: bool, expected: Option<u64>) -> Result<u64> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.pause_lease_epoch.fetch_add(1, Ordering::AcqRel);
        self.inner.pause_timer.cancel();
        self.inner
            .paused_restart_generation
            .store(0, Ordering::Release);
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if expected.is_some_and(|generation| !self.inner.generation.accepts(generation)) {
            bail!("clipboard change was superseded by a newer read");
        }
        let route_config = self.inner.store.load()?;
        let follows = route_config.speech.selection.mode
            == reader_core::routing::SelectionMode::FollowKeyboard
            || route_config.ocr.selection.mode
                == reader_core::routing::SelectionMode::FollowKeyboard;
        *self.inner.route_language.lock().unwrap() = if follows {
            query_keyboard_language().ok()
        } else {
            None
        };
        if let Some(mut run) = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            run.controller.cancel();
        }
        let generation = self.inner.generation.advance();
        self.inner.draft_timer.cancel();
        self.inner.activity.lock().unwrap().begin(generation);
        self.clear_idle_lease();
        self.inner.read_pending.store(pending, Ordering::Release);
        self.set_notice(String::new(), Duration::ZERO);
        self.inner.audio.stop(generation);
        self.inner.audio.reset_cursor();
        let previous_session = self
            .inner
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let cancel_result = self.inner.tts.cancel_job(
            previous_session
                .as_ref()
                .map(|session| session.job_id.as_str()),
            previous_session
                .as_ref()
                .map(|session| session.generation)
                .unwrap_or(generation.saturating_sub(1)),
            previous_session.is_none()
                || self
                    .inner
                    .store
                    .load()
                    .map(|config| {
                        matches!(
                            config.speech.provider,
                            SpeechProvider::OpenAiCompatible { .. }
                        )
                    })
                    .unwrap_or(false),
        );
        let needs_reap = match cancel_result {
            Ok(needs_reap) => needs_reap,
            Err(error) => {
                tracing::warn!(%error,"could not cancel active speech worker on new read intent");
                false
            }
        };
        drop(intent);
        if needs_reap {
            tracing::debug!(generation, "reaping terminated speech worker");
        }
        if let Err(error) = self.kill_capture() {
            tracing::warn!(%error,"could not stop prior screen capture on new read intent");
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = self.kill_clipboard_owner() {
            tracing::warn!(%error,"could not stop prior clipboard transaction on new read intent");
        }
        if let Err(error) = self.kill_ocr(false) {
            tracing::warn!(%error,"could not stop prior OCR on new read intent");
        }
        *self
            .inner
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.inner
            .drafts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        drop(lifecycle);
        if needs_reap {
            let inner = Arc::clone(&self.inner);
            std::thread::spawn(move || {
                if inner.tts.reap_retiring() {
                    App { inner }.show_hud();
                }
            });
        } else if !pending {
            self.schedule_idle_lease_if_current();
        }
        Ok(generation)
    }
    fn action(&self, action: &str) -> Result<String> {
        match action {
            "read-selection" => self.action_read_selection(),
            "copy-region" => self.action_copy_region(),
            "read-region" => self.action_read_region(),
            "read-along" => self.action_read_along(),
            "read-along-next" => self.action_read_along_next(),
            "read-along-stop" => self.action_stop_read_along(),
            "repeat" => self.action_repeat(),
            "toggle-clipboard-listening" => self.action_toggle_clipboard_listening(),
            "clipboard-changed" => {
                self.request_clipboard_scan();
                Ok("Clipboard change noticed".into())
            }
            "prepare" => self.action_prepare(),
            "say-stop" => self.say_stop(),
            "pause" => self.action_pause(),
            "resume" => self.action_resume(),
            // "Stop everything" also means the typing box.
            "stop" => self.say_stop().and_then(|_| self.action_stop()),
            "unload" => self.action_unload(),
            "refresh_idle_lease" => self.action_refresh_idle_lease(),
            "server_start" => self.action_server_start(),
            "server_stop" => self.action_server_stop(),
            "replay" | "next" | "previous" => self.action_navigate(action),
            _ => bail!("unsupported controller action '{action}'"),
        }
    }
    fn action_repeat(&self) -> Result<String> {
        let (_kind, payload) = self
            .inner
            .repeat_action
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .repeat(unix_epoch_ms())?;
        match payload {
            repeat::RepeatPayload::Unavailable { reason } => {
                bail!("the latest reader action cannot be repeated: {reason}")
            }
            repeat::RepeatPayload::Text { source, text } => {
                let generation = self.begin_read_intent_with_pending(true)?;
                self.show_hud();
                self.start_text_at(source, text, generation)
            }
            repeat::RepeatPayload::Region { action, target } => {
                if action == repeat::RegionAction::Copy {
                    let language = self.inner.store.load().ok().and_then(|config| {
                        (config.ocr.selection.mode
                            == reader_core::routing::SelectionMode::FollowKeyboard)
                            .then(|| query_keyboard_language().ok())
                            .flatten()
                    });
                    let epoch = self.inner.copy_epoch.fetch_add(1, Ordering::AcqRel) + 1;
                    let app = self.clone();
                    std::thread::spawn(move || {
                        if let Err(error) = copy_region_with_target(&app, epoch, language, target) {
                            if app.inner.copy_epoch.load(Ordering::Acquire) == epoch {
                                tracing::warn!(%error, "repeated OCR copy failed");
                                let notice = if format!("{error:#}").contains("gpu_unavailable") {
                                    "notice.gpuUnavailable"
                                } else {
                                    "reader.ocr_failed"
                                };
                                app.set_notice(notice.into(), Duration::from_secs(5));
                                app.show_hud();
                            }
                        }
                    });
                    Ok("Repeated OCR copy started".into())
                } else {
                    let generation = self.begin_read_intent_with_pending(true)?;
                    self.show_hud();
                    let app = self.clone();
                    std::thread::spawn(move || {
                        let current = || {
                            app.inner.generation.accepts(generation)
                                && !app.inner.shutdown.load(Ordering::Acquire)
                        };
                        let result = (|| -> Result<()> {
                            let image = target.capture(&current)?;
                            let _image_cleanup = privacy::TemporaryFile(image.clone());
                            anyhow::ensure!(current(), "screen capture was canceled");
                            app.read_image_at(
                                image.to_str().context("invalid captured image path")?,
                                generation,
                            )?;
                            Ok(())
                        })();
                        if let Err(error) = result {
                            app.report_intent_failure(
                                generation,
                                "Screen read repeat failed",
                                &error,
                                false,
                            );
                        }
                    });
                    Ok("Repeated screen-region read started".into())
                }
            }
            repeat::RepeatPayload::ReadAlong { target } => self.start_read_along(Some(target)),
        }
    }
    #[cfg(any(target_os = "linux", windows))]
    fn action_copy_region(&self) -> Result<String> {
        let repeat_revision = self.begin_repeat_action("copy-region");
        let config = self.inner.store.load()?;
        let language =
            if config.ocr.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard {
                query_keyboard_language().ok()
            } else {
                None
            };
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let epoch = self.inner.copy_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let app = self.clone();
        std::thread::spawn(move || {
            if let Err(error) =
                copy_region_inner(&app, epoch, language, None, Some(repeat_revision))
            {
                if app.inner.copy_epoch.load(Ordering::Acquire) == epoch {
                    tracing::warn!(%error, "OCR copy failed");
                    let notice = if format!("{error:#}").contains("gpu_unavailable") {
                        "notice.gpuUnavailable"
                    } else {
                        "reader.ocr_failed"
                    };
                    app.set_notice(notice.into(), Duration::from_secs(5));
                    app.show_hud();
                }
            }
        });
        drop(intent);
        Ok("OCR capture started".into())
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    fn action_copy_region(&self) -> Result<String> {
        bail!("screen-region capture is not available on this platform")
    }
    fn action_read_selection(&self) -> Result<String> {
        let generation = self.begin_read_intent_with_pending(true)?;
        self.show_hud();
        let app = self.clone();
        std::thread::spawn(move || {
            if app.inner.generation.accepts(generation) {
                if let Err(error) = read_selection_hotkey_at(&app, generation) {
                    tracing::warn!(%error, "selection copy failed");
                }
            }
        });
        Ok("Selection copy started".into())
    }
    fn action_read_region(&self) -> Result<String> {
        let generation = self.begin_read_intent_with_pending(true)?;
        #[cfg(not(windows))]
        self.show_hud();
        let app = self.clone();
        std::thread::spawn(move || {
            if app.inner.generation.accepts(generation) {
                if let Err(error) = read_region_hotkey_at(&app, generation) {
                    tracing::warn!(%error, "screen-region capture failed");
                }
            }
        });
        Ok("Screen-region selector opened".into())
    }
    fn action_prepare(&self) -> Result<String> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.clear_idle_lease();
        drop(intent);
        drop(lifecycle);
        let _lease = IdleLeaseOnDrop(self);
        let saved = self.inner.store.load()?;
        let language =
            if saved.speech.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard {
                query_keyboard_language().ok()
            } else {
                None
            };
        let config = reading_hint::prewarm(&saved, language.as_deref())?;
        self.show_hud();
        self.inner.tts.prepare(&config)?;
        Ok("Preparing local voice and capture".into())
    }
    fn action_pause(&self) -> Result<String> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = self
            .inner
            .session
            .lock()
            .unwrap()
            .as_ref()
            .map(|session| session.generation)
            .context("nothing is being read")?;
        self.inner.audio.pause(true, generation);
        {
            let mut activity = self.inner.activity.lock().unwrap();
            if activity.generation == generation && activity.phase != "paused" {
                activity.before_pause = activity.phase;
                activity.set(generation, "paused");
            }
        }
        let lease = self.inner.pause_lease_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.schedule_paused_release(generation, lease);
        drop(lifecycle);
        Ok("Reading paused".into())
    }
    fn action_resume(&self) -> Result<String> {
        if self.failed_read_along_area_is_saved() {
            return self.action_repeat();
        }

        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.pause_lease_epoch.fetch_add(1, Ordering::AcqRel);
        self.inner.pause_timer.cancel();
        let generation = self.inner.generation.current();
        self.inner.audio.pause(false, generation);
        {
            let mut activity = self.inner.activity.lock().unwrap();
            let resumed = activity.before_pause;
            activity.set(generation, resumed);
        }
        let streaming = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|run| {
                run.active_stream
                    .as_ref()
                    .is_some_and(|stream| stream.load(Ordering::Acquire) == generation)
            });
        if self
            .inner
            .paused_restart_generation
            .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            && !streaming
        {
            let session = self
                .inner
                .session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .context("paused reading session expired")?;
            let config = self.inner.store.load()?.routed(
                reader_core::routing::Feature::Tts,
                self.inner.route_language.lock().unwrap().as_deref(),
            )?;
            let sentence = self.inner.audio.cursor().0;
            let app = self.clone();
            drop(lifecycle);
            std::thread::spawn(move || app.run_session(config, session, sentence));
        } else {
            drop(lifecycle);
        }
        let retry = {
            let mut state = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state
                .as_mut()
                .is_some_and(|run| run.controller.retry_failed(run.controller.generation()))
        };
        if retry {
            self.set_notice(String::new(), Duration::ZERO);
            self.action_read_along_next()?;
        }
        Ok("Reading resumed".into())
    }
    fn action_stop(&self) -> Result<String> {
        self.inner.read_along_active.store(false, Ordering::Release);
        {
            let _intent = self
                .inner
                .intent_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.inner.copy_epoch.fetch_add(1, Ordering::AcqRel);
            self.inner.speculative_epoch.fetch_add(1, Ordering::AcqRel);
            self.inner.capture_epoch.fetch_add(1, Ordering::AcqRel);
            let mut worker = self
                .inner
                .ocr_kill
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((identity, true)) = worker.as_ref() {
                match identity.terminate("OCR copy worker") {
                    Ok(()) => *worker = None,
                    Err(error) => tracing::warn!(%error, "could not stop OCR copy worker"),
                }
            }
        }
        self.begin_read_intent()?;
        self.unload_server_workers()?;
        Ok("Reading stopped".into())
    }
    fn action_unload(&self) -> Result<String> {
        self.action_stop()?;
        self.say_unload()?;
        self.clear_idle_lease();
        self.inner.tts.shutdown()?;
        self.unload_server_workers()?;
        self.unload_ocr_worker()?;
        write_device_report("Stopped · manually unloaded", false);
        self.show_hud();
        Ok("All reading models released".into())
    }
    fn action_refresh_idle_lease(&self) -> Result<String> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.clear_idle_lease();
        drop(intent);
        drop(lifecycle);
        self.schedule_idle_lease_if_current();
        Ok("Voice inactivity timeout applied".into())
    }
    fn action_server_start(&self) -> Result<String> {
        self.start_server()?;
        Ok("Authenticated OpenAI-compatible server started".into())
    }
    fn action_server_stop(&self) -> Result<String> {
        self.stop_server_workers()?;
        Ok("Headless server stopped".into())
    }
    fn action_navigate(&self, action: &str) -> Result<String> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.pause_lease_epoch.fetch_add(1, Ordering::AcqRel);
        self.inner.pause_timer.cancel();
        self.inner
            .paused_restart_generation
            .store(0, Ordering::Release);
        let session = self
            .inner
            .session
            .lock()
            .unwrap()
            .clone()
            .context("there is no reading session")?;
        let (current, _) = self.inner.audio.cursor();
        let max = session
            .units
            .iter()
            .map(|unit| unit.sentence_index)
            .max()
            .unwrap_or(0);
        let sentence = match action {
            "replay" => current,
            "next" => current.saturating_add(1).min(max),
            _ => current.saturating_sub(1),
        };
        let config = self.inner.store.load()?.routed(
            reader_core::routing::Feature::Tts,
            self.inner.route_language.lock().unwrap().as_deref(),
        )?;
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = self.inner.generation.advance();
        drop(intent);
        self.inner.audio.replace(generation);
        self.inner.tts.kill_current()?;
        let mut next = session;
        next.generation = generation;
        next.job_id = Uuid::new_v4().to_string();
        *self.inner.session.lock().unwrap() = Some(next.clone());
        drop(lifecycle);
        let app = self.clone();
        std::thread::spawn(move || app.run_session(config, next, sentence));
        let description = match action {
            "replay" => "Replaying",
            "next" => "Moving to",
            _ => "Returning to",
        };
        Ok(format!("{description} sentence {}", sentence + 1))
    }
    fn kill_ocr(&self, include_copy: bool) -> Result<()> {
        let mut guard = self
            .inner
            .ocr_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((identity, _)) = guard
            .as_ref()
            .filter(|(_, is_copy)| include_copy || !is_copy)
        {
            identity.terminate("OCR worker")?;
            *guard = None;
        }
        Ok(())
    }
    fn unload_ocr_worker(&self) -> Result<()> {
        self.inner.ocr_timer.cancel();
        self.inner.ocr_epoch.fetch_add(1, Ordering::AcqRel);
        self.kill_ocr(true)?;
        let _gate = self
            .inner
            .ocr_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner
            .ocr_worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        Ok(())
    }
    fn kill_capture(&self) -> Result<()> {
        let mut guard = self
            .inner
            .capture_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(identity) = guard.as_ref() {
            identity.terminate("screen capture")?;
        }
        *guard = None;
        Ok(())
    }
    fn kill_capture_if(&self, incarnation: &str) -> Result<()> {
        let mut guard = self
            .inner
            .capture_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .as_ref()
            .is_some_and(|identity| identity.incarnation == incarnation)
        {
            if let Some(identity) = guard.as_ref() {
                identity.terminate("selection helper")?;
            }
            *guard = None;
        }
        Ok(())
    }
    #[cfg(windows)]
    fn publish_capture(&self, generation: u64, identity: ChildKill, label: &str) -> Result<()> {
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut capture = self
            .inner
            .capture_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.inner.generation.accepts(generation) || capture.is_some() {
            drop(capture);
            drop(lifecycle);
            identity.terminate(label)?;
            bail!("{label} was canceled or superseded");
        }
        *capture = Some(identity);
        Ok(())
    }
    #[cfg(target_os = "linux")]
    fn kill_clipboard_owner(&self) -> Result<()> {
        let mut owner = self
            .inner
            .clipboard_owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((identity, mut child)) = owner.take() {
            identity.terminate("temporary clipboard owner")?;
            let _ = child.wait();
        }
        Ok(())
    }
    fn status(&self) -> serde_json::Value {
        let session = self
            .inner
            .session
            .lock()
            .unwrap()
            .clone()
            .filter(|session| self.inner.generation.accepts(session.generation));
        let (sentence, unit) = self.inner.audio.cursor();
        let sentence_text = session
            .as_ref()
            .map(|s| {
                s.units
                    .iter()
                    .filter(|u| u.sentence_index == sentence)
                    .map(|u| u.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let total = session
            .as_ref()
            .map(|s| s.units.iter().map(|u| u.sentence_index).max().unwrap_or(0) + 1)
            .unwrap_or(0);
        let chunk = session
            .as_ref()
            .and_then(|s| chunk_progress(&s.units, sentence, unit));
        let chunk_index = chunk.as_ref().map(|progress| progress.index).unwrap_or(0);
        let chunk_total = chunk.as_ref().map(|progress| progress.total).unwrap_or(0);
        let chunk_text = chunk
            .as_ref()
            .map(|progress| progress.text.as_str())
            .unwrap_or_default();
        let auto_dismiss_seconds = self
            .inner
            .store
            .load()
            .map(|config| config.playback.auto_dismiss_seconds)
            .unwrap_or(2);
        let warm_timeout_seconds = self
            .inner
            .store
            .load()
            .map(|config| config.playback.keep_warm_seconds)
            .unwrap_or(300);
        let idle_unload_remaining_seconds = if self.idle_worker_incarnation().is_some() {
            self.inner
                .idle_deadline
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .map(|deadline| {
                    deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64()
                        .ceil() as u64
                })
        } else {
            None
        };
        let model_lifecycle = self.inner.tts.model_lifecycle();
        let (notice_text, notice_preview, notice_revision, notice_expires_in_ms) = {
            let notice = self
                .inner
                .notice
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let remaining = notice
                .expires
                .map(|expires| expires.saturating_duration_since(Instant::now()));
            let (text, preview) = if remaining.is_some_and(|value| value.is_zero()) {
                (String::new(), None)
            } else {
                (notice.text.clone(), notice.preview.clone())
            };
            (
                text,
                preview,
                notice.revision,
                remaining.map(|value| value.as_millis().min(u64::MAX as u128) as u64),
            )
        };
        let device = self.inner.tts.published_device();
        let paused = self
            .inner
            .audio
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .paused;
        let phase = if session.is_none() {
            "idle"
        } else if paused {
            "paused"
        } else if device.is_none() {
            "preparing"
        } else {
            "reading"
        };
        let activity = self.inner.activity.lock().unwrap().clone();
        let (read_along_active, next_page_activity) = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|run| (true, run.next_activity.as_ref().map(|activity| serde_json::json!({"phase": activity.phase, "wait_remaining_ms": activity.waiting_until.map(|deadline| deadline.saturating_duration_since(Instant::now()).as_millis() as u64).unwrap_or(0), "generated_chunks": run.next_progress.as_ref().map(|p| p.generated()).unwrap_or(0), "chunk_total": run.next_progress.as_ref().map(|p| p.total()).unwrap_or(0)}))))
            .unwrap_or((self.inner.read_along_active.load(Ordering::Acquire), None));
        let prepared_text = session
            .as_ref()
            .filter(|s| {
                s.generation == activity.generation && self.inner.generation.accepts(s.generation)
            })
            .and_then(|_| activity.prepared_text.clone());
        let ocr_activity = self.inner.ocr_activity.lock().unwrap().clone();
        let (last_action_at_ms, last_action_kind) = self
            .inner
            .repeat_action
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .metadata();
        let mut status = serde_json::json!({"activity":activity,"ocr_activity":ocr_activity,"read_along_active":read_along_active,"next_page_activity":next_page_activity,"controller_online":true,"state":phase,"last_action_at_ms":last_action_at_ms,"last_action_kind":last_action_kind,"job_id":session.as_ref().map(|s|s.job_id.clone()),"generation":session.as_ref().map(|s|s.generation),"read_pending":self.inner.read_pending.load(Ordering::Acquire),"clipboard_listening":self.inner.clipboard_listening.load(Ordering::Acquire),"keep_warm_seconds":warm_timeout_seconds,"idle_unload_remaining_seconds":idle_unload_remaining_seconds,"sentence":sentence,"sentence_text":sentence_text,"sentence_total":total,"unit":unit,"chunk":chunk_index,"chunk_total":chunk_total,"chunks_ready_ahead":session.as_ref().map(|s| s.preparation.ready_after(chunk_index)).unwrap_or(0),"chunks_generated":session.as_ref().map(|s| s.preparation.generated()).unwrap_or(0),"chunk_text":chunk_text,"prepared_text":prepared_text,"model_events":self.inner.model_events.snapshot(),"residency":{"tts":self.inner.tts.residency.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),"ocr":self.inner.ocr_residency.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()},"model_status":model_lifecycle.status,"model_status_revision":model_lifecycle.revision,"notice_text":notice_text,"notice_revision":notice_revision,"notice_expires_in_ms":notice_expires_in_ms,"source":session.map(|s|s.source),"device":device.unwrap_or_else(||if paused{"Voice worker released during pause".into()}else{"Voice model is preparing".into()}),"route":if matches!(self.inner.store.load().map(|c|c.speech.provider),Ok(SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic)){"local"}else{"remote"},"auto_dismiss_seconds":auto_dismiss_seconds,"audio_queued_samples":self.inner.audio.queued(),"audio_callback_buffers":self.inner.audio.inner.callback_buffers.load(Ordering::Relaxed),"audio_callback_frames":self.inner.audio.inner.callback_frames.load(Ordering::Relaxed),"audio_callback_contention":self.inner.audio.inner.callback_contention.load(Ordering::Relaxed),"audio_callback_errors":self.inner.audio.inner.callback_errors.load(Ordering::Relaxed),"audio_error":self.inner.audio.inner.fatal_error.lock().unwrap().clone()});
        if let Some(preview) = notice_preview {
            status["notice_preview"] = serde_json::Value::String(preview);
        }
        status["level"] = self.inner.audio.rms().into();
        status
    }

    fn handle(&self, request: LocalRequest) -> Result<LocalReply> {
        if !matches!(request, LocalRequest::PreviewVoiceLevel { .. }) {
            privacy::set_content_logging(self.inner.store.load()?.privacy.log_content);
        }
        match request {
            LocalRequest::PreviewVoice {
                mut binding,
                language,
                text,
                session_id,
            } => {
                use reader_core::routing::{Feature, Selection, SelectionMode};
                anyhow::ensure!(
                    !text.trim().is_empty() && text.chars().count() <= 400,
                    "Invalid preview text"
                );
                anyhow::ensure!(
                    binding.runtime.is_some() && binding.model.is_some(),
                    "Choose a local voice model and runtime"
                );
                binding.remote = None;
                let mut config = self.inner.store.load()?;
                config.speech.route_defaults = None;
                config.speech.provider = reader_core::SpeechProvider::LocalKokoro;
                config.speech.fallback_to_local = false;
                config.speech.selection = Selection {
                    mode: SelectionMode::SingleModel,
                    single: *binding,
                    ..Default::default()
                };
                let config = config.routed(Feature::Tts, Some(&language))?;
                let generation = self.begin_read_intent()?;
                self.play_text(&text, config, generation, session_id)
            }
            LocalRequest::PreviewVoiceLevel { session_id } => Ok(LocalReply::state(
                serde_json::json!({"rms": self.inner.audio.preview_rms(session_id)}),
            )),
            LocalRequest::ReadStart {
                id,
                source,
                processing_mode,
            } => {
                let generation = self.begin_read_intent_with_pending(true)?;
                let lifecycle = self
                    .inner
                    .pause_lifecycle_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                anyhow::ensure!(
                    self.inner.generation.accepts(generation),
                    "reading request was superseded"
                );
                let mut drafts = self.inner.drafts.lock().unwrap();
                drafts.retain(|_, draft| draft.created.elapsed() < Duration::from_secs(60));
                if drafts.len() >= 32 {
                    bail!("too many unfinished reading requests")
                };
                let repeat_revision = self.begin_repeat_action(&source);
                drafts.insert(
                    id.clone(),
                    Draft {
                        source,
                        processing_mode,
                        text: String::new(),
                        created: Instant::now(),
                        generation,
                        repeat_revision,
                    },
                );
                drop(drafts);
                drop(lifecycle);
                let app = self.clone();
                self.inner.draft_timer.schedule(
                    Instant::now() + Duration::from_secs(60),
                    move || {
                        let intent = app
                            .inner
                            .intent_gate
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !app.inner.generation.accepts(generation) {
                            return;
                        }
                        let removed = {
                            let mut drafts = app
                                .inner
                                .drafts
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if drafts
                                .get(&id)
                                .is_some_and(|draft| draft.generation == generation)
                            {
                                drafts.remove(&id);
                                drafts.is_empty()
                            } else {
                                false
                            }
                        };
                        if removed {
                            app.inner.read_pending.store(false, Ordering::Release);
                        }
                        drop(intent);
                        if removed {
                            app.schedule_idle_lease_if_current();
                        }
                    },
                );
                Ok(LocalReply::ok("Reading request accepted"))
            }
            LocalRequest::ReadChunk { id, text } => {
                let mut drafts = self.inner.drafts.lock().unwrap();
                let draft = drafts.get_mut(&id).context("reading request expired")?;
                anyhow::ensure!(
                    self.inner.generation.accepts(draft.generation),
                    "reading request was superseded"
                );
                if draft.text.len() + text.len() > MAX_TEXT_BYTES {
                    let generation = draft.generation;
                    drafts.remove(&id);
                    drop(drafts);
                    let error = anyhow::anyhow!("reading text exceeds the 1 MiB limit");
                    self.report_intent_failure(generation, "Reading request failed", &error, false);
                    return Err(error);
                };
                draft.text.push_str(&text);
                Ok(LocalReply::ok("Text received"))
            }
            LocalRequest::ReadFinish { id } => {
                let draft = self
                    .inner
                    .drafts
                    .lock()
                    .unwrap()
                    .remove(&id)
                    .context("reading request expired")?;
                self.inner.draft_timer.cancel();
                match self.start_text_at_with_mode(
                    draft.source.clone(),
                    draft.text.clone(),
                    draft.generation,
                    draft.processing_mode,
                ) {
                    Ok(message) => {
                        self.complete_repeat_action(
                            draft.repeat_revision,
                            repeat::RepeatPayload::Text {
                                source: draft.source,
                                text: draft.text,
                            },
                        );
                        Ok(LocalReply::ok(message))
                    }
                    Err(error) => {
                        self.report_intent_failure(
                            draft.generation,
                            "Reading request failed",
                            &error,
                            false,
                        );
                        Err(error)
                    }
                }
            }
            LocalRequest::RenderFile {
                input,
                output,
                processing_mode,
            } => {
                let abort_epoch = self.inner.server_unload_epoch.load(Ordering::Acquire);
                let (text, mut config) = self.file_speech_route(&input)?;
                if let Some(mode) = processing_mode {
                    config.speech.processing_mode = mode;
                }
                {
                    let _intent = self
                        .inner
                        .intent_gate
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    self.inner.speculative_epoch.fetch_add(1, Ordering::AcqRel);
                    self.inner
                        .tts
                        .resolve_speculation(self.inner.generation.current(), &config)?;
                }
                self.clear_idle_lease();
                let _lease = IdleLeaseOnDrop(self);
                let is_current = || {
                    !self.inner.shutdown.load(Ordering::Acquire)
                        && self.inner.server_unload_epoch.load(Ordering::Acquire) == abort_epoch
                };
                let (samples, last_route) = collect_routed_media(
                    &self.inner.tts,
                    config.clone(),
                    &text,
                    MediaOptions {
                        voice: None,
                        speed: config.speech.speed,
                        max_samples: media_routing::MAX_SAMPLES,
                        request_id: None,
                        lifetime: None,
                        current: &is_current,
                    },
                    |_, _, _| {},
                )?;
                anyhow::ensure!(
                    self.inner.server_unload_epoch.load(Ordering::Acquire) == abort_epoch,
                    "speech rendering was cancelled"
                );
                let rate = media_routing::OUTPUT_RATE;
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(output)?;
                let mut writer = hound::WavWriter::new(
                    file,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: rate,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )?;
                for sample in samples {
                    writer.write_sample(sample)?;
                }
                writer.finalize()?;
                if let Err(error) = reading_hint::record(&last_route) {
                    tracing::debug!(%error, "could not save last voice route");
                }
                Ok(LocalReply::ok("Audio rendered"))
            }
            LocalRequest::OcrFile { path } => {
                let generation = self.inner.generation.current();
                let source = Path::new(&path);
                anyhow::ensure!(
                    std::fs::metadata(source)?.len() <= 12 * 1024 * 1024,
                    "Image exceeds 12 MiB"
                );
                let directory = data_dir().join("capture");
                std::fs::create_dir_all(&directory)?;
                let temporary = directory.join(format!("cli-{}.png", Uuid::new_v4()));
                let _image_cleanup =
                    privacy::TemporaryFile::create(temporary.clone(), &std::fs::read(source)?)?;
                let result = (|| {
                    let saved = self.inner.store.load()?;
                    let language = if saved.ocr.selection.mode
                        == reader_core::routing::SelectionMode::FollowKeyboard
                    {
                        query_keyboard_language().ok()
                    } else {
                        None
                    };
                    let config =
                        saved.routed(reader_core::routing::Feature::Ocr, language.as_deref())?;
                    run_ocr(
                        self,
                        &config,
                        &temporary,
                        20_000_000,
                        false,
                        || self.inner.generation.accepts(generation),
                        None,
                    )
                })();
                let _ = std::fs::remove_file(temporary);
                Ok(LocalReply::ok(result?))
            }
            LocalRequest::ReadImage { path } => Ok(LocalReply::ok(self.read_image(&path)?)),
            LocalRequest::Action { action } => Ok(LocalReply::ok(self.action(&action)?)),
            #[cfg(target_os = "linux")]
            LocalRequest::Input { id, action } => {
                portal_input::local(id, action)?;
                Ok(LocalReply::ok("input delivered"))
            }
            #[cfg(target_os = "linux")]
            LocalRequest::CancelInput { id } => {
                portal_input::cancel(&id);
                Ok(LocalReply::ok("input canceled"))
            }
            LocalRequest::Say { text, keep } => Ok(LocalReply::ok(self.say(&text, keep)?)),
            LocalRequest::SayPrepare { window } => Ok(LocalReply::ok(self.say_prepare(window)?)),
            LocalRequest::SayMake { texts } => Ok(LocalReply::ok(self.say_make(texts)?)),
            LocalRequest::LiveTalkStart { window } => {
                Ok(LocalReply::ok(self.live_talk_start(window)?))
            }
            LocalRequest::LiveTalk { text } => Ok(LocalReply::ok(self.live_talk(&text)?)),
            LocalRequest::LiveTalkStop => Ok(LocalReply::ok(self.live_talk_stop()?)),
            LocalRequest::SayStatus { watched } => {
                *self.inner.say_watched.lock().unwrap() = watched.then(Instant::now);
                Ok(LocalReply::state(self.say_status()))
            }
            LocalRequest::Status { tooltip } => {
                if let Some(follow) = tooltip {
                    *self.inner.tooltip_asked.lock().unwrap() = follow.then(Instant::now);
                }
                let mut status = self.status();
                status["say"] = self.say_status();
                // The box shows all of this itself while it is in front.
                status["say_watched"] = self
                    .inner
                    .say_watched
                    .lock()
                    .unwrap()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
                    .into();
                Ok(LocalReply::state(status))
            }
            LocalRequest::Shutdown => {
                self.inner
                    .clipboard_listening
                    .store(false, Ordering::Release);
                self.inner
                    .clipboard_listener_epoch
                    .fetch_add(1, Ordering::AcqRel);
                self.stop_clipboard_listener();
                let lifecycle = self
                    .inner
                    .pause_lifecycle_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.inner.pause_lease_epoch.fetch_add(1, Ordering::AcqRel);
                self.inner.pause_timer.cancel();
                self.inner
                    .paused_restart_generation
                    .store(0, Ordering::Release);
                let intent = self
                    .inner
                    .intent_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let generation = self.inner.generation.advance();
                drop(intent);
                self.inner.audio.stop(generation);
                self.kill_capture()?;
                self.say_unload()?;
                self.live_talk_stop()?;
                self.inner.tts.shutdown()?;
                self.stop_server_workers()?;
                self.unload_ocr_worker()?;
                drop(lifecycle);
                Ok(LocalReply::ok("Controller shutting down"))
            }
        }
    }
}

fn spawn_reaped(mut command: Command) -> Result<()> {
    let mut child = command.spawn().context("starting desktop helper")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn text_fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    normalized.hash(&mut hasher);
    hasher.finish()
}

fn text_preview(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    compact.chars().take(54).collect::<String>()
        + if compact.chars().count() > 54 {
            "…"
        } else {
            ""
        }
}
fn write_device_report(device: &str, ready: bool) {
    let path = data_dir().join("device-report.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    };
    let value = serde_json::json!({"device":device,"ready":ready,"updated_at":format!("{:?}",Instant::now())});
    let tmp = path.with_extension("tmp");
    if let Ok(mut file) = std::fs::File::create(&tmp) {
        let _ = file.write_all(value.to_string().as_bytes());
        let _ = std::fs::rename(tmp, path);
    }
}

fn run_server(store: ConfigStore) -> Result<()> {
    let _processing = privacy::ProcessingLease::acquire(&data_dir())?;
    anyhow::ensure!(
        !local_daemon_is_running(),
        "the desktop controller is already running; start the API server from Settings or use the tray server_start action"
    );
    let app = App::new(store);
    app.start_server()?;
    eprintln!("Authenticated OpenAI-compatible server is running; press Ctrl+C to stop.");
    let stopped = Arc::new(AtomicBool::new(false));
    let signal = stopped.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))?;
    while !stopped.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
    app.handle(LocalRequest::Shutdown)?;
    Ok(())
}

fn local_daemon_is_running() -> bool {
    reader_core::local_ipc::connect(&data_dir()).is_ok()
}

fn start_media_bridge() -> Result<MediaBridge> {
    let mut command = Command::new(sibling("smalltalkai-ctl")?);
    command
        .arg("media-serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    start_media_bridge_command(command)
}

fn start_media_bridge_command(mut command: Command) -> Result<MediaBridge> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .context("starting persistent media transcription bridge")?;
    #[cfg(windows)]
    let job = match reader_core::windows_job::Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("assigning media bridge to its private job object");
        }
    };
    let input = child
        .stdin
        .take()
        .context("media bridge stdin unavailable")?;
    let output = child
        .stdout
        .take()
        .context("media bridge stdout unavailable")?;
    let (requests, incoming) = mpsc::channel::<MediaBridgeRequest>();
    let worker = std::thread::Builder::new()
        .name("media-bridge-io".into())
        .spawn(move || {
            let mut input = input;
            let mut output = BufReader::new(output);
            while let Ok(request) = incoming.recv() {
                let result = (|| -> Result<serde_json::Value> {
                    serde_json::to_writer(&mut input, &request.value)?;
                    input.write_all(b"\n")?;
                    input.flush()?;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        anyhow::ensure!(
                            output.read_line(&mut line)? > 0,
                            "media bridge closed stdout without a response"
                        );
                        let frame: serde_json::Value = serde_json::from_str(&line)
                            .context("transcription bridge returned invalid JSON")?;
                        if frame.get("delta").is_none() {
                            break Ok(frame);
                        }
                        request
                            .reply
                            .send(Ok(frame))
                            .map_err(|_| anyhow::anyhow!("transcription client disconnected"))?;
                    }
                })()
                .map_err(|error| format!("{error:#}"));
                let failed = result.is_err();
                let _ = request.reply.send(result);
                if failed {
                    break;
                }
            }
        });
    if let Err(error) = worker {
        #[cfg(windows)]
        job.terminate();
        #[cfg(target_os = "linux")]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("starting media bridge I/O worker");
    }
    Ok(MediaBridge {
        child,
        requests,
        #[cfg(windows)]
        job,
    })
}

fn run_media_request(store: ConfigStore) -> Result<()> {
    let request: MediaRequest = read_json_frame(&mut std::io::stdin().lock())?;
    let app = App::new(store);
    app.inner.desktop_enabled.store(false, Ordering::Release);
    let result = match request {
        MediaRequest::Render {
            input,
            output,
            processing_mode,
        } => app.handle(LocalRequest::RenderFile {
            input,
            output,
            processing_mode,
        }),
        MediaRequest::Play {
            input,
            processing_mode,
        } => app.play_file(&input, processing_mode),
        MediaRequest::Ocr { path } => app.handle(LocalRequest::OcrFile { path }),
    };
    let speech_cleanup = app.inner.tts.shutdown();
    app.inner
        .ocr_worker
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    let reply = result
        .and_then(|reply| speech_cleanup.map(|_| reply))
        .unwrap_or_else(|error| LocalReply::error(format!("{error:#}")));
    write_json_frame(&mut std::io::stdout().lock(), &reply)
}

fn main() -> Result<()> {
    let args = Args::parse();
    if matches!(args.command, Mode::ListOutputDevices) {
        return list_output_devices();
    }
    #[cfg(target_os = "linux")]
    if matches!(args.command, Mode::FocusedApp) {
        println!(
            "{}",
            serde_json::to_string(&read_along_capture::focused_app_identity()?)?
        );
        return Ok(());
    }
    #[cfg(windows)]
    if let Mode::CaptureFrame {
        ref request,
        ref path,
    } = args.command
    {
        return read_along_capture::capture_windows_frame(request, path);
    }
    #[cfg(windows)]
    if let Mode::CaptureWindow {
        hwnd,
        process_id,
        x,
        y,
        width,
        height,
        ref path,
    } = args.command
    {
        return read_along_capture::capture_windows_region(
            hwnd,
            process_id,
            read_along_capture::Rect {
                x,
                y,
                width,
                height,
            },
            path,
        );
    }
    let store = ConfigStore::new(args.config.unwrap_or_else(config_path));
    privacy::set_content_logging(
        store
            .load()
            .map(|config| config.privacy.log_content)
            .unwrap_or(false),
    );
    let logger = tracing_subscriber::fmt()
        .event_format(privacy::LogFormat::default())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        );
    if matches!(args.command, Mode::Media) {
        logger.with_writer(std::io::stderr).init();
    } else {
        logger.init();
    }
    match args.command {
        Mode::Daemon { no_desktop, .. } => {
            let app = App::new(store);
            serve_daemon(app, no_desktop)
        }
        Mode::Server => run_server(store),
        Mode::Media => run_media_request(store),
        Mode::ListOutputDevices => unreachable!("dispatched before loading configuration"),
        #[cfg(target_os = "linux")]
        Mode::FocusedApp => unreachable!("dispatched before loading configuration"),
        #[cfg(windows)]
        Mode::CaptureWindow { .. } | Mode::CaptureFrame { .. } => {
            unreachable!("dispatched before loading configuration")
        }
    }
}

fn query_keyboard_language() -> Result<String> {
    let output = Command::new(sibling("smalltalkai-ctl")?)
        .arg("keyboard-language")
        .output()?;
    let text = String::from_utf8(output.stdout)?;
    let language = text
        .lines()
        .find_map(|line| line.strip_prefix("message\t"))
        .context("Keyboard language unavailable")?;
    anyhow::ensure!(
        text.starts_with("status\tok"),
        "Keyboard language unavailable"
    );
    Ok(language.to_owned())
}

#[cfg(test)]
mod server_model_tests;
