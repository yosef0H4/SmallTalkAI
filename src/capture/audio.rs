use crate::common::dictation_waveform::{rms_dbfs, smoothed_level};
use anyhow::Result;
use crossbeam_channel::Sender;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64},
    Arc,
};

pub const OUTPUT_SAMPLE_RATE: u32 = 16_000;
pub const OUTPUT_FRAME_SAMPLES: usize = 320; // 20 ms
/// Sound from just before the shortcut that belongs to the recording, so a first word
/// spoken along with the key press is complete.
pub const LEAD_IN_MS: usize = 200;

#[derive(Debug, Clone)]
pub enum AudioEvent {
    StreamError { generation: u64, error: String },
    DeviceTopologyChanged,
}

static NEXT_STREAM_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeviceInfo {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeviceSelection {
    pub id: String,
    pub label: String,
    pub using_default_fallback: bool,
}

pub fn choose_input_device_id(
    preferred_id: &str,
    default_id: Option<&str>,
    available_ids: &[&str],
) -> Option<(String, bool)> {
    if preferred_id.is_empty() {
        return default_id.map(|id| (id.to_owned(), false));
    }
    if available_ids.contains(&preferred_id) {
        return Some((preferred_id.to_owned(), false));
    }
    default_id.map(|id| (id.to_owned(), true))
}

#[derive(Debug, Clone)]
pub struct LinearResampler {
    input_rate: f64,
    output_rate: f64,
    phase: f64,
    previous: Option<f32>,
}
impl LinearResampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        assert!(input_rate > 0 && output_rate > 0);
        Self {
            input_rate: input_rate as f64,
            output_rate: output_rate as f64,
            phase: 0.0,
            previous: None,
        }
    }
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() {
            return Vec::new();
        }
        let mut source = Vec::with_capacity(input.len() + usize::from(self.previous.is_some()));
        if let Some(value) = self.previous {
            source.push(value);
        }
        source.extend_from_slice(input);
        if source.len() < 2 {
            self.previous = source.last().copied();
            return Vec::new();
        }
        let step = self.input_rate / self.output_rate;
        let mut output = Vec::with_capacity(((source.len() as f64) / step).ceil() as usize);
        while self.phase + 1.0 < source.len() as f64 {
            let left = self.phase.floor() as usize;
            let fraction = (self.phase - left as f64) as f32;
            output.push(source[left] * (1.0 - fraction) + source[left + 1] * fraction);
            self.phase += step;
        }
        self.phase -= (source.len() - 1) as f64;
        self.previous = source.last().copied();
        output
    }
}

pub fn downmix_interleaved(samples: &[f32], channels: usize) -> Vec<f32> {
    assert!(channels > 0);
    if channels == 1 {
        return samples.to_vec();
    }
    samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
        .collect()
}
pub fn f32_to_i16(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

#[derive(Debug)]
pub struct FrameAssembler {
    resampler: LinearResampler,
    channels: usize,
    gain: f32,
    frame_samples: usize,
    pending: Vec<f32>,
    pending_offset: usize,
}

#[derive(Debug)]
pub struct CapturedFrame {
    samples: Vec<i16>,
    input_rms: f32,
    clipped: bool,
}
impl FrameAssembler {
    pub fn new(input_rate: u32, channels: usize, gain: f32, frame_samples: usize) -> Self {
        Self {
            resampler: LinearResampler::new(input_rate, OUTPUT_SAMPLE_RATE),
            channels,
            gain,
            frame_samples,
            pending: Vec::new(),
            pending_offset: 0,
        }
    }
    pub fn reset(&mut self) {
        self.resampler = LinearResampler::new(self.resampler.input_rate as u32, OUTPUT_SAMPLE_RATE);
        self.pending.clear();
        self.pending_offset = 0;
    }
    pub fn push(&mut self, interleaved: &[f32]) -> Vec<CapturedFrame> {
        let mono = downmix_interleaved(interleaved, self.channels);
        let resampled = self.resampler.process(&mono);
        self.pending.extend(resampled);
        let mut frames = Vec::new();
        while self.pending.len() - self.pending_offset >= self.frame_samples {
            let end = self.pending_offset + self.frame_samples;
            let mut sum = 0.0_f64;
            let mut energy = 0.0_f64;
            let mut full_scale_samples = 0;
            let samples = self.pending[self.pending_offset..end]
                .iter()
                .map(|&sample| {
                    let input = f64::from(sample);
                    sum += input;
                    energy += input * input;
                    let amplified = sample * self.gain;
                    full_scale_samples += usize::from(sample.abs().max(amplified.abs()) >= 0.999);
                    f32_to_i16(amplified)
                })
                .collect();
            let count = self.frame_samples as f64;
            let mean = sum / count;
            // Meter the alternating signal around the input's mean. A DC bias
            // otherwise looks like steady sound even when speech goes quiet.
            let signal_power = (energy / count - mean * mean).max(0.0);
            frames.push(CapturedFrame {
                samples,
                input_rms: signal_power.sqrt() as f32,
                clipped: full_scale_samples * 100 >= self.frame_samples,
            });
            self.pending_offset = end;
        }
        if self.pending_offset == self.pending.len() {
            self.pending.clear();
            self.pending_offset = 0;
        } else if self.pending_offset >= self.frame_samples * 8 {
            self.pending.drain(..self.pending_offset);
            self.pending_offset = 0;
        }
        frames
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum InputLevelWarning {
    #[default]
    None,
    Quiet,
    Clipping,
}

// The ten three-bit waveform heights leave the two high bits for the preview
// warning. Capture can publish both values in the same atomic update.
const WARNING_SHIFT: u32 = 3 * crate::capture::overlay::overlay_model::BAR_COUNT as u32;

pub fn preview_level_warning(waveform: u32) -> Option<&'static str> {
    match waveform >> WARNING_SHIFT {
        1 => Some("quiet"),
        2 => Some("clipping"),
        _ => None,
    }
}

struct InputLevelMonitor {
    recent_rms: [f32; 60],
    frame: usize,
    frames_since_activity: usize,
    normal_hold: usize,
    last_clip: [bool; 15],
    clip_hold: usize,
}

impl Default for InputLevelMonitor {
    fn default() -> Self {
        Self {
            recent_rms: [0.0; 60],
            frame: 0,
            frames_since_activity: 0,
            normal_hold: 0,
            last_clip: [false; 15],
            clip_hold: 0,
        }
    }
}

impl InputLevelMonitor {
    fn update(&mut self, rms: f32, clipped: bool) -> InputLevelWarning {
        const ACTIVITY_RMS: f32 = 0.0008;
        const LOW_RMS: f32 = 0.01;
        const MIN_OBSERVATION_FRAMES: usize = 100;
        self.recent_rms[self.frame % self.recent_rms.len()] = rms;
        self.last_clip[self.frame % self.last_clip.len()] = clipped;
        self.frame = self.frame.wrapping_add(1);
        if (self.frames_since_activity > 0 || rms >= ACTIVITY_RMS)
            && self.frames_since_activity < MIN_OBSERVATION_FRAMES
        {
            self.frames_since_activity += 1;
        }
        self.normal_hold = if rms >= LOW_RMS {
            125
        } else {
            self.normal_hold.saturating_sub(1)
        };
        if self.last_clip.iter().filter(|&&frame| frame).count() >= 3 {
            self.clip_hold = 50;
        }
        if self.clip_hold > 0 {
            self.clip_hold -= 1;
            return InputLevelWarning::Clipping;
        }
        if self.frames_since_activity < MIN_OBSERVATION_FRAMES || self.normal_hold > 0 {
            return InputLevelWarning::None;
        }

        // Require activity with some variation, to avoid flagging pauses and
        // steady low room tone. Suppress the warning for a short period after
        // usable speech levels so a quiet syllable doesn't flash a warning.
        let (min, max, active) = self
            .recent_rms
            .iter()
            .copied()
            .filter(|&level| level >= ACTIVITY_RMS)
            .fold((f32::INFINITY, 0.0_f32, 0), |(min, max, active), level| {
                (min.min(level), max.max(level), active + 1)
            });
        if active >= 20 && (0.0015..LOW_RMS).contains(&max) && min <= max * 0.5 {
            InputLevelWarning::Quiet
        } else {
            InputLevelWarning::None
        }
    }
}

pub fn rms_level(frame: &[i16]) -> f32 {
    visualizer_level_from_rms(raw_rms(frame))
}

#[cfg(test)]
fn recording_level(rms: f32) -> AudioLevelReading {
    smooth_recording_level(rms, 0.0)
}

fn smooth_recording_level(rms: f32, previous: f32) -> AudioLevelReading {
    let dbfs = rms_dbfs(rms);
    let level = smoothed_level(dbfs, previous);
    AudioLevelReading {
        rms,
        dbfs,
        level,
        waveform: crate::capture::overlay::overlay_model::pack_waveform(level),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AudioLevelReading {
    pub rms: f32,
    pub dbfs: f32,
    pub level: f32,
    pub waveform: u32,
}

pub fn raw_rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let mean_square = frame
        .iter()
        .map(|sample| {
            let value = *sample as f32 / 32768.0;
            value * value
        })
        .sum::<f32>()
        / frame.len() as f32;
    mean_square.sqrt()
}

pub fn visualizer_level_from_rms(rms: f32) -> f32 {
    let dbfs = rms_dbfs(rms);
    // Give quiet speech room above the meter floor and keep headroom for
    // close or boosted microphones. This only changes the visual display.
    ((dbfs + 67.0) / 64.0).clamp(0.0, 1.0)
}

#[cfg(any(windows, target_os = "linux"))]
mod platform {
    use super::*;
    use anyhow::{anyhow, Context};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, Sample, SampleFormat, Stream, StreamConfig};
    use reader_core::audio_devices::{default_host, picker_id};
    use std::sync::{atomic::Ordering, Mutex};

    #[allow(dead_code)] // Held open until the capture ends.
    enum InputStream {
        Cpal(Stream),
        #[cfg(target_os = "linux")]
        Pulse(crate::capture::pulse_input::RecordStream),
    }
    pub struct CaptureHandle {
        _stream: InputStream,
        selection: InputDeviceSelection,
        generation: u64,
    }
    impl CaptureHandle {
        pub fn selection(&self) -> &InputDeviceSelection {
            &self.selection
        }
        pub fn generation(&self) -> u64 {
            self.generation
        }
    }
    fn device_label(device: &cpal::Device) -> String {
        let Ok(description) = device.description() else {
            return "<unknown>".to_owned();
        };
        #[cfg(target_os = "linux")]
        {
            if device.id().is_ok_and(|id| id.host() == cpal::HostId::Alsa) {
                if let Some(driver) = description.driver() {
                    return format!("{} — {driver}", description.name());
                }
            }
            description.name().to_owned()
        }
        #[cfg(not(target_os = "linux"))]
        {
            let extended = description.extended().next();
            extended
                .map(str::to_owned)
                .or_else(|| {
                    description
                        .driver()
                        .filter(|driver| *driver != description.name())
                        .map(|driver| format!("{} ({driver})", description.name()))
                })
                .unwrap_or_else(|| description.name().to_owned())
        }
    }

    pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>> {
        let host = default_host();
        Ok(host
            .input_devices()
            .context("enumerating input devices")?
            .filter_map(|device| {
                Some(InputDeviceInfo {
                    id: picker_id(&device)?,
                    label: device_label(&device),
                })
            })
            .collect())
    }
    fn select_device(device_contains: &str) -> Result<(cpal::Device, InputDeviceSelection)> {
        let host = default_host();
        let mut devices = host
            .input_devices()
            .context("enumerating microphones")?
            .collect::<Vec<_>>();
        let preferred_id = device_contains.parse::<cpal::DeviceId>().ok();
        if let Some(other) = preferred_id
            .as_ref()
            .filter(|id| id.host() != host.id())
            .and_then(|id| cpal::host_from_id(id.host()).ok())
        {
            if let Ok(inputs) = other.input_devices() {
                devices.extend(inputs);
            }
        }
        let default_device = host.default_input_device();
        let default_id = default_device
            .as_ref()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string());
        let preferred = if device_contains.trim().is_empty() {
            String::new()
        } else if preferred_id.is_some() {
            device_contains.to_owned()
        } else {
            let needle = device_contains.to_lowercase();
            devices
                .iter()
                .find(|device| device_label(device).to_lowercase().contains(&needle))
                .and_then(|device| device.id().ok())
                .map(|id| id.to_string())
                .unwrap_or_else(|| device_contains.to_owned())
        };
        let ids = devices
            .iter()
            .filter_map(|device| device.id().ok().map(|id| id.to_string()))
            .collect::<Vec<_>>();
        let available = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let (selected_id, using_default_fallback) =
            choose_input_device_id(&preferred, default_id.as_deref(), &available)
                .ok_or_else(|| anyhow!("no microphone found"))?;
        let device = devices
            .into_iter()
            .find(|device| device.id().is_ok_and(|id| id.to_string() == selected_id))
            .or_else(|| {
                default_device
                    .filter(|device| device.id().is_ok_and(|id| id.to_string() == selected_id))
            })
            .ok_or_else(|| anyhow!("resolved microphone disappeared during enumeration"))?;
        let label = device_label(&device);
        Ok((
            device,
            InputDeviceSelection {
                id: selected_id,
                label,
                using_default_fallback,
            },
        ))
    }
    pub fn resolve_input_device(device_contains: &str) -> Result<InputDeviceSelection> {
        select_device(device_contains).map(|(_, selection)| selection)
    }
    pub fn start_capture(
        device_contains: &str,
        gain: f32,
        tx: Sender<Vec<i16>>,
        latest_waveform: Option<Arc<AtomicU32>>,
        recording_active: Option<Arc<AtomicBool>>,
        event_tx: Option<Sender<AudioEvent>>,
    ) -> Result<CaptureHandle> {
        let (device, selection) = select_device(device_contains)?;
        let preferred_id = selection.id.clone();
        let first_attempt = start_capture_device(
            device,
            selection,
            gain,
            tx.clone(),
            latest_waveform.clone(),
            recording_active.clone(),
            event_tx.clone(),
        );
        if first_attempt.is_ok() || device_contains.trim().is_empty() {
            return first_attempt;
        }

        let (default_device, mut fallback) = select_device("")?;
        if fallback.id == preferred_id {
            return first_attempt;
        }
        fallback.using_default_fallback = true;
        start_capture_device(
            default_device,
            fallback,
            gain,
            tx,
            latest_waveform,
            recording_active,
            event_tx,
        )
        .with_context(|| "opening system default after preferred microphone failed")
    }

    fn start_capture_device(
        device: cpal::Device,
        selection: InputDeviceSelection,
        gain: f32,
        tx: Sender<Vec<i16>>,
        latest_waveform: Option<Arc<AtomicU32>>,
        recording_active: Option<Arc<AtomicBool>>,
        event_tx: Option<Sender<AudioEvent>>,
    ) -> Result<CaptureHandle> {
        let generation = NEXT_STREAM_GENERATION.fetch_add(1, Ordering::Relaxed);
        let supported = device
            .default_input_config()
            .context("reading default microphone config")?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        #[cfg(target_os = "linux")]
        let config = {
            let mut config = config;
            if device
                .id()
                .is_ok_and(|id| id.host() == cpal::HostId::PulseAudio)
            {
                // A server-sized default fragment can hold the last syllable
                // past Stop and make the meter move in bursts.
                let target = config.sample_rate / 50;
                let frames = match supported.buffer_size() {
                    cpal::SupportedBufferSize::Range { min, max } => target.clamp(*min, *max),
                    cpal::SupportedBufferSize::Unknown => target,
                };
                config.buffer_size = cpal::BufferSize::Fixed(frames.max(1));
            }
            config
        };
        let assembler = Arc::new(Mutex::new(FrameAssembler::new(
            config.sample_rate,
            config.channels as usize,
            gain,
            OUTPUT_FRAME_SAMPLES,
        )));
        let stream_context = InputStreamContext {
            assembler,
            tx,
            latest_waveform,
            recording_active,
            event_tx,
            generation,
        };
        #[cfg(target_os = "linux")]
        if let Some(stream) = open_pulse_input(&device, &config, &stream_context) {
            return Ok(CaptureHandle {
                _stream: InputStream::Pulse(stream),
                selection,
                generation,
            });
        }
        let stream = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(&device, config, stream_context)?,
            SampleFormat::F64 => build_stream::<f64>(&device, config, stream_context)?,
            SampleFormat::I16 => build_stream::<i16>(&device, config, stream_context)?,
            SampleFormat::U16 => build_stream::<u16>(&device, config, stream_context)?,
            SampleFormat::I24 => build_stream::<cpal::I24>(&device, config, stream_context)?,
            SampleFormat::I32 => build_stream::<i32>(&device, config, stream_context)?,
            other => return Err(anyhow!("unsupported microphone sample format: {other:?}")),
        };
        stream.play().context("starting microphone stream")?;
        Ok(CaptureHandle {
            _stream: InputStream::Cpal(stream),
            selection,
            generation,
        })
    }

    /// CPAL remains the way in for ALSA and for microphones this cannot open.
    #[cfg(target_os = "linux")]
    fn open_pulse_input(
        device: &cpal::Device,
        config: &StreamConfig,
        context: &InputStreamContext,
    ) -> Option<crate::capture::pulse_input::RecordStream> {
        let id = device.id().ok()?;
        if id.host() != cpal::HostId::PulseAudio {
            return None;
        }
        let mut reader = InputReader::<f32>::new(context, config.sample_rate, config.channels);
        let (events, generation) = (context.event_tx.clone(), context.generation);
        crate::capture::pulse_input::record(
            id.id(),
            config.sample_rate,
            config.channels,
            move |input| reader.push(input),
            move |error| {
                tracing::warn!(%error, "microphone stream ended");
                if let Some(events) = events {
                    let _ = events.try_send(AudioEvent::StreamError { generation, error });
                }
            },
        )
        .inspect_err(|error| tracing::warn!(%error, "opening the microphone through CPAL"))
        .ok()
    }

    struct InputStreamContext {
        assembler: Arc<Mutex<FrameAssembler>>,
        tx: Sender<Vec<i16>>,
        latest_waveform: Option<Arc<AtomicU32>>,
        recording_active: Option<Arc<AtomicBool>>,
        event_tx: Option<Sender<AudioEvent>>,
        generation: u64,
    }

    /// Turns raw input into 20 ms frames while recording, and keeps the newest sound otherwise.
    struct InputReader<T> {
        assembler: Arc<Mutex<FrameAssembler>>,
        tx: Sender<Vec<i16>>,
        latest_waveform: Option<Arc<AtomicU32>>,
        recording_active: Option<Arc<AtomicBool>>,
        converted: Vec<f32>,
        /// The newest input while nothing records. It never leaves this reader otherwise.
        lead_in: std::collections::VecDeque<T>,
        lead_in_len: usize,
        was_recording: bool,
        display_level: f32,
        level_monitor: InputLevelMonitor,
        debug_levels: bool,
        debug_frame_index: u64,
    }

    impl<T: Sample + Copy> InputReader<T>
    where
        f32: FromSample<T>,
    {
        fn new(context: &InputStreamContext, sample_rate: u32, channels: u16) -> Self {
            let lead_in_len = sample_rate as usize * channels as usize * LEAD_IN_MS / 1000;
            Self {
                assembler: Arc::clone(&context.assembler),
                tx: context.tx.clone(),
                latest_waveform: context.latest_waveform.clone(),
                recording_active: context.recording_active.clone(),
                converted: Vec::new(),
                lead_in: std::collections::VecDeque::with_capacity(lead_in_len),
                lead_in_len,
                was_recording: false,
                display_level: 0.0,
                level_monitor: InputLevelMonitor::default(),
                debug_levels: std::env::var_os("SMALLTALKAI_AUDIO_LEVEL_DEBUG").is_some(),
                debug_frame_index: 0,
            }
        }

        /// Returns whether the input belongs to a recording.
        fn push(&mut self, data: &[T]) -> bool {
            let is_recording = self
                .recording_active
                .as_ref()
                .map(|active| active.load(Ordering::Relaxed))
                .unwrap_or(true);
            if !is_recording {
                self.was_recording = false;
                let newest = &data[data.len().saturating_sub(self.lead_in_len)..];
                let excess = (self.lead_in.len() + newest.len()).saturating_sub(self.lead_in_len);
                self.lead_in.drain(..excess);
                self.lead_in.extend(newest);
                return false;
            }
            let mut assembler = self.assembler.lock().unwrap();
            if !self.was_recording {
                assembler.reset();
                self.display_level = 0.0;
                self.level_monitor = InputLevelMonitor::default();
                self.was_recording = true;
            }
            self.converted.clear();
            self.converted
                .extend(self.lead_in.drain(..).map(f32::from_sample));
            self.converted
                .extend(data.iter().copied().map(f32::from_sample));
            for frame in assembler.push(&self.converted) {
                let reading = smooth_recording_level(frame.input_rms, self.display_level);
                self.display_level = reading.level;
                if let Some(level) = &self.latest_waveform {
                    let warning = self
                        .level_monitor
                        .update(frame.input_rms * assembler.gain, frame.clipped);
                    level.store(
                        reading.waveform | ((warning as u32) << WARNING_SHIFT),
                        Ordering::Relaxed,
                    );
                }
                if self.debug_levels {
                    self.debug_frame_index = self.debug_frame_index.wrapping_add(1);
                    if self.debug_frame_index.is_multiple_of(5) {
                        eprintln!(
                            "audio_level input_rms={:.6} dbfs={:.1} mapped={:.3} bars={}",
                            reading.rms,
                            reading.dbfs,
                            reading.level,
                            crate::capture::overlay::waveform_text(reading.waveform)
                        );
                    }
                }
                let _ = self.tx.try_send(frame.samples);
            }
            true
        }
    }

    fn build_stream<T>(
        device: &cpal::Device,
        config: StreamConfig,
        context: InputStreamContext,
    ) -> Result<Stream>
    where
        T: cpal::SizedSample + Copy + Send + 'static,
        f32: FromSample<T>,
    {
        let mut reader = InputReader::<T>::new(&context, config.sample_rate, config.channels);
        Ok(device.build_input_stream(
            config,
            move |data: &[T], _| {
                reader.push(data);
            },
            move |error| {
                report_input_stream_error(context.event_tx.as_ref(), context.generation, error)
            },
            None,
        )?)
    }

    fn report_input_stream_error(
        events: Option<&Sender<AudioEvent>>,
        generation: u64,
        error: cpal::Error,
    ) {
        #[cfg(windows)]
        if error.kind() == cpal::ErrorKind::Xrun {
            // WASAPI reports a discontinuity before handing us the next packet.
            // Reopening that live stream can cause another discontinuity on startup.
            tracing::trace!(generation, "WASAPI microphone packet discontinuity");
            return;
        }

        tracing::error!(%error, "microphone stream error");
        if let Some(events) = events {
            let _ = events.try_send(AudioEvent::StreamError {
                generation,
                error: error.to_string(),
            });
        }
    }

    #[cfg(all(test, windows))]
    #[test]
    fn wasapi_discontinuity_does_not_reopen_the_microphone() {
        let (events, pending) = crossbeam_channel::bounded(2);
        report_input_stream_error(Some(&events), 7, cpal::ErrorKind::Xrun.into());
        assert!(pending.is_empty());

        report_input_stream_error(Some(&events), 7, cpal::ErrorKind::DeviceNotAvailable.into());
        assert!(matches!(
            pending.try_recv(),
            Ok(AudioEvent::StreamError { generation: 7, .. })
        ));
    }
}

#[cfg(windows)]
mod device_notifications {
    use super::AudioEvent;
    use anyhow::{anyhow, Result};
    use crossbeam_channel::{bounded, Sender};
    use std::thread::{self, JoinHandle};
    use windows::core::{implement, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eCapture, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    #[implement(IMMNotificationClient)]
    struct NotificationClient {
        events: Sender<AudioEvent>,
    }

    impl NotificationClient {
        fn changed(&self) {
            let _ = self.events.try_send(AudioEvent::DeviceTopologyChanged);
        }
    }

    impl IMMNotificationClient_Impl for NotificationClient_Impl {
        fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
            self.changed();
            Ok(())
        }

        fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
            self.changed();
            Ok(())
        }

        fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
            self.changed();
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            _: ERole,
            _: &PCWSTR,
        ) -> windows::core::Result<()> {
            if flow == eCapture {
                self.changed();
            }
            Ok(())
        }

        fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
            Ok(())
        }
    }

    pub struct DeviceNotificationGuard {
        stop: Option<std::sync::mpsc::Sender<()>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for DeviceNotificationGuard {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub fn watch_device_changes(events: Sender<AudioEvent>) -> Result<DeviceNotificationGuard> {
        let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let thread = thread::Builder::new()
            .name("audio-device-notifications".to_owned())
            .spawn(move || run_notification_thread(events, stop_rx, ready_tx))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(DeviceNotificationGuard {
                stop: Some(stop_tx),
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(anyhow!(error))
            }
            Err(_) => {
                let _ = thread.join();
                Err(anyhow!(
                    "audio device notification thread stopped during startup"
                ))
            }
        }
    }

    fn run_notification_thread(
        events: Sender<AudioEvent>,
        stop: std::sync::mpsc::Receiver<()>,
        ready: Sender<Result<(), String>>,
    ) {
        // The notification watcher owns a dedicated MTA so callback lifetime and COM cleanup
        // cannot race CPAL's stream threads.
        if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
        let result = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
            let client: IMMNotificationClient = NotificationClient { events }.into();
            unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
            let _ = ready.send(Ok(()));
            let _ = stop.recv();
            unsafe { enumerator.UnregisterEndpointNotificationCallback(&client)? };
            Ok(())
        })();
        unsafe { CoUninitialize() };
        if let Err(error) = result {
            let _ = ready.try_send(Err(error.to_string()));
        }
    }
}

#[cfg(windows)]
pub use device_notifications::{watch_device_changes, DeviceNotificationGuard};

#[cfg(target_os = "linux")]
#[derive(Default)]
struct DeviceWatch {
    stopped: AtomicBool,
    connection: std::sync::Mutex<Option<std::os::unix::net::UnixStream>>,
}

#[cfg(target_os = "linux")]
impl DeviceWatch {
    fn disconnect(&self) {
        if let Some(socket) = self.connection.lock().unwrap().take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }

    fn stopped(&self) -> bool {
        self.stopped.load(std::sync::atomic::Ordering::Acquire)
    }
}

#[cfg(target_os = "linux")]
pub struct DeviceNotificationGuard {
    watch: Arc<DeviceWatch>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
impl Drop for DeviceNotificationGuard {
    fn drop(&mut self) {
        self.watch
            .stopped
            .store(true, std::sync::atomic::Ordering::Release);
        self.watch.disconnect();
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "linux")]
pub fn watch_device_changes(events: Sender<AudioEvent>) -> Result<DeviceNotificationGuard> {
    use std::time::Duration;
    let watch = Arc::new(DeviceWatch::default());
    let shared = Arc::clone(&watch);
    let thread = std::thread::Builder::new()
        .name("audio-devices".to_owned())
        .spawn(move || {
            let mut previous = linux_input_topology_signature();
            let mut compare = || {
                let current = linux_input_topology_signature();
                if current != previous {
                    previous = current;
                    let _ = events.send(AudioEvent::DeviceTopologyChanged);
                }
            };
            let mut nodes = sound_nodes();
            while !shared.stopped() {
                let _ = crate::capture::pulse_input::wait_for_source_changes(
                    |socket| {
                        *shared.connection.lock().unwrap() = Some(socket);
                        if shared.stopped() {
                            shared.disconnect();
                        }
                    },
                    &mut compare,
                );
                shared.connection.lock().unwrap().take();
                // No sound server, or it restarted. Listing the kernel's sound devices is cheap.
                std::thread::park_timeout(Duration::from_secs(1));
                let current = sound_nodes();
                if current != nodes {
                    nodes = current;
                    compare();
                }
            }
        })?;
    Ok(DeviceNotificationGuard {
        watch,
        thread: Some(thread),
    })
}

#[cfg(target_os = "linux")]
fn sound_nodes() -> Vec<std::ffi::OsString> {
    let mut nodes = std::fs::read_dir("/dev/snd")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .collect::<Vec<_>>();
    nodes.sort();
    nodes
}

#[cfg(target_os = "linux")]
fn linux_input_topology_signature() -> (Vec<String>, Option<String>) {
    let mut ids = list_input_devices()
        .unwrap_or_default()
        .into_iter()
        .map(|device| device.id)
        .collect::<Vec<_>>();
    ids.sort();
    let default = resolve_input_device("").ok().map(|device| device.id);
    (ids, default)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub struct DeviceNotificationGuard;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn watch_device_changes(_: Sender<AudioEvent>) -> Result<DeviceNotificationGuard> {
    Ok(DeviceNotificationGuard)
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::*;
    use anyhow::bail;
    pub struct CaptureHandle;
    impl CaptureHandle {
        pub fn selection(&self) -> &InputDeviceSelection {
            unreachable!()
        }
        pub fn generation(&self) -> u64 {
            unreachable!()
        }
    }
    pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>> {
        bail!("microphone capture is not implemented for this platform")
    }
    pub fn resolve_input_device(_: &str) -> Result<InputDeviceSelection> {
        bail!("microphone capture is not implemented for this platform")
    }
    pub fn start_capture(
        _: &str,
        _: f32,
        _: Sender<Vec<i16>>,
        _: Option<Arc<AtomicU32>>,
        _: Option<Arc<AtomicBool>>,
        _: Option<Sender<AudioEvent>>,
    ) -> Result<CaptureHandle> {
        bail!("microphone capture is not implemented for this platform")
    }
}
pub use platform::{list_input_devices, resolve_input_device, start_capture, CaptureHandle};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn downmixes_stereo() {
        assert_eq!(
            downmix_interleaved(&[1.0, -1.0, 0.5, 0.5], 2),
            vec![0.0, 0.5]
        );
    }
    #[test]
    fn resamples_48k_to_16k_approximately() {
        let mut r = LinearResampler::new(48_000, 16_000);
        let out = r.process(&vec![0.25; 4_800]);
        assert!((1_599..=1_601).contains(&out.len()));
    }
    #[test]
    fn assembler_emits_fixed_frames() {
        let mut a = FrameAssembler::new(16_000, 1, 1.0, 320);
        let frames = a.push(&vec![0.5; 641]);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].samples.len(), 320);
    }
    #[test]
    fn empty_rms_is_zero() {
        assert_eq!(rms_level(&[]), 0.0);
    }

    #[test]
    fn visualizer_level_uses_dbfs_noise_floor() {
        assert_eq!(visualizer_level_from_rms(0.0001), 0.0);
        let speech = visualizer_level_from_rms(0.03);
        assert!(speech > 0.4 && speech < 1.0, "{speech}");
        assert_eq!(visualizer_level_from_rms(1.0), 1.0);
    }

    #[test]
    fn rendered_waveform_distinguishes_quiet_and_loud_speech_levels() {
        use crate::capture::overlay::waveform_for_level;

        let waveform_at_dbfs =
            |dbfs: f32| waveform_for_level(visualizer_level_from_rms(10.0_f32.powf(dbfs / 20.0)));
        assert_eq!(waveform_at_dbfs(-80.0), waveform_at_dbfs(-75.0));
        assert_ne!(waveform_at_dbfs(-75.0), waveform_at_dbfs(-57.0));
        assert_ne!(waveform_at_dbfs(-57.0), waveform_at_dbfs(-48.0));
        assert_ne!(waveform_at_dbfs(-17.0), waveform_at_dbfs(-8.0));
    }

    #[test]
    fn loudness_meter_tracks_absolute_level() {
        let quiet = recording_level(0.003);
        let speech = recording_level(0.04);
        assert!(
            quiet.level < speech.level,
            "louder audio should produce a higher level: quiet={quiet:?} speech={speech:?}"
        );
        assert_ne!(quiet.waveform, speech.waveform);
    }

    #[test]
    fn capture_gain_does_not_flatten_meter_input() {
        let mut assembler = FrameAssembler::new(16_000, 1, 10.0, 320);
        let samples = |count, amplitude: f32| {
            (0..count)
                .map(|i| 0.35 + if i % 2 == 0 { amplitude } else { -amplitude })
                .collect::<Vec<_>>()
        };
        let quiet = assembler.push(&samples(321, 0.01)).remove(0);
        let loud = assembler.push(&samples(320, 0.03)).remove(0);
        assert_eq!(quiet.samples, loud.samples);
        assert!(loud.input_rms > quiet.input_rms * 2.0);
    }

    #[test]
    fn meter_ignores_dc_bias_but_still_tracks_speech() {
        let measure = |bias: f32, amplitude: f32| {
            let mut assembler = FrameAssembler::new(16_000, 1, 1.0, 320);
            // A 500 Hz tone spans exactly ten periods per 20 ms frame.
            let samples: Vec<_> = (0..321)
                .map(|index| bias + amplitude * (std::f32::consts::TAU * index as f32 / 32.0).sin())
                .collect();
            assembler.push(&samples).remove(0)
        };
        let silence = measure(0.11, 0.0);
        let clean = measure(0.0, 0.005);
        let biased = measure(0.11, 0.005);
        assert!(silence.input_rms < 1e-6);
        assert!((clean.input_rms - biased.input_rms).abs() < 1e-6);
        assert_eq!(biased.samples[0], f32_to_i16(0.11));

        assert_eq!(recording_level(silence.input_rms).waveform, 0);
        assert_ne!(recording_level(biased.input_rms).waveform, 0);
    }

    #[test]
    fn preview_warning_requires_sustained_level_evidence() {
        let mut monitor = super::InputLevelMonitor::default();
        use super::InputLevelWarning::{Clipping, None, Quiet};
        let pattern = [0.003, 0.001, 0.006, 0.002, 0.0];
        for frame in 0..99 {
            assert!(monitor.update(pattern[frame % pattern.len()], false) == None);
        }
        assert!(monitor.update(0.003, false) == Quiet);
        assert!(monitor.update(0.06, false) == None);
        for _ in 0..120 {
            assert!(monitor.update(0.0, false) == None);
        }
        assert!(monitor.update(0.04, true) == None);
        assert!(monitor.update(0.04, true) == None);
        assert!(monitor.update(0.04, true) == Clipping);
        for _ in 0..65 {
            monitor.update(0.0, false);
        }
        assert!(monitor.update(0.0, false) == None);
    }

    #[test]
    fn preview_does_not_flag_steady_low_input_or_single_peaks() {
        let mut monitor = super::InputLevelMonitor::default();
        use super::InputLevelWarning::None;
        for frame in 0..180 {
            assert!(monitor.update(0.0025, frame == 77) == None);
        }
        assert_eq!(
            super::preview_level_warning((1 << super::WARNING_SHIFT) | 42),
            Some("quiet")
        );
        assert_eq!(
            super::preview_level_warning((2 << super::WARNING_SHIFT) | 42),
            Some("clipping")
        );
        assert_eq!(super::preview_level_warning(42), Option::None);
    }

    #[test]
    fn recording_waveform_stays_centered_and_uses_most_bar_heights() {
        use crate::capture::overlay::{waveform_for_level, waveform_text};
        let levels = [-58.0, -54.0, -48.0, -42.0, -36.0, -30.0, -24.0];
        let mut previous_center = '\0';
        for dbfs in levels {
            let reading = recording_level(10.0_f32.powf(dbfs / 20.0));
            let text = waveform_text(reading.waveform);
            assert_eq!(text, waveform_for_level(reading.level));
            let heights: Vec<_> = text.chars().collect();
            assert!(heights.iter().eq(heights.iter().rev()), "{text}");
            assert!(heights[..=4].windows(2).all(|pair| pair[0] <= pair[1]));
            assert!(heights[4] > previous_center, "{text}");
            previous_center = heights[4];
        }
        assert_eq!(recording_level(0.0).waveform, 0);
        assert_eq!(waveform_text(recording_level(1.0).waveform), "▇▇▇▇▇▇▇▇▇▇");
        let quiet: Vec<_> = waveform_text(recording_level(0.006).waveform)
            .chars()
            .collect();
        assert!(quiet[4] > quiet[0]);
    }

    #[test]
    fn waveform_rises_immediately_and_releases_gradually() {
        let peak = smooth_recording_level(0.6, 0.0);
        assert_eq!(peak.level, 1.0);
        let release = smooth_recording_level(0.0, peak.level);
        assert!(release.level > 0.0 && release.level < peak.level);
        let mut level = release.level;
        for _ in 0..12 {
            level = smooth_recording_level(0.0, level).level;
        }
        assert_eq!(smooth_recording_level(0.0, level).waveform, 0);
    }

    #[test]
    fn fixed_meter_range_distinguishes_quiet_speech_and_headroom() {
        use crate::capture::overlay::overlay_model::waveform_text;
        let waveform =
            |dbfs: f32| waveform_text(recording_level(10.0_f32.powf(dbfs / 20.0)).waveform);
        let quiet = waveform(-48.0);
        assert_eq!(quiet.chars().next(), Some('▁'));
        assert_eq!(quiet.chars().nth(4), Some('▃'));
        let speech = waveform(-20.0);
        assert_eq!(speech.chars().nth(4), Some('▇'));
        assert_eq!(speech.chars().next(), Some('▄'));
        assert_eq!(waveform(-11.0).chars().next(), Some('▆'));
        assert_eq!(waveform(-8.0), "▇▇▇▇▇▇▇▇▇▇");
        assert_eq!(waveform(-3.0), "▇▇▇▇▇▇▇▇▇▇");
    }

    #[test]
    fn preferred_microphone_falls_back_and_returns() {
        let available = ["default", "preferred"];
        assert_eq!(
            choose_input_device_id("preferred", Some("default"), &available),
            Some(("preferred".to_owned(), false))
        );
        assert_eq!(
            choose_input_device_id("preferred", Some("default"), &["default"]),
            Some(("default".to_owned(), true))
        );
        assert_eq!(
            choose_input_device_id("preferred", Some("other"), &["other", "preferred"]),
            Some(("preferred".to_owned(), false))
        );
    }

    #[test]
    fn automatic_mode_tracks_the_default() {
        assert_eq!(
            choose_input_device_id("", Some("first"), &["first", "second"]),
            Some(("first".to_owned(), false))
        );
        assert_eq!(
            choose_input_device_id("", Some("second"), &["first", "second"]),
            Some(("second".to_owned(), false))
        );
    }
}
