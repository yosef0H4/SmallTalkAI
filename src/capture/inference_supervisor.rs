use crate::capture::process::force_terminate_pid;
use crate::capture::watchdog::{Guard, Hardware, Phase, Watchdog};
use crate::config::{AppConfig, InferenceDevice, LogLevel, ModelSelectionMode, WatchdogConfig};
use crate::infer::protocol::{read_frame, write_frame, Frame, MessageType};
use crate::transcript::Transcript;
use anyhow::{Context, Result};
use crossbeam_channel::{bounded, RecvTimeoutError};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

const SHARED_SHUTDOWN_OVERHEAD: Duration = Duration::from_millis(250);
const SHARED_SHUTDOWN_RECOVERY: Duration = Duration::from_secs(2);

pub fn shared_shutdown_budget(grace: Duration) -> Duration {
    grace + SHARED_SHUTDOWN_OVERHEAD + SHARED_SHUTDOWN_RECOVERY * 2
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerConfig {
    pub executable: PathBuf,
    pub runtime_dir: PathBuf,
    pub model_path: PathBuf,
    pub log_path: PathBuf,
    pub log_level: LogLevel,
    pub inference_device: InferenceDevice,
    pub vulkan_adapter: Option<String>,
    /// Processor threads, when the usual number is more than the job is worth.
    pub threads: Option<usize>,
    /// Someone waits for the answer, so a busy computer serves this worker first.
    pub urgent: bool,
    pub speech_language: String,
    /// Language given to the model: "auto" or a supported ISO 639-1 code.
    pub transcription_language: String,
    pub idle_timeout: Duration,
    pub shutdown_grace: Duration,
    pub watchdog: WatchdogConfig,
}

impl WorkerConfig {
    /// How the app runs `model_path` with these settings. Every part of the app that starts a
    /// worker, and the memory demo, asks here.
    pub fn for_model(config: &AppConfig, language: &str, model_path: PathBuf) -> Result<Self> {
        let runtime_dir = crate::modules::stt_runtime_for_model(config, language, &model_path)
            .or_else(|| crate::modules::stt_runtime(config, language))
            .unwrap_or_else(|| config.parakeet_runtime_dir_path());
        let speech = &config.speech;
        let own_device = (speech.selection_mode == ModelSelectionMode::FollowKeyboard)
            .then(|| speech.language_devices.get(language).copied())
            .flatten();
        // Its engine only knows the processor, whatever the last model ran on.
        let inference_device = match crate::models::is_earlybird(&model_path) {
            true => InferenceDevice::Cpu,
            false => own_device.unwrap_or(speech.inference_device),
        };
        let executable = std::env::current_exe()
            .context("resolving current executable")?
            .with_file_name(format!("smalltalkai-infer{}", std::env::consts::EXE_SUFFIX));
        Ok(Self {
            executable,
            threads: None,
            urgent: true,
            vulkan_adapter: crate::modules::dictation_vulkan_adapter(config, &runtime_dir),
            runtime_dir,
            transcription_language: crate::models::transcription_language(
                speech,
                language,
                &model_path,
            ),
            model_path,
            log_path: AppConfig::infer_log_path(),
            log_level: config.diagnostics.log_level.clone(),
            inference_device,
            speech_language: language.to_owned(),
            idle_timeout: Duration::from_secs(speech.idle_worker_timeout_secs),
            shutdown_grace: Duration::from_millis(speech.worker_shutdown_grace_ms),
            watchdog: speech.watchdog,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleAction {
    Launch,
    Reuse,
    ShutDownIdle,
    ReplaceModel,
}

#[derive(Debug, Default)]
pub struct LifecyclePolicy {
    pub running: bool,
    pub last_used: Option<Instant>,
    pub model_path: Option<PathBuf>,
}
impl LifecyclePolicy {
    pub fn before_request(&mut self, model_path: &Path) -> LifecycleAction {
        let action = if !self.running {
            LifecycleAction::Launch
        } else if self.model_path.as_deref() != Some(model_path) {
            LifecycleAction::ReplaceModel
        } else {
            LifecycleAction::Reuse
        };
        self.running = true;
        self.model_path = Some(model_path.to_path_buf());
        self.last_used = Some(Instant::now());
        action
    }
    pub fn idle_action(&self, now: Instant, timeout: Duration) -> Option<LifecycleAction> {
        self.running
            .then_some(self.last_used)
            .flatten()
            .filter(|last| now.duration_since(*last) >= timeout)
            .map(|_| LifecycleAction::ShutDownIdle)
    }
    pub fn defer_idle_shutdown(&mut self, now: Instant) {
        if self.running {
            self.last_used = Some(now);
        }
    }
    pub fn stopped(&mut self) {
        self.running = false;
        self.last_used = None;
    }
}

pub struct WorkerSupervisor {
    config: WorkerConfig,
    worker: Option<WorkerHandle>,
    policy: LifecyclePolicy,
    pid_tracker: Arc<AtomicU32>,
    loaded: bool,
    on_loaded: Option<OnLoaded>,
    watchdog: Arc<Watchdog>,
}
/// Hears whether the model is in memory now, each time that changes.
pub type OnLoaded = Box<dyn Fn(bool) + Send>;
struct WorkerHandle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    ready: bool,
}

impl WorkerSupervisor {
    pub fn new(config: WorkerConfig) -> Self {
        Self {
            watchdog: Watchdog::new(config.watchdog),
            config,
            worker: None,
            policy: LifecyclePolicy::default(),
            pid_tracker: Arc::new(AtomicU32::new(0)),
            loaded: false,
            on_loaded: None,
        }
    }
    /// Shared with the capture loop so it can show the countdown without taking the worker lock.
    pub fn watchdog(&self) -> Arc<Watchdog> {
        Arc::clone(&self.watchdog)
    }
    fn model_mb(&self) -> u64 {
        std::fs::metadata(&self.config.model_path).map_or(0, |meta| meta.len() / (1024 * 1024))
    }
    /// Runs one blocking exchange with the worker under the watchdog. A worker ended by the
    /// watchdog turns the resulting broken-pipe error into a [`StuckError`].
    fn exchange<T>(
        &mut self,
        phase: Phase,
        audio: Duration,
        operation: impl FnOnce(&mut WorkerHandle) -> Result<T>,
    ) -> Result<(T, Guard)> {
        let hardware = Hardware::from_device(self.config.inference_device);
        let model_mb = self.model_mb();
        let worker = self.worker.as_mut().expect("worker was just ensured");
        let guard = self
            .watchdog
            .guard(worker.child.id(), phase, hardware, audio, model_mb);
        match operation(worker) {
            Ok(value) => Ok((value, guard)),
            Err(error) => Err(match guard.stuck() {
                Some(stuck) => anyhow::Error::new(stuck),
                None => error,
            }),
        }
    }
    pub fn pid_tracker(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.pid_tracker)
    }
    pub fn when_loaded(&mut self, tell: impl Fn(bool) + Send + 'static) {
        self.on_loaded = Some(Box::new(tell));
    }
    pub fn worker_pid(&self) -> Option<u32> {
        nonzero_pid(&self.pid_tracker)
    }
    /// Language selected for the currently configured speech worker.
    pub fn speech_language(&self) -> &str {
        &self.config.speech_language
    }
    /// Selection changes apply at recording start. Updating runtime preferences
    /// must not replace a warm worker with an unrelated saved selection.
    pub fn update_runtime_config(&mut self, mut next: WorkerConfig) -> Result<()> {
        next.model_path = self.config.model_path.clone();
        next.speech_language = self.config.speech_language.clone();
        next.transcription_language = self.config.transcription_language.clone();
        self.replace_config(next)
    }
    pub fn replace_config(&mut self, next: WorkerConfig) -> Result<()> {
        self.watchdog.set_settings(next.watchdog);
        if self.config.runtime_dir != next.runtime_dir
            || self.config.model_path != next.model_path
            || self.config.log_level != next.log_level
            || self.config.inference_device != next.inference_device
            || self.config.vulkan_adapter != next.vulkan_adapter
            || self.config.threads != next.threads
            || self.config.idle_timeout != next.idle_timeout
            || self.config.shutdown_grace != next.shutdown_grace
        {
            tracing::info!(old_model = %self.config.model_path.display(), new_model = %next.model_path.display(), "worker configuration changed; recycling disposable worker");
            self.shutdown_now()?;
        } else if self.config.transcription_language != next.transcription_language
            && self.worker.is_some()
        {
            let request = Frame::text(MessageType::SetLanguage, 0, &next.transcription_language);
            let response = self.exchange(Phase::Loading, Duration::ZERO, |worker| {
                write_frame(&mut worker.stdin, &request)?;
                read_frame(&mut worker.stdout)
            });
            if !response.is_ok_and(|(frame, _)| frame.kind == MessageType::SetLanguageAck) {
                tracing::warn!("worker language update failed; launching a new worker on demand");
                self.discard_crashed_worker();
            }
        }
        self.config = next;
        Ok(())
    }
    pub fn warm_up(&mut self, on_model_loaded: impl FnMut()) -> Result<()> {
        self.warm_up_with_progress(|| {}, on_model_loaded)
            .map(|_| ())
    }
    /// Returns true only when this call loaded/primed the worker. Readiness is
    /// scoped to the child, so replacement, idle exit, and crashes reset it.
    pub fn warm_up_with_progress(
        &mut self,
        mut on_loading: impl FnMut(),
        mut on_model_loaded: impl FnMut(),
    ) -> Result<bool> {
        self.ensure_worker()?;
        let worker = self.worker.as_mut().unwrap();
        if worker.ready {
            return Ok(false);
        }
        on_loading();
        let ((), _guard) = self
            .exchange(Phase::Loading, Duration::ZERO, |worker| {
                write_frame(&mut worker.stdin, &Frame::empty(MessageType::WarmUp))
                    .context("requesting inference-worker warm-up")?;
                match read_frame(&mut worker.stdout)
                    .context("reading model-loaded warm-up progress")?
                {
                    frame if frame.kind == MessageType::ModelLoaded => on_model_loaded(),
                    frame if frame.kind == MessageType::Error => {
                        anyhow::bail!(frame.body_as_text()?)
                    }
                    frame => {
                        anyhow::bail!("unexpected warm-up progress response: {:?}", frame.kind)
                    }
                }
                match read_frame(&mut worker.stdout)
                    .context("reading inference-worker warm-up completion")?
                {
                    frame if frame.kind == MessageType::WarmUpAck => Ok(()),
                    frame if frame.kind == MessageType::Error => {
                        anyhow::bail!(frame.body_as_text()?)
                    }
                    frame => {
                        anyhow::bail!("unexpected warm-up completion response: {:?}", frame.kind)
                    }
                }
            })
            .inspect_err(|_| self.discard_crashed_worker())?;
        self.mark_ready();
        self.policy.last_used = Some(Instant::now());
        Ok(true)
    }
    pub fn transcribe_pcm(&mut self, session_id: u64, samples: &[i16]) -> Result<String> {
        self.transcribe_pcm_with_mode(
            session_id,
            samples,
            reader_core::processing::ProcessingMode::Chunked,
        )
    }

    pub fn transcribe_pcm_with_mode(
        &mut self,
        session_id: u64,
        samples: &[i16],
        mode: reader_core::processing::ProcessingMode,
    ) -> Result<String> {
        let kind = if mode == reader_core::processing::ProcessingMode::OneShot {
            MessageType::TranscribePcmOneShot
        } else {
            MessageType::TranscribePcm
        };
        self.send_pcm(kind, session_id, samples)
    }

    /// Gives a streaming model the next sound and returns the words it adds. `ends` ends the line.
    pub fn stream_pcm(&mut self, session_id: u64, samples: &[i16], ends: bool) -> Result<String> {
        let kind = if ends {
            MessageType::StreamPcmEnd
        } else {
            MessageType::StreamPcm
        };
        self.send_pcm(kind, session_id, samples)
    }

    fn send_pcm(&mut self, kind: MessageType, session_id: u64, samples: &[i16]) -> Result<String> {
        self.ensure_worker()?;
        let mut request = Frame::transcribe_pcm(session_id, 16_000, samples);
        request.kind = kind;
        let audio = Duration::from_secs_f64(samples.len() as f64 / 16_000.0);
        let (frame, guard) = self
            .exchange(Phase::Transcribing, audio, |worker| {
                write_frame(&mut worker.stdin, &request)
                    .context("sending PCM to inference worker")?;
                read_frame(&mut worker.stdout).context("reading transcript from inference worker")
            })
            .inspect_err(|_| self.discard_crashed_worker())?;
        self.policy.last_used = Some(Instant::now());
        match frame.kind {
            MessageType::Transcript => {
                guard.finished();
                let text = frame.body_as_text()?;
                // Successful real inference has already primed the engine.
                self.mark_ready();
                Ok(text)
            }
            MessageType::Error => anyhow::bail!(frame.body_as_text()?),
            other => anyhow::bail!("unexpected inference response: {other:?}"),
        }
    }
    /// A file, with the times of what was said.
    pub fn transcribe_wav(&mut self, session_id: u64, path: &Path) -> Result<Transcript> {
        self.ensure_worker()?;
        let samples = hound::WavReader::open(path)?;
        let audio = Duration::from_secs_f64(
            f64::from(samples.duration()) / f64::from(samples.spec().sample_rate.max(1)),
        );
        let (frame, guard) = self
            .exchange(Phase::Transcribing, audio, |worker| {
                write_frame(
                    &mut worker.stdin,
                    &Frame::text(
                        MessageType::TranscribeWav,
                        session_id,
                        path.to_string_lossy(),
                    ),
                )
                .context("sending a file to inference worker")?;
                read_frame(&mut worker.stdout).context("reading a file's transcript")
            })
            .inspect_err(|_| self.discard_crashed_worker())?;
        self.policy.last_used = Some(Instant::now());
        match frame.kind {
            MessageType::Transcript => {
                guard.finished();
                let said = serde_json::from_str(&frame.body_as_text()?)?;
                self.mark_ready();
                Ok(said)
            }
            MessageType::Error => anyhow::bail!(frame.body_as_text()?),
            other => anyhow::bail!("unexpected answer to a file: {other:?}"),
        }
    }
    /// True when the model left memory: unused for long enough, or its program ended by itself.
    pub fn shutdown_if_idle(&mut self, busy: bool) -> Result<bool> {
        if let Some(worker) = self.worker.as_mut() {
            if let Some(status) = worker.child.try_wait()? {
                tracing::warn!(%status, "inference worker ended while nobody used it");
                self.discard_crashed_worker();
                return Ok(true);
            }
        }
        if busy {
            self.policy.defer_idle_shutdown(Instant::now());
            return Ok(false);
        }
        if self
            .policy
            .idle_action(Instant::now(), self.config.idle_timeout)
            == Some(LifecycleAction::ShutDownIdle)
        {
            tracing::info!(
                timeout_secs = self.config.idle_timeout.as_secs(),
                "idle timeout reached; terminating disposable inference worker"
            );
            self.shutdown_now()?;
            return Ok(true);
        }
        Ok(false)
    }
    pub fn shutdown_now(&mut self) -> Result<()> {
        let Some(mut worker) = self.worker.take() else {
            self.mark_stopped();
            return Ok(());
        };
        let pid = worker.child.id();
        tracing::info!(pid, "requesting graceful inference-worker shutdown");
        let _ = write_frame(&mut worker.stdin, &Frame::empty(MessageType::Shutdown));
        let deadline = Instant::now() + self.config.shutdown_grace;
        loop {
            if worker.child.try_wait()?.is_some() {
                tracing::info!(pid, "inference worker exited");
                self.mark_stopped();
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        tracing::warn!(
            pid,
            "inference worker exceeded graceful-shutdown timeout; forcing termination"
        );
        worker
            .child
            .kill()
            .context("force-terminating inference worker")?;
        let _ = worker.child.wait();
        self.mark_stopped();
        Ok(())
    }
    fn ensure_worker(&mut self) -> Result<()> {
        if let Some(worker) = self.worker.as_mut() {
            if worker.child.try_wait()?.is_none() {
                self.policy.before_request(&self.config.model_path);
                return Ok(());
            }
            tracing::warn!(
                pid = worker.child.id(),
                "inference worker exited unexpectedly; launching replacement"
            );
            self.worker = None;
            self.mark_stopped();
        }
        let action = self.policy.before_request(&self.config.model_path);
        tracing::info!(?action, model = %self.config.model_path.display(), "launching disposable inference worker");
        let mut command = Command::new(&self.config.executable);
        command
            .arg("--runtime-dir")
            .arg(&self.config.runtime_dir)
            .arg("--model-path")
            .arg(&self.config.model_path)
            .arg("--log-path")
            .arg(&self.config.log_path)
            .arg("--log-level")
            .arg(self.config.log_level.as_str())
            .arg("--inference-device")
            .arg(self.config.inference_device.as_str())
            .arg("--language")
            .arg(self.config.transcription_language.as_str())
            .arg("--idle-timeout-secs")
            .arg(self.config.idle_timeout.as_secs().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(match std::env::var_os(crate::common::CLI_WORKSPACE) {
                // Hundreds of lines about how the engine starts, in somebody's terminal.
                Some(_) => Stdio::null(),
                None => Stdio::inherit(),
            });
        if let Some(threads) = self.config.threads {
            command.arg("--threads").arg(threads.to_string());
        }
        // Between two pieces of live sound the threads of Parakeet would otherwise keep five
        // cores busy with waiting. Waking them costs a piece about 35 ms.
        if crate::models::streams(&self.config.model_path) {
            command.env("OMP_WAIT_POLICY", "PASSIVE");
        }
        reader_core::native_paths::configure_worker_libraries(
            &mut command,
            &self.config.runtime_dir,
        )?;
        command.env_remove("SMALLTALKAI_VULKAN_ADAPTER");
        if let Some(adapter) = &self.config.vulkan_adapter {
            command.env("SMALLTALKAI_VULKAN_ADAPTER", adapter);
        }
        tracing::info!(
            device = self.config.inference_device.as_str(),
            "starting the worker"
        );
        match self.config.inference_device {
            InferenceDevice::Cpu => {
                command.env("PARAKEET_DEVICE", "cpu");
            }
            InferenceDevice::Gpu => {
                command.env("PARAKEET_DEVICE", "Vulkan0");
            }
        }
        // The threads of a processor model wait for each other. When another program takes even
        // one of their cores, all of them stand still: with every core busy, 2.5 seconds of
        // speech took 51 seconds, and 0.6 seconds one step above normal. Linux: `ahead_of_others`.
        #[cfg(windows)]
        if self.config.urgent && self.config.inference_device == InferenceDevice::Cpu {
            use std::os::windows::process::CommandExt;
            command
                .creation_flags(windows_sys::Win32::System::Threading::ABOVE_NORMAL_PRIORITY_CLASS);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.mark_stopped();
                return Err(error)
                    .with_context(|| format!("launching {}", self.config.executable.display()));
            }
        };
        self.pid_tracker.store(child.id(), Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if self.config.urgent && self.config.inference_device == InferenceDevice::Cpu {
            let id = child.id();
            std::thread::spawn(move || ahead_of_others(id));
        }
        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                self.mark_stopped();
                anyhow::bail!("worker stdin was not piped");
            }
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => BufReader::new(stdout),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                self.mark_stopped();
                anyhow::bail!("worker stdout was not piped");
            }
        };
        let mut worker = WorkerHandle {
            child,
            stdin,
            stdout,
            ready: false,
        };
        let hardware = Hardware::from_device(self.config.inference_device);
        let startup = self.watchdog.guard(
            worker.child.id(),
            Phase::Loading,
            hardware,
            Duration::ZERO,
            0,
        );
        let handshake = (|| -> Result<()> {
            write_frame(&mut worker.stdin, &Frame::empty(MessageType::Hello))?;
            let response =
                read_frame(&mut worker.stdout).context("handshaking with inference worker")?;
            anyhow::ensure!(
                response.kind == MessageType::HelloAck,
                "inference worker rejected handshake"
            );
            Ok(())
        })();
        if let Err(error) = handshake {
            let error = startup.stuck().map_or(error, anyhow::Error::new);
            let pid = worker.child.id();
            tracing::warn!(pid, %error, "inference worker handshake failed; terminating child");
            let _ = worker.child.kill();
            let _ = worker.child.wait();
            self.mark_stopped();
            return Err(error);
        }
        tracing::info!(pid = worker.child.id(), "inference worker ready");
        self.worker = Some(worker);
        Ok(())
    }
    fn discard_crashed_worker(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            let _ = worker.child.kill();
            let _ = worker.child.wait();
        }
        self.mark_stopped();
    }
    fn mark_ready(&mut self) {
        if let Some(worker) = self.worker.as_mut() {
            worker.ready = true;
            self.set_loaded(true);
        }
    }
    fn set_loaded(&mut self, loaded: bool) {
        if std::mem::replace(&mut self.loaded, loaded) != loaded {
            if let Some(tell) = &self.on_loaded {
                tell(loaded);
            }
        }
    }
    fn mark_stopped(&mut self) {
        self.policy.stopped();
        self.set_loaded(false);
        self.pid_tracker.store(0, Ordering::SeqCst);
    }
}
impl Drop for WorkerSupervisor {
    fn drop(&mut self) {
        let _ = self.shutdown_now();
    }
}

pub fn nonzero_pid(tracker: &AtomicU32) -> Option<u32> {
    let pid = tracker.load(Ordering::SeqCst);
    (pid != 0).then_some(pid)
}

/// Requests a normal shutdown without making the caller wait behind a hung
/// inference request forever. If the supervisor mutex cannot complete its own
/// graceful path promptly, terminate only the tracked disposable child PID.
pub fn shutdown_shared(
    worker: Arc<Mutex<WorkerSupervisor>>,
    tracker: Arc<AtomicU32>,
    grace: Duration,
) -> Result<()> {
    shutdown_shared_if_current(worker, tracker, grace, || true)
}

/// An obsolete cancellation must not unload a newer recording's worker.
pub fn shutdown_shared_if_current(
    worker: Arc<Mutex<WorkerSupervisor>>,
    tracker: Arc<AtomicU32>,
    grace: Duration,
    is_current: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<()> {
    let is_current = Arc::new(is_current);
    let shutdown_is_current = Arc::clone(&is_current);
    let (done_tx, done_rx) = bounded::<Result<(), String>>(1);
    thread::spawn(move || {
        let result = worker
            .lock()
            .map_err(|_| "inference-worker mutex poisoned".to_owned())
            .and_then(|mut worker| {
                if shutdown_is_current() {
                    worker.shutdown_now().map_err(|error| error.to_string())
                } else {
                    Ok(())
                }
            });
        let _ = done_tx.send(result);
    });
    match done_rx.recv_timeout(grace + SHARED_SHUTDOWN_OVERHEAD) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => anyhow::bail!(error),
        Err(RecvTimeoutError::Disconnected) => {
            anyhow::bail!("inference-worker shutdown coordinator disconnected")
        }
        Err(RecvTimeoutError::Timeout) => {
            if !is_current() {
                return Ok(());
            }
            let Some(pid) = nonzero_pid(&tracker) else {
                anyhow::bail!("worker shutdown is blocked without a tracked child PID");
            };
            tracing::warn!(
                pid,
                "inference-worker supervisor was blocked; force-terminating exact child PID"
            );
            force_terminate_pid(pid, SHARED_SHUTDOWN_RECOVERY)?;
            match done_rx.recv_timeout(SHARED_SHUTDOWN_RECOVERY) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => anyhow::bail!(error),
                Err(error) => {
                    anyhow::bail!("worker shutdown did not finish after termination: {error}")
                }
            }
        }
    }
}

/// Linux lets no normal user raise a priority, but systemd shares the cores by weight, and a user may ask
/// for a heavier share for an own program. With every core busy, 7 seconds of speech took 4 to 14
/// seconds without it and 0.4 with it. Where there is no systemd, nothing changes.
#[cfg(target_os = "linux")]
fn ahead_of_others(worker: u32) -> bool {
    let id = worker.to_string();
    let asked = Command::new("busctl")
        .args(["--user", "--quiet", "--timeout=5", "call"])
        .args(["org.freedesktop.systemd1", "/org/freedesktop/systemd1"])
        .args(["org.freedesktop.systemd1.Manager", "StartTransientUnit"])
        .arg("ssa(sv)a(sa(sv))")
        .arg(format!("smalltalkai-speech-{id}.scope"))
        .args(["fail", "3", "PIDs", "au", "1", &id])
        .args(["CPUWeight", "t", "1000"])
        .args(["CollectMode", "s", "inactive-or-failed", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let done = asked.is_ok_and(|status| status.success());
    if !done {
        tracing::info!("no systemd to put the speech worker ahead of other programs");
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn a_worker_gets_a_heavier_share_where_there_is_systemd() {
        let mut child = Command::new("sleep").arg("20").spawn().unwrap();
        let group = format!("/proc/{}/cgroup", child.id());
        let asked = ahead_of_others(child.id());
        let name = format!("smalltalkai-speech-{}.scope", child.id());
        // The answer comes before the move.
        let moved = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::read_to_string(&group).is_ok_and(|text| text.contains(&name)) || !asked
        });
        let alive = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(moved && alive);
    }

    #[test]
    fn policy_launches_lazily_then_reuses() {
        let mut p = LifecyclePolicy::default();
        assert_eq!(
            p.before_request(Path::new("a.gguf")),
            LifecycleAction::Launch
        );
        assert_eq!(
            p.before_request(Path::new("a.gguf")),
            LifecycleAction::Reuse
        );
    }
    #[test]
    fn policy_replaces_after_model_switch() {
        let mut p = LifecyclePolicy::default();
        p.before_request(Path::new("a.gguf"));
        assert_eq!(
            p.before_request(Path::new("b.gguf")),
            LifecycleAction::ReplaceModel
        );
    }
    #[test]
    fn policy_requests_exit_after_idle_timeout() {
        let mut p = LifecyclePolicy::default();
        p.before_request(Path::new("a.gguf"));
        p.last_used = Some(Instant::now() - Duration::from_secs(10));
        assert_eq!(
            p.idle_action(Instant::now(), Duration::from_secs(5)),
            Some(LifecycleAction::ShutDownIdle)
        );
    }
    #[test]
    fn stopped_policy_launches_a_fresh_worker_next_time() {
        let mut p = LifecyclePolicy::default();
        p.before_request(Path::new("a.gguf"));
        p.stopped();
        assert_eq!(
            p.before_request(Path::new("a.gguf")),
            LifecycleAction::Launch
        );
    }
    #[test]
    fn zero_pid_is_hidden() {
        let tracker = AtomicU32::new(0);
        assert_eq!(nonzero_pid(&tracker), None);
        tracker.store(42, Ordering::SeqCst);
        assert_eq!(nonzero_pid(&tracker), Some(42));
    }
}
