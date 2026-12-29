//! Sound output: the queue, pausing, speed and the devices.
use super::*;

/// Something that plays until it is dropped.
pub(crate) type Playing = Box<dyn std::any::Any + Send>;

#[derive(Clone)]
pub(crate) struct AudioOutput {
    pub(crate) inner: Arc<AudioInner>,
    /// Plays the same on a second device, when the settings ask for it.
    also: Option<Arc<AudioOutput>>,
    /// What is wrong with the chosen devices, as in the text catalog. Empty when nothing is.
    trouble: Arc<Mutex<&'static str>>,
}

#[derive(Clone, Copy)]
pub(crate) struct AudioFrame<'a> {
    pub(crate) generation: u64,
    pub(crate) sentence: u32,
    pub(crate) unit: u32,
    pub(crate) samples: &'a [i16],
    pub(crate) rate: u32,
}

/// Brings the pieces of one reading to the rate of a device.
struct Fitted {
    generation: u64,
    rates: (u32, u32),
    resampler: Resampler,
}

pub(crate) struct AudioInner {
    pub(crate) state: Mutex<AudioState>,
    pub(crate) changed: Condvar,
    pub(crate) stream: Mutex<Option<Playing>>,
    pub(crate) stream_epoch: AtomicU64,
    /// The last reading of which something was heard.
    pub(crate) begun: AtomicU64,
    pub(crate) rate: AtomicU64,
    fitted: Mutex<Option<Fitted>>,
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
    pub(crate) voice_preview: Option<u64>,
    /// How loud the voice is right now.
    pub(crate) rms: f32,
    /// When the last word that was handed over has left the speaker.
    heard: Option<Instant>,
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
                    rms: 0.0,
                    heard: None,
                }),
                changed: Condvar::new(),
                stream: Mutex::new(None),
                stream_epoch: AtomicU64::new(0),
                begun: AtomicU64::new(u64::MAX),
                rate: AtomicU64::new(48_000),
                fitted: Mutex::new(None),
                current_sentence: AtomicUsize::new(0),
                current_unit: AtomicUsize::new(0),
                callback_buffers: AtomicU64::new(0),
                callback_frames: AtomicU64::new(0),
                callback_contention: AtomicU64::new(0),
                callback_errors: AtomicU64::new(0),
                fatal_error: Mutex::new(None),
                fatal_reported: AtomicBool::new(false),
            }),
            also: None,
            trouble: Arc::default(),
        }
    }
    pub(crate) fn with_second() -> Self {
        Self {
            also: Some(Arc::new(Self::new())),
            ..Self::new()
        }
    }
    pub(crate) fn output_rate(&self) -> u32 {
        self.inner.rate.load(Ordering::Relaxed) as u32
    }
    pub(crate) fn open(
        &self,
        playback: &PlaybackSettings,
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
        let (stream, rate) = match &playback.only_on {
            None => {
                open_preferred_output(playback, |device| self.open_stream(device, stream_epoch))?
            }
            Some(devices) => self.open_chosen(devices, playback, generation, current)?,
        };
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.generation != generation || !current() {
            return Ok(false);
        }
        self.inner.rate.store(rate as u64, Ordering::Relaxed);
        state.max_samples = rate as usize * playback.max_buffer_seconds.clamp(1, 8) as usize;
        state.stream_open = true;
        *stream_lock = Some(stream);
        Ok(true)
    }
    /// Opens the chosen devices and no other. One that is gone does not silence the other, but the
    /// user is told.
    fn open_chosen(
        &self,
        devices: &[String],
        playback: &PlaybackSettings,
        generation: u64,
        current: &impl Fn() -> bool,
    ) -> Result<(Playing, u32)> {
        let epoch = self.inner.stream_epoch.load(Ordering::Acquire);
        self.is_in_trouble("");
        let mut here = None;
        for id in devices {
            let opened = chosen_device(id).and_then(|device| {
                let same = device.id().ok();
                match &here {
                    None => {
                        let stays = id != reader_core::config::SYSTEM_DEFAULT;
                        here = Some((self.open_one(&device, stays, epoch)?, same));
                    }
                    // The system may use the other chosen one.
                    Some((_, first)) if same.is_some() && same == *first => {}
                    Some(_) => {
                        let only = PlaybackSettings {
                            only_on: Some(vec![id.clone()]),
                            ..playback.clone()
                        };
                        if let Some(also) = &self.also {
                            also.open_here(&only, generation, current)?;
                        }
                    }
                }
                Ok(())
            });
            if let Err(error) = opened {
                tracing::warn!(%error, "a chosen sound output does not work");
                self.is_in_trouble(ONE_OUTPUT_GONE);
            }
        }
        let problem = if devices.is_empty() {
            NO_OUTPUT
        } else {
            OUTPUT_GONE
        };
        here.map(|(opened, _)| opened).ok_or_else(|| {
            self.is_in_trouble(problem);
            anyhow::anyhow!(problem)
        })
    }
    /// The same as `open`, but never with a second device, so it does not call itself forever.
    fn open_here(
        &self,
        playback: &PlaybackSettings,
        generation: u64,
        current: &dyn Fn() -> bool,
    ) -> Result<bool> {
        self.open(playback, generation, &current)
    }
    fn is_in_trouble(&self, problem: &'static str) {
        *self
            .trouble
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = problem;
    }
    pub(crate) fn trouble(&self) -> &'static str {
        *self
            .trouble
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn is_open(&self) -> bool {
        self.inner
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }
    /// Lets go of the devices in the middle of a reading, with what they had not played yet.
    fn close(&self) {
        if let Some(also) = &self.also {
            also.close();
        }
        let stream = self
            .inner
            .stream
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.inner.stream_epoch.fetch_add(1, Ordering::AcqRel);
        state.stream_open = false;
        state.queue.clear();
        drop(state);
        *self
            .inner
            .fitted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        drop(stream);
    }
    /// `stays` never lets the system move the sound to another device.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    fn open_one(&self, device: &cpal::Device, stays: bool, epoch: u64) -> Result<(Playing, u32)> {
        #[cfg(target_os = "linux")]
        if let Some(sink) = device
            .id()
            .ok()
            .filter(|id| stays && id.host() == cpal::HostId::PulseAudio)
        {
            use crate::pinned::{Pinned, CHANNELS, HEARD_AFTER};
            let rate = device.default_output_config()?.sample_rate();
            let (state, error_state) = (Arc::clone(&self.inner), Arc::clone(&self.inner));
            let about = (CHANNELS, rate, HEARD_AFTER);
            let stream = Pinned::open(
                sink.id(),
                rate,
                move |data| fill(&state, epoch, data, about, |v| v, |s| s),
                move |error| failed(&error_state, epoch, error),
            )?;
            return Ok((Box::new(stream), rate));
        }
        self.open_stream(device, epoch)
    }
    pub(crate) fn open_stream(
        &self,
        device: &cpal::Device,
        stream_epoch: u64,
    ) -> Result<(Playing, u32)> {
        use cpal::Sample;

        let supported = device
            .default_output_config()
            .context("reading default output format")?;
        let sample_format = supported.sample_format();
        #[allow(unused_mut)]
        let mut config: cpal::StreamConfig = supported.into();
        // It would queue two seconds: words would be marked long before they are heard.
        #[cfg(target_os = "linux")]
        if device
            .id()
            .is_ok_and(|id| id.host() == cpal::HostId::PulseAudio)
        {
            config.buffer_size = cpal::BufferSize::Fixed(config.sample_rate / 20);
        }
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
        Ok((Box::new(stream), rate))
    }
    /// Plays speech. Voices begin with a third of a second of silence or more, which is left out
    /// at the start of a reading, so it is heard sooner.
    pub(crate) fn push(
        &self,
        mut frame: AudioFrame<'_>,
        playback: &PlaybackSettings,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        if self.inner.begun.load(Ordering::Relaxed) != frame.generation {
            if !self.open(playback, frame.generation, &current)? {
                return Ok(());
            }
            let Some(from) = first_sound(frame.samples, frame.rate) else {
                return Ok(());
            };
            frame.samples = &frame.samples[from..];
            self.inner.begun.store(frame.generation, Ordering::Relaxed);
        }
        self.push_all(frame, playback, current)
    }
    /// Plays every sample, also silence at the start.
    pub(crate) fn push_all(
        &self,
        frame: AudioFrame<'_>,
        playback: &PlaybackSettings,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        if !self.open(playback, frame.generation, &current)? {
            return Ok(());
        }
        let Err(error) = self.push_to_all(frame, &current) else {
            return Ok(());
        };
        if playback.only_on.is_none() || !current() {
            return Err(error);
        }
        // One of the chosen devices went away. The words go on where they still can.
        tracing::warn!(%error, "opening the chosen sound outputs again");
        self.close();
        if !self.open(playback, frame.generation, &current)? {
            return Ok(());
        }
        self.push_to_all(frame, &current)
    }
    fn push_to_all(&self, frame: AudioFrame<'_>, current: &impl Fn() -> bool) -> Result<()> {
        let Some(also) = self.also.as_ref().filter(|also| also.is_open()) else {
            return self.push_here(frame, current);
        };
        // In short pieces, so both devices start together and keep pace.
        for samples in frame.samples.chunks(4_096) {
            self.push_here(AudioFrame { samples, ..frame }, current)?;
            if !also.is_open() {
                continue;
            }
            if let Err(error) = also.push_here(AudioFrame { samples, ..frame }, current) {
                tracing::warn!(%error, "the second sound output stopped");
                also.close();
                self.is_in_trouble(ONE_OUTPUT_GONE);
            }
        }
        Ok(())
    }
    /// The piece at the rate of this device. Pieces go on where the one before ended.
    fn fit(&self, frame: &AudioFrame<'_>) -> Vec<i16> {
        let mut fitted = self
            .inner
            .fitted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (generation, rates) = (frame.generation, (frame.rate, self.output_rate()));
        let mut samples = Vec::new();
        match &mut *fitted {
            // A reading that was replaced meanwhile.
            Some(old) if old.generation > generation => return samples,
            Some(old) if old.generation == generation && old.rates == rates => {}
            old => {
                if let Some(old) = old
                    .as_mut()
                    .filter(|old| old.generation == generation && old.rates.1 == rates.1)
                {
                    samples = old.resampler.finish_i16();
                }
                *old = Some(Fitted {
                    generation,
                    rates,
                    resampler: Resampler::new(rates.0, rates.1),
                });
            }
        }
        if let Some(fitted) = &mut *fitted {
            samples.extend(fitted.resampler.process_i16(frame.samples));
        }
        samples
    }
    fn push_here(&self, frame: AudioFrame<'_>, current: &impl Fn() -> bool) -> Result<()> {
        let samples = self.fit(&frame);
        let mut cursor = 0;
        while cursor < samples.len() {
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
                .min(samples.len() - cursor);
            for sample in &samples[cursor..cursor + count] {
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
        if let Some(also) = &self.also {
            also.replace(generation);
        }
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
        s.voice_preview = session_id;
        s.rms = 0.0;
        s.heard = None;
        drop(s);
        drop(previous);
        self.inner.changed.notify_all();
    }
    pub(crate) fn pause(&self, value: bool, generation: u64) {
        if let Some(also) = &self.also {
            also.pause(value, generation);
        }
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
        if let Some(also) = &self.also {
            also.finish(generation);
        }
        let rest = self
            .inner
            .fitted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_if(|fitted| fitted.generation == generation)
            .map(|mut fitted| fitted.resampler.finish_i16());
        let mut s = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.generation == generation {
            // The end of the last word, which belongs to it.
            if let Some(&last) = s.queue.back().filter(|_| s.stream_open) {
                let rest = rest.into_iter().flatten();
                s.queue
                    .extend(rest.map(|sample| TaggedSample { sample, ..last }));
            }
            s.producer_done = true;
            self.inner.changed.notify_all();
        }
    }
    pub(crate) fn wait_drained(&self, generation: u64) -> Result<()> {
        let also = self.also.as_ref().filter(|also| also.is_open());
        let here = self.wait_drained_here(generation);
        let Some(also) = also else {
            return here;
        };
        // The words were said when one of the two has said them.
        match (here, also.wait_drained_here(generation)) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Err(_)) => Err(error),
            (Err(error), _) | (_, Err(error)) => {
                tracing::warn!(%error, "one of two sound outputs failed");
                self.is_in_trouble(ONE_OUTPUT_GONE);
                Ok(())
            }
        }
    }
    fn wait_drained_here(&self, generation: u64) -> Result<()> {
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
        // The device still has some of it. Closing now would swallow a short word.
        while let Some(left) = state
            .heard
            .filter(|_| state.generation == generation)
            .and_then(|heard| heard.checked_duration_since(Instant::now()))
        {
            state = self
                .inner
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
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
                state.rms = 0.0;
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
        if let Some(also) = &self.also {
            also.stop(generation);
        }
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
        state.rms = 0.0;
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
    /// Leaves out the silence after the last word that waits, except for a short pause.
    pub(crate) fn drop_silence_at_the_end(&self) {
        if let Some(also) = &self.also {
            also.drop_silence_at_the_end();
        }
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let quiet = state.queue.iter().rev();
        let quiet = quiet.take_while(|tagged| is_quiet(tagged.sample)).count();
        let pause = self.output_rate() as usize * PAUSE_MS / 1_000;
        let rest = state.queue.len() - quiet.saturating_sub(pause);
        state.queue.truncate(rest);
    }
    pub(crate) fn preview_rms(&self, session_id: u64) -> f32 {
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.voice_preview == Some(session_id) {
            state.rms
        } else {
            0.0
        }
    }
    /// How loud the voice is right now, for the sound bars.
    pub(crate) fn rms(&self) -> f32 {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .rms
    }
}

/// The pause that stays between two pieces of live talking.
const PAUSE_MS: usize = 120;

/// Quieter than this is the silence of a voice.
fn is_quiet(sample: i16) -> bool {
    sample.unsigned_abs() <= 100
}

/// Where speech starts, with a little of what is before it for soft first letters.
fn first_sound(samples: &[i16], rate: u32) -> Option<usize> {
    const BEFORE_MS: usize = 60;
    let first = samples.iter().position(|&sample| !is_quiet(sample))?;
    Some(first.saturating_sub(rate as usize * BEFORE_MS / 1000))
}

// What the user is told about the chosen devices, as in the text catalog.
pub(crate) const NO_OUTPUT: &str = "say.no_output";
pub(crate) const OUTPUT_GONE: &str = "say.output_gone";
pub(crate) const ONE_OUTPUT_GONE: &str = "say.one_output_gone";

fn output_device(id: &str) -> Option<cpal::Device> {
    let id = id.parse::<cpal::DeviceId>().ok()?;
    let usual = reader_core::audio_devices::default_host();
    let host = if id.host() == usual.id() {
        usual
    } else {
        cpal::host_from_id(id.host()).ok()?
    };
    let mut devices = host.output_devices().ok()?;
    devices.find(|device| device.id().is_ok_and(|candidate| candidate == id))
}
fn system_output() -> Result<cpal::Device> {
    reader_core::audio_devices::default_host()
        .default_output_device()
        .context("no default audio output device")
}
/// Exactly this one: words meant for a call must not come out of the speakers instead.
fn chosen_device(id: &str) -> Result<cpal::Device> {
    if id == reader_core::config::SYSTEM_DEFAULT {
        return system_output();
    }
    output_device(id).context("the chosen sound output is not connected")
}

pub(crate) fn open_preferred_output<T>(
    playback: &PlaybackSettings,
    mut open: impl FnMut(&cpal::Device) -> Result<T>,
) -> Result<T> {
    let preferred = playback.output_device.as_deref();
    if let Some(preferred) = preferred.filter(|id| !id.trim().is_empty()) {
        match output_device(preferred).map(|device| open(&device)) {
            Some(Ok(output)) => {
                tracing::info!("using preferred playback device");
                return Ok(output);
            }
            Some(Err(error)) => {
                tracing::warn!(%error, "preferred playback device failed; trying system default")
            }
            None => tracing::info!("preferred playback device unavailable; using system default"),
        }
    }
    open(&system_output()?)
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

/// How long until `frames` that are handed over now are over. `ahead` is what the device says it has
/// before them; it may say nothing yet, so as much again is counted at least.
fn tail(ahead: Duration, frames: usize, rate: u32) -> Duration {
    let own = Duration::from_secs_f64(frames as f64 / f64::from(rate.max(1)));
    ahead.clamp(own, Duration::from_secs(3).max(own)) + own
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
    let rate = config.sample_rate;
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], info| {
                let time = info.timestamp();
                let ahead = time.playback.duration_since(time.callback);
                fill(
                    &state,
                    epoch,
                    data,
                    (channels, rate, ahead),
                    from_sample,
                    to_sample,
                );
            },
            move |error| failed(&error_state, epoch, error.to_string()),
            None,
        )
        .context("opening audio output stream")
}

/// The lock is only ever held for a moment. Giving up at once would leave a hole in a word, and
/// waiting without an end would, too.
fn soon<T>(lock: &Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    const PATIENCE: Duration = Duration::from_micros(500);
    let mut since = None;
    loop {
        if let Ok(guard) = lock.try_lock() {
            return Some(guard);
        }
        if since.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
            return None;
        }
        std::hint::spin_loop();
    }
}

/// Writes what is played next. `ahead` is how long until the first of it is heard.
fn fill<T: Copy>(
    state: &AudioInner,
    epoch: u64,
    data: &mut [T],
    (channels, rate, ahead): (usize, u32, Duration),
    from_sample: impl Fn(T) -> f32,
    to_sample: impl Fn(f32) -> T,
) {
    if state.stream_epoch.load(Ordering::Acquire) != epoch {
        for sample in data.iter_mut() {
            *sample = to_sample(0.0)
        }
        return;
    }
    if let Some(mut queue) = soon(&state.state) {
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
        let mut power = 0.0;
        if !queue.paused && !queue.queue.is_empty() {
            queue.heard = Some(Instant::now() + tail(ahead, data.len() / channels, rate));
        }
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
            power += value * value;
            for sample in frame {
                *sample = to_sample(value)
            }
        }
        queue.rms = (power / data.len().div_ceil(channels).max(1) as f32).sqrt();
        drop(queue);
    } else {
        state.callback_contention.fetch_add(1, Ordering::Relaxed);
        for sample in data.iter_mut() {
            *sample = to_sample(0.0)
        }
    }
    state.changed.notify_one();
}

/// The device stopped working, unless it only was late.
fn failed(state: &AudioInner, epoch: u64, message: String) {
    if state.stream_epoch.load(Ordering::Acquire) != epoch {
        return;
    }
    if !state
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .stream_open
        || state.stream_epoch.load(Ordering::Acquire) != epoch
    {
        return;
    }
    let recoverable = message.to_ascii_lowercase().contains("underrun")
        || message.to_ascii_lowercase().contains("overrun");
    let first = state.callback_errors.fetch_add(1, Ordering::Relaxed) == 0;
    if recoverable {
        if first {
            tracing::warn!(%message,"recoverable CPAL audio underrun")
        }
    } else {
        *state
            .fatal_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
        if !state.fatal_reported.swap(true, Ordering::Relaxed) {
            tracing::error!(%message,"fatal CPAL audio backend error")
        }
        let mut audio = state
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        audio.queue.clear();
        audio.producer_done = true;
        drop(audio);
        state.changed.notify_all();
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn the_last_word_is_heard_before_the_output_closes() {
        let (audio, soon) = (AudioOutput::new(), Duration::from_millis(120));
        let wait = |heard: Instant| {
            audio.replace(4);
            audio.finish(4);
            audio.inner.state.lock().unwrap().heard = Some(heard);
            let from = Instant::now();
            audio.wait_drained(4).unwrap();
            from.elapsed()
        };
        assert!(wait(Instant::now() + soon) >= soon - Duration::from_millis(5));
        // Stop does not wait for it.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(soon);
                audio.stop(5);
            });
            assert!(wait(Instant::now() + Duration::from_secs(20)) < Duration::from_secs(10));
        });
        let ms = Duration::from_millis;
        assert_eq!(tail(ms(0), 4_800, 48_000), ms(200));
        assert_eq!(tail(ms(500), 4_800, 48_000), ms(600));
        assert_eq!(tail(ms(60_000), 4_800, 48_000), ms(3_100));
    }

    #[test]
    fn the_silence_after_a_piece_becomes_a_short_pause() {
        let audio = AudioOutput::with_second();
        audio.inner.rate.store(1_000, Ordering::Relaxed);
        let fill = |samples: &[i16]| {
            let queue = samples.iter().map(|&sample| TaggedSample {
                sample,
                sentence: 0,
                unit: 0,
            });
            audio.inner.state.lock().unwrap().queue = queue.collect();
            audio.drop_silence_at_the_end();
            audio.queued()
        };
        let mut piece = vec![3_000; 500];
        piece.extend([20; 60]);
        assert_eq!(fill(&piece), 560, "shorter than the pause");
        piece.extend([20; 400]);
        assert_eq!(fill(&piece), 500 + PAUSE_MS);
        assert_eq!(fill(&[]), 0);
    }

    #[test]
    fn only_the_silence_before_the_first_word_is_left_out() {
        let mut voice = vec![20; 8_000];
        assert_eq!(first_sound(&voice, 24_000), None);
        voice.extend([-4_000; 100]);
        voice.extend([0; 9_000]);
        // 60 ms of what is before it stay.
        assert_eq!(first_sound(&voice, 24_000), Some(8_000 - 1_440));
        assert_eq!(first_sound(&voice[7_900..], 24_000), Some(0));
        assert_eq!(first_sound(&[i16::MIN], 24_000), Some(0));
    }
}
