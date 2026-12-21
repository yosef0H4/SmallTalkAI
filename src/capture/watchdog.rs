//! Stuck-worker watchdog for the disposable inference worker.
//!
//! A native inference library can deadlock or spin forever, and a thread that
//! merely stops waiting leaves that work running. So the watchdog ends the
//! worker *process*: when a job outlives its deadline the exact child PID is
//! terminated, the blocked pipe read fails, and the supervisor reports a
//! [`StuckError`] the shell turns into a clear message. The supervisor then
//! starts a clean worker on the next request.
//!
//! Deadlines are not fixed. They grow with the audio length and the model
//! size, are shortened by the speed this machine has actually shown, and are
//! scaled by the user's patience setting. In the last seconds before a worker
//! is ended, [`Watchdog::snapshot`] lets the overlay show a countdown.

use crate::capture::process::force_terminate_pid;
use crate::config::{InferenceDevice, WatchdogConfig};
use crossbeam_channel::{bounded, RecvTimeoutError, Sender};
use std::fmt;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

/// The overlay shows a countdown for this long before a worker is ended.
pub const COUNTDOWN_WINDOW: Duration = Duration::from_secs(20);
const KILL_WAIT: Duration = Duration::from_secs(2);
/// Adaptive deadlines allow this many times the speed this device has shown.
const SPEED_MARGIN: f64 = 6.0;
/// Fixed allowance on top of an adaptive deadline: queueing, first-use shader compiles.
const ADAPTIVE_OVERHEAD: Duration = Duration::from_secs(15);
/// Slowest disk rate assumed when loading a model.
const LOAD_MB_PER_SECOND: f64 = 8.0;
const LOAD_FLOOR: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Loading,
    Transcribing,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Transcribing => "transcribing",
        }
    }
    fn parse(text: &str) -> Option<Self> {
        match text {
            "loading" => Some(Self::Loading),
            "transcribing" => Some(Self::Transcribing),
            _ => None,
        }
    }
}

/// How much to trust the device to be fast. `Auto` lets the worker choose, so
/// it starts with the generous CPU limits and is tightened by measured speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hardware {
    Gpu,
    Cpu,
    Auto,
}

impl Hardware {
    pub fn from_device(device: InferenceDevice) -> Self {
        match device {
            InferenceDevice::Gpu => Self::Gpu,
            InferenceDevice::Cpu => Self::Cpu,
            InferenceDevice::Auto => Self::Auto,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gpu => "gpu",
            Self::Cpu => "cpu",
            Self::Auto => "auto",
        }
    }
    fn parse(text: &str) -> Option<Self> {
        match text {
            "gpu" => Some(Self::Gpu),
            "cpu" => Some(Self::Cpu),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
    /// Lower bound and per-audio-second allowance of the static deadline.
    fn limits(self) -> (Duration, f64) {
        match self {
            Self::Gpu => (Duration::from_secs(45), 10.0),
            Self::Cpu | Self::Auto => (Duration::from_secs(120), 20.0),
        }
    }
    /// Shortest deadline an adaptive estimate may produce.
    fn adaptive_floor(self) -> Duration {
        match self {
            Self::Gpu => Duration::from_secs(20),
            Self::Cpu | Self::Auto => Duration::from_secs(45),
        }
    }
    fn slot(self) -> usize {
        match self {
            Self::Gpu => 0,
            Self::Cpu => 1,
            Self::Auto => 2,
        }
    }
}

/// Larger models decode more slowly, so they get proportionally more time.
fn size_scale(model_mb: u64) -> f64 {
    (model_mb as f64 / 500.0).sqrt().clamp(1.0, 4.0)
}

/// Deadline for one job, before the patience setting.
///
/// `observed_speed` is processing seconds per audio second measured on this
/// device. It can only shorten the static estimate, never extend it.
pub fn base_deadline(
    phase: Phase,
    hardware: Hardware,
    audio: Duration,
    model_mb: u64,
    observed_speed: Option<f64>,
) -> Duration {
    match phase {
        Phase::Loading => LOAD_FLOOR.max(Duration::from_secs_f64(
            model_mb as f64 / LOAD_MB_PER_SECOND,
        )),
        Phase::Transcribing => {
            let (floor, factor) = hardware.limits();
            let scale = size_scale(model_mb);
            let fixed = Duration::from_secs_f64(floor.as_secs_f64() * scale).max(
                Duration::from_secs_f64(audio.as_secs_f64() * factor * scale),
            );
            match observed_speed.filter(|speed| speed.is_finite() && *speed > 0.0) {
                Some(speed) => {
                    let expected = audio.as_secs_f64() * speed * SPEED_MARGIN;
                    let adaptive = (Duration::from_secs_f64(expected) + ADAPTIVE_OVERHEAD)
                        .max(hardware.adaptive_floor());
                    adaptive.min(fixed)
                }
                None => fixed,
            }
        }
    }
}

/// Deadline after applying the patience setting.
pub fn deadline(
    settings: WatchdogConfig,
    phase: Phase,
    hardware: Hardware,
    audio: Duration,
    model_mb: u64,
    observed_speed: Option<f64>,
) -> Duration {
    let base = base_deadline(phase, hardware, audio, model_mb, observed_speed);
    Duration::from_secs_f64(base.as_secs_f64() * f64::from(settings.patience_percent) / 100.0)
}

/// A job the watchdog is timing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    pub phase: Phase,
    pub elapsed: Duration,
    pub deadline: Duration,
}

impl Snapshot {
    pub fn remaining(&self) -> Duration {
        self.deadline.saturating_sub(self.elapsed)
    }
    /// Whole seconds left once the countdown window has begun.
    pub fn countdown_seconds(&self) -> Option<u64> {
        let remaining = self.remaining();
        let window = COUNTDOWN_WINDOW.min(self.deadline / 2);
        (remaining <= window).then(|| remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0))
    }
}

struct Job {
    phase: Phase,
    started: Instant,
    deadline: Duration,
    id: u64,
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    /// Processing seconds per audio second, by hardware slot.
    speed: [Option<f64>; 3],
}

/// Shared between the supervisor (which times jobs) and the capture loop
/// (which shows the countdown). All methods are cheap and never block on the
/// worker mutex.
pub struct Watchdog {
    state: Mutex<State>,
    settings: Mutex<WatchdogConfig>,
    next_id: AtomicU64,
    gpu_retry_notice: AtomicBool,
    /// Bits of an `f64` multiplier applied to every deadline; only tests change it.
    deadline_scale: AtomicU64,
}

impl Watchdog {
    pub fn new(settings: WatchdogConfig) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            settings: Mutex::new(settings),
            next_id: AtomicU64::new(1),
            gpu_retry_notice: AtomicBool::new(false),
            deadline_scale: AtomicU64::new(1.0_f64.to_bits()),
        })
    }

    /// Shrinks every deadline so tests can exercise a hang in milliseconds.
    #[doc(hidden)]
    pub fn scale_deadlines_for_tests(&self, factor: f64) {
        self.deadline_scale
            .store(factor.to_bits(), Ordering::SeqCst);
    }

    pub fn settings(&self) -> WatchdogConfig {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_settings(&self, settings: WatchdogConfig) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }

    /// The job being timed, if any, for the countdown.
    pub fn snapshot(&self) -> Option<Snapshot> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.job.as_ref().map(|job| Snapshot {
            phase: job.phase,
            elapsed: job.started.elapsed(),
            deadline: job.deadline,
        })
    }

    /// True once after a stuck GPU job was handed to the CPU.
    pub fn take_gpu_retry_notice(&self) -> bool {
        self.gpu_retry_notice.swap(false, Ordering::SeqCst)
    }

    pub fn announce_gpu_retry(&self) {
        self.gpu_retry_notice.store(true, Ordering::SeqCst);
    }

    pub fn observed_speed(&self, hardware: Hardware) -> Option<f64> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).speed[hardware.slot()]
    }

    /// Starts timing a job on the worker with `pid`. The returned guard ends
    /// the worker if it is still running when the deadline passes.
    pub fn guard(
        self: &Arc<Self>,
        pid: u32,
        phase: Phase,
        hardware: Hardware,
        audio: Duration,
        model_mb: u64,
    ) -> Guard {
        let settings = self.settings();
        let scale = f64::from_bits(self.deadline_scale.load(Ordering::SeqCst));
        let limit = settings.enabled.then(|| {
            deadline(
                settings,
                phase,
                hardware,
                audio,
                model_mb,
                self.observed_speed(hardware),
            )
            .mul_f64(scale)
        });
        self.start(pid, phase, hardware, audio, limit)
    }

    /// Times a job against an explicit deadline; `None` times nothing.
    fn start(
        self: &Arc<Self>,
        pid: u32,
        phase: Phase,
        hardware: Hardware,
        audio: Duration,
        limit: Option<Duration>,
    ) -> Guard {
        let fired = Arc::new(AtomicBool::new(false));
        let started = Instant::now();
        let (cancel, cancelled) = bounded::<()>(1);
        let mut id = 0;
        if let Some(limit) = limit {
            id = self.next_id.fetch_add(1, Ordering::SeqCst);
            self.state.lock().unwrap_or_else(|e| e.into_inner()).job = Some(Job {
                phase,
                started,
                deadline: limit,
                id,
            });
            let fired = Arc::clone(&fired);
            std::thread::Builder::new()
                .name("inference-watchdog".into())
                .spawn(move || {
                    if let Err(RecvTimeoutError::Timeout) = cancelled.recv_timeout(limit) {
                        fired.store(true, Ordering::SeqCst);
                        tracing::error!(
                            pid,
                            phase = phase.as_str(),
                            limit_secs = limit.as_secs(),
                            "inference worker exceeded its deadline; terminating it"
                        );
                        if let Err(error) = force_terminate_pid(pid, KILL_WAIT) {
                            tracing::warn!(pid, %error, "could not terminate stuck inference worker");
                        }
                    }
                })
                .ok();
        }
        Guard {
            watchdog: Arc::clone(self),
            cancel,
            fired,
            started,
            id,
            phase,
            hardware,
            audio,
        }
    }
}

/// Times one job. Dropping it stops the timer without ending the worker.
pub struct Guard {
    watchdog: Arc<Watchdog>,
    cancel: Sender<()>,
    fired: Arc<AtomicBool>,
    started: Instant,
    id: u64,
    phase: Phase,
    hardware: Hardware,
    audio: Duration,
}

impl Guard {
    /// The error to report when the pipe failed because the watchdog ended the worker.
    pub fn stuck(&self) -> Option<StuckError> {
        self.fired.load(Ordering::SeqCst).then(|| StuckError {
            phase: self.phase,
            hardware: self.hardware,
            seconds: self.started.elapsed().as_secs(),
        })
    }

    /// Records the speed of a finished transcription so later deadlines fit this device.
    pub fn finished(&self) {
        if self.phase != Phase::Transcribing || self.audio < Duration::from_secs(2) {
            return;
        }
        let speed = self.started.elapsed().as_secs_f64() / self.audio.as_secs_f64();
        let mut state = self
            .watchdog
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let slot = &mut state.speed[self.hardware.slot()];
        *slot = Some(match *slot {
            Some(previous) => previous * 0.7 + speed * 0.3,
            None => speed,
        });
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.cancel.try_send(());
        let mut state = self
            .watchdog
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if state.job.as_ref().is_some_and(|job| job.id == self.id) {
            state.job = None;
        }
    }
}

/// The worker did not answer in time and was ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StuckError {
    pub phase: Phase,
    pub hardware: Hardware,
    pub seconds: u64,
}

const STUCK_MARKER: &str = "speech_worker_stuck";

impl fmt::Display for StuckError {
    /// Machine-readable so it survives conversion to a string between threads.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{STUCK_MARKER}:{}:{}:{}",
            self.phase.as_str(),
            self.hardware.as_str(),
            self.seconds
        )
    }
}

impl std::error::Error for StuckError {}

impl StuckError {
    /// Finds a stuck-worker report anywhere in an error message.
    pub fn parse(message: &str) -> Option<Self> {
        let rest = &message[message.find(STUCK_MARKER)? + STUCK_MARKER.len()..];
        let mut parts = rest
            .strip_prefix(':')?
            .split(|c: char| !c.is_ascii_alphanumeric());
        Some(Self {
            phase: Phase::parse(parts.next()?)?,
            hardware: Hardware::parse(parts.next()?)?,
            seconds: parts.next()?.parse().ok()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUDIO_10S: Duration = Duration::from_secs(10);

    #[test]
    fn static_deadlines_follow_hardware_audio_and_model_size() {
        let gpu = base_deadline(Phase::Transcribing, Hardware::Gpu, AUDIO_10S, 500, None);
        let cpu = base_deadline(Phase::Transcribing, Hardware::Cpu, AUDIO_10S, 500, None);
        assert_eq!(gpu, Duration::from_secs(100));
        assert_eq!(cpu, Duration::from_secs(200));
        let long = base_deadline(
            Phase::Transcribing,
            Hardware::Gpu,
            Duration::from_secs(60),
            500,
            None,
        );
        assert_eq!(long, Duration::from_secs(600));
        let short = base_deadline(
            Phase::Transcribing,
            Hardware::Gpu,
            Duration::from_secs(1),
            500,
            None,
        );
        assert_eq!(short, Duration::from_secs(45));
        let big = base_deadline(Phase::Transcribing, Hardware::Gpu, AUDIO_10S, 6_000, None);
        assert!(
            big > gpu && big <= gpu * 4,
            "larger models get more time, capped"
        );
    }

    #[test]
    fn measured_speed_shortens_but_never_extends_the_deadline() {
        let fast = base_deadline(
            Phase::Transcribing,
            Hardware::Gpu,
            AUDIO_10S,
            500,
            Some(0.05),
        );
        assert_eq!(
            fast,
            Duration::from_secs(20),
            "a fast GPU is judged by its own speed"
        );
        let slow = base_deadline(
            Phase::Transcribing,
            Hardware::Gpu,
            AUDIO_10S,
            500,
            Some(50.0),
        );
        assert_eq!(
            slow,
            Duration::from_secs(100),
            "capped by the static deadline"
        );
        let bogus = base_deadline(
            Phase::Transcribing,
            Hardware::Gpu,
            AUDIO_10S,
            500,
            Some(f64::NAN),
        );
        assert_eq!(bogus, Duration::from_secs(100));
    }

    #[test]
    fn loading_scales_with_the_model_file() {
        assert_eq!(
            base_deadline(Phase::Loading, Hardware::Gpu, Duration::ZERO, 500, None),
            Duration::from_secs(120)
        );
        let large = base_deadline(Phase::Loading, Hardware::Gpu, Duration::ZERO, 6_000, None);
        assert_eq!(large, Duration::from_secs(750));
    }

    #[test]
    fn patience_scales_the_deadline() {
        let settings = |patience_percent| WatchdogConfig {
            enabled: true,
            patience_percent,
        };
        let at = |percent| {
            deadline(
                settings(percent),
                Phase::Transcribing,
                Hardware::Gpu,
                AUDIO_10S,
                500,
                None,
            )
        };
        assert_eq!(at(100), Duration::from_secs(100));
        assert_eq!(at(50), Duration::from_secs(50));
        assert_eq!(at(300), Duration::from_secs(300));
    }

    #[test]
    fn countdown_starts_in_the_last_seconds_only() {
        let snapshot = |elapsed| Snapshot {
            phase: Phase::Transcribing,
            elapsed: Duration::from_secs(elapsed),
            deadline: Duration::from_secs(100),
        };
        assert_eq!(snapshot(10).countdown_seconds(), None);
        assert_eq!(snapshot(80).countdown_seconds(), Some(20));
        assert_eq!(snapshot(95).countdown_seconds(), Some(5));
        let brief = Snapshot {
            phase: Phase::Transcribing,
            elapsed: Duration::from_secs(5),
            deadline: Duration::from_secs(20),
        };
        assert_eq!(
            brief.countdown_seconds(),
            None,
            "short deadlines count down in their second half"
        );
    }

    #[test]
    fn stuck_reports_survive_a_round_trip_through_text() {
        let error = StuckError {
            phase: Phase::Transcribing,
            hardware: Hardware::Auto,
            seconds: 74,
        };
        let wrapped = format!("sending PCM: {error}: broken pipe");
        assert_eq!(StuckError::parse(&wrapped), Some(error));
        assert_eq!(StuckError::parse("ordinary failure"), None);
    }

    #[test]
    fn a_worker_that_never_answers_is_ended_and_reported() {
        let child = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" })
            .args(if cfg!(windows) {
                vec!["-n", "60", "127.0.0.1"]
            } else {
                vec!["60"]
            })
            .stdout(std::process::Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return };
        let watchdog = Watchdog::new(WatchdogConfig {
            enabled: true,
            patience_percent: 100,
        });
        let started = Instant::now();
        let guard = watchdog.start(
            child.id(),
            Phase::Transcribing,
            Hardware::Gpu,
            AUDIO_10S,
            Some(Duration::from_millis(200)),
        );
        let status = child.wait().expect("child ends");
        assert!(!status.success(), "the worker was killed");
        assert!(started.elapsed() < Duration::from_secs(30));
        let stuck = guard.stuck().expect("the watchdog fired");
        assert_eq!(
            (stuck.phase, stuck.hardware),
            (Phase::Transcribing, Hardware::Gpu)
        );
    }

    #[test]
    fn a_guard_dropped_in_time_never_ends_the_worker() {
        let watchdog = Watchdog::new(WatchdogConfig {
            enabled: true,
            patience_percent: 100,
        });
        let guard = watchdog.guard(u32::MAX, Phase::Transcribing, Hardware::Gpu, AUDIO_10S, 500);
        assert!(watchdog.snapshot().is_some());
        assert!(guard.stuck().is_none());
        drop(guard);
        assert!(watchdog.snapshot().is_none());
        let off = Watchdog::new(WatchdogConfig {
            enabled: false,
            patience_percent: 100,
        });
        let guard = off.guard(u32::MAX, Phase::Transcribing, Hardware::Gpu, AUDIO_10S, 500);
        assert!(
            off.snapshot().is_none(),
            "a disabled watchdog times nothing"
        );
        assert!(guard.stuck().is_none());
    }

    #[test]
    fn finished_jobs_teach_the_device_speed() {
        let watchdog = Watchdog::new(WatchdogConfig {
            enabled: true,
            patience_percent: 100,
        });
        assert_eq!(watchdog.observed_speed(Hardware::Gpu), None);
        let guard = watchdog.guard(
            u32::MAX,
            Phase::Transcribing,
            Hardware::Gpu,
            Duration::from_secs(10),
            500,
        );
        guard.finished();
        let speed = watchdog
            .observed_speed(Hardware::Gpu)
            .expect("speed recorded");
        assert!((0.0..0.5).contains(&speed));
        assert_eq!(watchdog.observed_speed(Hardware::Cpu), None);
    }
}
