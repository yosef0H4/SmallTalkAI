//! Sound output: the queue, pausing, speed and the devices.
use super::*;

#[derive(Clone)]
pub(crate) struct AudioOutput {
    pub(crate) inner: Arc<AudioInner>,
}

pub(crate) struct AudioFrame<'a> {
    pub(crate) generation: u64,
    pub(crate) sentence: u32,
    pub(crate) unit: u32,
    pub(crate) samples: &'a [i16],
}

pub(crate) struct AudioInner {
    pub(crate) state: Mutex<AudioState>,
    pub(crate) changed: Condvar,
    pub(crate) stream: Mutex<Option<cpal::Stream>>,
    pub(crate) stream_epoch: AtomicU64,
    pub(crate) rate: AtomicU64,
    pub(crate) current_sentence: AtomicUsize,
    pub(crate) current_unit: AtomicUsize,
    pub(crate) callback_buffers: AtomicU64,
    pub(crate) callback_frames: AtomicU64,
    pub(crate) callback_contention: AtomicU64,
    pub(crate) callback_errors: AtomicU64,
    pub(crate) fatal_error: Mutex<Option<String>>,
    pub(crate) fatal_reported: AtomicBool,
}

pub(crate) struct AudioState {
    pub(crate) queue: VecDeque<TaggedSample>,
    pub(crate) max_samples: usize,
    pub(crate) paused: bool,
    pub(crate) generation: u64,
    pub(crate) producer_done: bool,
    pub(crate) stream_open: bool,
    pub(crate) voice_preview: Option<VoicePreview>,
}

pub(crate) struct VoicePreview {
    pub(crate) session_id: u64,
    pub(crate) rms: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct TaggedSample {
    pub(crate) sample: i16,
    pub(crate) sentence: u32,
    pub(crate) unit: u32,
}

pub(crate) fn audio_is_idle(audio: &AudioOutput) -> bool {
    let state = audio
        .inner
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.producer_done && state.queue.is_empty() && !state.paused
}

pub(crate) fn audio_is_paused(audio: &AudioOutput) -> bool {
    audio
        .inner
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .paused
}

impl AudioOutput {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(AudioInner {
                state: Mutex::new(AudioState {
                    queue: VecDeque::with_capacity(24_000 * 8),
                    max_samples: 24_000 * 8,
                    paused: false,
                    generation: 0,
                    producer_done: true,
                    stream_open: false,
                    voice_preview: None,
                }),
                changed: Condvar::new(),
                stream: Mutex::new(None),
                stream_epoch: AtomicU64::new(0),
                rate: AtomicU64::new(48_000),
                current_sentence: AtomicUsize::new(0),
                current_unit: AtomicUsize::new(0),
                callback_buffers: AtomicU64::new(0),
                callback_frames: AtomicU64::new(0),
                callback_contention: AtomicU64::new(0),
                callback_errors: AtomicU64::new(0),
                fatal_error: Mutex::new(None),
                fatal_reported: AtomicBool::new(false),
            }),
        }
    }
    pub(crate) fn output_rate(&self) -> u32 {
        self.inner.rate.load(Ordering::Relaxed) as u32
    }
    pub(crate) fn open(
        &self,
        preferred: Option<&str>,
        max_buffer_seconds: u8,
        generation: u64,
        current: &impl Fn() -> bool,
    ) -> Result<bool> {
        let mut stream_lock = self
            .inner
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.generation != generation || !current() {
            return Ok(false);
        }
        if stream_lock.is_some() {
            return Ok(true);
        }
        drop(state);
        *self
            .inner
            .fatal_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.inner.fatal_reported.store(false, Ordering::Relaxed);
        let stream_epoch = self.inner.stream_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let (stream, rate) =
            open_preferred_output(preferred, |device| self.open_stream(device, stream_epoch))?;
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.generation != generation || !current() {
            return Ok(false);
        }
        self.inner.rate.store(rate as u64, Ordering::Relaxed);
        state.max_samples = rate as usize * max_buffer_seconds.clamp(1, 8) as usize;
        state.stream_open = true;
        *stream_lock = Some(stream);
        Ok(true)
    }
    pub(crate) fn open_stream(
        &self,
        device: &cpal::Device,
        stream_epoch: u64,
    ) -> Result<(cpal::Stream, u32)> {
        use cpal::Sample;

        let supported = device
            .default_output_config()
            .context("reading default output format")?;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rate = config.sample_rate;
        let ctx = Arc::clone(&self.inner);
        let channels = config.channels as usize;
        let stream = match sample_format {
            cpal::SampleFormat::F32 => {
                build_output::<f32>(device, &config, ctx, channels, stream_epoch, |v| v, |s| s)
            }
            cpal::SampleFormat::F64 => build_output::<f64>(
                device,
                &config,
                ctx,
                channels,
                stream_epoch,
                |v| v as f32,
                f64::from,
            ),
            cpal::SampleFormat::I24 => build_output::<cpal::I24>(
                device,
                &config,
                ctx,
                channels,
                stream_epoch,
                f32::from_sample,
                |s| cpal::I24::from_sample(s.clamp(-1.0, 1.0)),
            ),
            cpal::SampleFormat::I32 => build_output::<i32>(
                device,
                &config,
                ctx,
                channels,
                stream_epoch,
                f32::from_sample,
                |s| i32::from_sample(s.clamp(-1.0, 1.0)),
            ),
            cpal::SampleFormat::I16 => build_output::<i16>(
                device,
                &config,
                ctx,
                channels,
                stream_epoch,
                |v| v as f32 / 32768.0,
                |s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16,
            ),
            cpal::SampleFormat::U16 => build_output::<u16>(
                device,
                &config,
                ctx,
                channels,
                stream_epoch,
                |v| (v as f32 - 32768.0) / 32768.0,
                |s| ((s.clamp(-1.0, 1.0) + 1.0) * 32767.5) as u16,
            ),
            other => bail!("unsupported output format: {other:?}"),
        }?;
        stream.play().context("starting audio output")?;
        Ok((stream, rate))
    }
    pub(crate) fn push(
        &self,
        frame: AudioFrame<'_>,
        playback: &PlaybackSettings,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        if !self.open(
            playback.output_device.as_deref(),
            playback.max_buffer_seconds,
            frame.generation,
            &current,
        )? {
            return Ok(());
        }
        let mut cursor = 0;
        while cursor < frame.samples.len() {
            if let Some(error) = self
                .inner
                .fatal_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
            {
                bail!("audio output failed: {error}")
            }
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while state.queue.len() >= state.max_samples
                && state.generation == frame.generation
                && current()
                && self
                    .inner
                    .fatal_error
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_none()
            {
                state = self
                    .inner
                    .changed
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            }
            if let Some(error) = self
                .inner
                .fatal_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
            {
                bail!("audio output failed: {error}")
            }
            if state.generation != frame.generation || !current() {
                return Ok(());
            }
            let count = (state.max_samples - state.queue.len())
                .min(2_048)
                .min(frame.samples.len() - cursor);
            for sample in &frame.samples[cursor..cursor + count] {
                state.queue.push_back(TaggedSample {
                    sample: *sample,
                    sentence: frame.sentence,
                    unit: frame.unit,
                });
            }
            cursor += count;
            drop(state);
            self.inner.changed.notify_one();
        }
        Ok(())
    }
    pub(crate) fn replace(&self, generation: u64) {
        self.replace_with_preview(generation, None);
    }
    pub(crate) fn replace_with_preview(&self, generation: u64, session_id: Option<u64>) {
        let mut stream = self
            .inner
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut s = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if generation < s.generation {
            return;
        }
        let previous = if s.generation != generation {
            self.inner.stream_epoch.fetch_add(1, Ordering::AcqRel);
            s.stream_open = false;
            stream.take()
        } else {
            None
        };
        s.generation = generation;
        s.queue.clear();
        s.paused = false;
        s.producer_done = false;
        s.voice_preview = session_id.map(|session_id| VoicePreview {
            session_id,
            rms: 0.0,
        });
        drop(s);
        drop(previous);
        self.inner.changed.notify_all();
    }
    pub(crate) fn pause(&self, value: bool, generation: u64) {
        let mut s = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.generation != generation {
            return;
        }
        s.paused = value;
        self.inner.changed.notify_all();
    }
    pub(crate) fn finish(&self, generation: u64) {
        let mut s = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.generation == generation {
            s.producer_done = true;
            self.inner.changed.notify_all();
        }
    }
    pub(crate) fn wait_drained(&self, generation: u64) -> Result<()> {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while state.generation == generation
            && (!state.producer_done || !state.queue.is_empty() || state.paused)
            && self
                .inner
                .fatal_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_none()
        {
            state = self
                .inner
                .changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if state.generation == generation {
            drop(state);
            let mut stream = self
                .inner
                .stream
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.generation == generation {
                self.inner.stream_epoch.fetch_add(1, Ordering::AcqRel);
                state.stream_open = false;
                state.voice_preview = None;
                drop(state);
                stream.take();
            }
        }
        if let Some(error) = self
            .inner
            .fatal_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            bail!("audio output failed: {error}")
        }
        Ok(())
    }
    pub(crate) fn stop(&self, generation: u64) {
        let mut stream = self
            .inner
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.generation = generation;
        state.queue.clear();
        state.paused = false;
        state.producer_done = true;
        state.voice_preview = None;
        self.inner.stream_epoch.fetch_add(1, Ordering::AcqRel);
        state.stream_open = false;
        *self
            .inner
            .fatal_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.inner.fatal_reported.store(false, Ordering::Relaxed);
        self.inner.changed.notify_all();
        drop(state);
        stream.take();
    }
    pub(crate) fn reset_cursor(&self) {
        self.inner.current_sentence.store(0, Ordering::Relaxed);
        self.inner.current_unit.store(0, Ordering::Relaxed);
    }
    pub(crate) fn cursor(&self) -> (usize, usize) {
        (
            self.inner.current_sentence.load(Ordering::Relaxed),
            self.inner.current_unit.load(Ordering::Relaxed),
        )
    }
    pub(crate) fn queued(&self) -> usize {
        self.inner.state.lock().unwrap().queue.len()
    }
    pub(crate) fn preview_rms(&self, session_id: u64) -> f32 {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .voice_preview
            .as_ref()
            .filter(|preview| preview.session_id == session_id)
            .map_or(0.0, |preview| preview.rms)
    }
}

pub(crate) fn open_preferred_output<T>(
    preferred: Option<&str>,
    mut open: impl FnMut(&cpal::Device) -> Result<T>,
) -> Result<T> {
    let host = reader_core::audio_devices::default_host();
    if let Some(preferred) = preferred.filter(|id| !id.trim().is_empty()) {
        let device = preferred.parse::<cpal::DeviceId>().ok().and_then(|id| {
            let alternate_host;
            let host = if id.host() == host.id() {
                &host
            } else {
                alternate_host = cpal::host_from_id(id.host()).ok()?;
                &alternate_host
            };
            host.output_devices().ok().and_then(|mut devices| {
                devices.find(|device| device.id().is_ok_and(|candidate| candidate == id))
            })
        });
        if let Some(device) = device {
            match open(&device) {
                Ok(output) => {
                    tracing::info!("using preferred playback device");
                    return Ok(output);
                }
                Err(error) => {
                    tracing::warn!(%error, "preferred playback device failed; trying system default")
                }
            }
        } else {
            tracing::info!("preferred playback device unavailable; using system default");
        }
    }
    let device = host
        .default_output_device()
        .context("no default audio output device")?;
    open(&device)
}

pub(crate) fn list_output_devices() -> Result<()> {
    let devices: Vec<_> = reader_core::audio_devices::default_host()
        .output_devices()?
        .filter_map(|device| {
            let id = reader_core::audio_devices::picker_id(&device)?;
            let name = device.description().ok()?.name().to_owned();
            Some(serde_json::json!({"id": id, "name": name}))
        })
        .collect();
    println!("{}", serde_json::to_string(&devices)?);
    Ok(())
}

pub(crate) fn build_output<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    state: Arc<AudioInner>,
    channels: usize,
    epoch: u64,
    from_sample: impl Fn(T) -> f32 + Send + Sync + Copy + 'static,
    to_sample: impl Fn(f32) -> T + Send + Sync + Copy + 'static,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + Copy,
{
    let error_state = Arc::clone(&state);
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _| {
                if state.stream_epoch.load(Ordering::Acquire) != epoch {
                    for sample in data.iter_mut() {
                        *sample = to_sample(0.0)
                    }
                    return;
                }
                if let Ok(mut queue) = state.state.try_lock() {
                    if !queue.stream_open || state.stream_epoch.load(Ordering::Acquire) != epoch {
                        for sample in data.iter_mut() {
                            *sample = to_sample(0.0)
                        }
                        return;
                    }
                    state.callback_buffers.fetch_add(1, Ordering::Relaxed);
                    state
                        .callback_frames
                        .fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
                    let measure_preview = queue.voice_preview.is_some();
                    let mut power = 0.0;
                    for frame in data.chunks_mut(channels) {
                        let value = if queue.paused {
                            0.0
                        } else if let Some(entry) = queue.queue.pop_front() {
                            state
                                .current_sentence
                                .store(entry.sentence as usize, Ordering::Relaxed);
                            state
                                .current_unit
                                .store(entry.unit as usize, Ordering::Relaxed);
                            from_sample(to_sample(entry.sample as f32 / 32768.0))
                        } else {
                            0.0
                        };
                        if measure_preview {
                            power += value * value;
                        }
                        for sample in frame {
                            *sample = to_sample(value)
                        }
                    }
                    if let Some(preview) = &mut queue.voice_preview {
                        preview.rms = (power / data.len().div_ceil(channels).max(1) as f32).sqrt();
                    }
                    drop(queue);
                } else {
                    state.callback_contention.fetch_add(1, Ordering::Relaxed);
                    for sample in data.iter_mut() {
                        *sample = to_sample(0.0)
                    }
                }
                state.changed.notify_one();
            },
            move |error| {
                if error_state.stream_epoch.load(Ordering::Acquire) != epoch {
                    return;
                }
                if !error_state
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .stream_open
                    || error_state.stream_epoch.load(Ordering::Acquire) != epoch
                {
                    return;
                }
                let message = error.to_string();
                let recoverable = message.to_ascii_lowercase().contains("underrun")
                    || message.to_ascii_lowercase().contains("overrun");
                let first = error_state.callback_errors.fetch_add(1, Ordering::Relaxed) == 0;
                if recoverable {
                    if first {
                        tracing::warn!(%message,"recoverable CPAL audio underrun")
                    }
                } else {
                    *error_state
                        .fatal_error
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
                    if !error_state.fatal_reported.swap(true, Ordering::Relaxed) {
                        tracing::error!(%message,"fatal CPAL audio backend error")
                    }
                    let mut audio = error_state
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    audio.queue.clear();
                    audio.producer_done = true;
                    drop(audio);
                    error_state.changed.notify_all();
                }
            },
            None,
        )
        .context("opening audio output stream")
}

pub(crate) fn resample(input: &[i16], input_rate: u32, output_rate: u32) -> Vec<i16> {
    if input_rate == output_rate {
        return input.to_vec();
    }
    if input.is_empty() {
        return Vec::new();
    }
    let count = (input.len() as u64 * output_rate as u64 / input_rate as u64)
        .min(output_rate as u64 * 30) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let pos = i as f64 * input_rate as f64 / output_rate as f64;
        let left = (pos.floor() as usize).min(input.len() - 1);
        let right = (left + 1).min(input.len() - 1);
        let frac = (pos - left as f64) as f32;
        let a = input[left] as f32;
        let b = input[right] as f32;
        out.push((a * (1.0 - frac) + b * frac).round() as i16)
    }
    out
}
