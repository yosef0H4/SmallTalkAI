//! Stuck-worker deadline math shared by the desktop watchdog
//! (`src/capture/watchdog.rs`) and the Android keyboard.
//!
//! This file has no crate dependencies so other crates can compile it with `#[path]`.

use std::time::Duration;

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
    pub(crate) fn parse(text: &str) -> Option<Self> {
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
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gpu => "gpu",
            Self::Cpu => "cpu",
            Self::Auto => "auto",
        }
    }
    pub(crate) fn parse(text: &str) -> Option<Self> {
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
    pub(crate) fn slot(self) -> usize {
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
