//! One recording, and the short wait after the key is let go.
use super::*;

#[derive(Debug)]
pub(crate) struct Recording {
    pub(crate) session_id: u64,
    pub(crate) preview: bool,
    pub(crate) remote_stt: bool,
    pub(crate) processing_mode: ProcessingMode,
    pub(crate) worker_config: WorkerConfig,
    pub(crate) screen_context: Arc<ScreenCaptureSlot>,
    pub(crate) samples: Vec<i16>,
    pub(crate) chunks: RecordingChunks,
    pub(crate) started: Instant,
    pub(crate) stop_deadline: Option<Instant>,
    pub(crate) stop_ready: bool,
    pub(crate) countdown_shown: Option<u64>,
    /// Stop as soon as the speaker has finished instead of at the deadline.
    pub(crate) stop_when_quiet: bool,
    pub(crate) pending_limit_reached: bool,
    /// The loudest sample so far. A muted microphone sends nothing but zeros.
    pub(crate) peak: u16,
}

impl Recording {
    /// A microphone that works always sends some noise, also in a silent room.
    pub(crate) fn is_silent(&self) -> bool {
        self.peak <= 1
    }

    pub(crate) fn append_samples(&mut self, frame: &[i16]) {
        let loudest = frame.iter().map(|sample| sample.unsigned_abs()).max();
        self.peak = self.peak.max(loudest.unwrap_or(0));
        let remaining = MAX_PENDING_SAMPLES.saturating_sub(self.samples.len());
        self.samples
            .extend_from_slice(&frame[..remaining.min(frame.len())]);
    }

    pub(crate) fn capture_frame(
        &mut self,
        frame: &[i16],
        worker: &Arc<Mutex<WorkerSupervisor>>,
        cancel_generation: &Arc<AtomicU64>,
        warming: bool,
        overlay: &OverlayHandle,
    ) {
        if self.pending_limit_reached {
            return;
        }
        self.append_samples(frame);
        if self.stop_when_quiet && !self.stop_ready && speech_has_ended(&self.samples) {
            self.stop_deadline = Some(Instant::now());
        }
        if self.preview || self.remote_stt || self.processing_mode != ProcessingMode::Chunked {
            return;
        }
        if let Some(result) = self.chunks.poll(&mut self.samples) {
            match result {
                Ok((number, text)) => {
                    tracing::info!(
                        target: "smalltalkai_privacy",
                        session_id = self.session_id,
                        chunk = number,
                        transcript_chars = text.chars().count(),
                        "recording chunk transcribed"
                    );
                    overlay.set_recording_transcript(number, &text);
                }
                Err(error) => {
                    tracing::warn!(session_id = self.session_id, %error, "retrying recording chunk after stop");
                }
            }
        }
        if warming || self.stop_deadline.is_some() {
            return;
        }
        if let Some(task) = self.chunks.queue(&self.samples) {
            let session_id = self.session_id;
            let worker_config = self.worker_config.clone();
            let worker = Arc::clone(worker);
            let generation = cancel_generation.load(Ordering::SeqCst);
            let cancel_generation = Arc::clone(cancel_generation);
            std::thread::spawn(move || {
                tracing::debug!(
                    session_id,
                    samples = task.samples.len(),
                    "transcribing recording chunk"
                );
                let result = transcribe_recording_pcm(
                    &worker,
                    &worker_config,
                    &cancel_generation,
                    generation,
                    session_id,
                    &task.samples,
                    ProcessingMode::Chunked,
                );
                let _ = task.result.send(result);
            });
        }
    }

    pub(crate) fn schedule_stop(&mut self, now: Instant, milliseconds: u64) -> bool {
        if self.stop_ready {
            return false;
        }
        if self.stop_deadline.is_some() {
            return true;
        }
        self.stop_when_quiet = milliseconds <= SYLLABLE_GRACE_MS;
        if milliseconds == 0 || self.stop_when_quiet && speech_has_ended(&self.samples) {
            return false;
        }
        self.stop_deadline = Some(now + Duration::from_millis(milliseconds));
        self.countdown_shown = Some(countdown_millis(Duration::from_millis(milliseconds)));
        true
    }
}

pub(crate) fn transcribe_recording_pcm(
    worker: &Mutex<WorkerSupervisor>,
    config: &WorkerConfig,
    cancel_generation: &AtomicU64,
    generation: u64,
    session_id: u64,
    samples: &[i16],
    mode: ProcessingMode,
) -> Result<String> {
    let mut worker = worker
        .lock()
        .map_err(|_| anyhow::anyhow!("inference worker mutex poisoned"))?;
    if cancel_generation.load(Ordering::SeqCst) != generation {
        anyhow::bail!("transcription superseded before inference");
    }
    worker.replace_config(config.clone())?;
    worker.transcribe_pcm_with_mode(session_id, samples, mode)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GraceTick {
    None,
    Countdown(u64),
    Finish(u64),
}

pub(crate) fn countdown_millis(remaining: Duration) -> u64 {
    let millis = remaining.as_millis().min(u128::from(u64::MAX)) as u64;
    millis.saturating_add(249) / 250 * 250
}

pub(crate) fn advance_stop_grace(
    active: &mut Option<Recording>,
    frame_rx: &Receiver<Vec<i16>>,
    now: Instant,
) -> GraceTick {
    let Some(recording) = active.as_mut() else {
        return GraceTick::None;
    };
    let Some(deadline) = recording.stop_deadline else {
        return GraceTick::None;
    };
    if recording.stop_ready {
        return GraceTick::None;
    }
    if now >= deadline {
        while let Ok(frame) = frame_rx.try_recv() {
            recording.append_samples(&frame);
        }
        recording.stop_ready = true;
        return GraceTick::Finish(recording.session_id);
    }
    if recording.stop_when_quiet {
        return GraceTick::None;
    }
    let milliseconds = countdown_millis(deadline.duration_since(now));
    if recording.countdown_shown != Some(milliseconds) {
        recording.countdown_shown = Some(milliseconds);
        GraceTick::Countdown(milliseconds)
    } else {
        GraceTick::None
    }
}

#[derive(Debug)]
pub(crate) struct DeviceRecovery {
    pub(crate) attempt: usize,
    pub(crate) next_attempt: Instant,
    pub(crate) fallback_notice_sent: bool,
}

impl DeviceRecovery {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            attempt: 0,
            next_attempt: now + DEVICE_RETRY_DELAYS[0],
            fallback_notice_sent: false,
        }
    }

    pub(crate) fn retry(&mut self, now: Instant) -> bool {
        self.attempt += 1;
        let Some(delay) = DEVICE_RETRY_DELAYS.get(self.attempt) else {
            return false;
        };
        self.next_attempt = now + *delay;
        true
    }
}

pub(crate) fn log_audio_selection(selection: &audio::InputDeviceSelection) {
    if selection.using_default_fallback {
        tracing::warn!(
            device_id = %selection.id,
            device = %selection.label,
            "preferred microphone unavailable; using system default temporarily"
        );
    } else {
        tracing::info!(
            device_id = %selection.id,
            device = %selection.label,
            "microphone capture active"
        );
    }
}

pub(crate) fn refresh_audio_capture(
    config: &AppConfig,
    capture: &mut Option<audio::CaptureHandle>,
    capture_gain: &mut f32,
    frame_tx: &Sender<Vec<i16>>,
    audio_event_tx: &Sender<AudioEvent>,
    overlay: &OverlayHandle,
    recording_active: &Arc<AtomicBool>,
) -> Result<bool> {
    let was_using_fallback = capture
        .as_ref()
        .is_some_and(|handle| handle.selection().using_default_fallback);
    let desired = audio::resolve_input_device(&config.audio.preferred_device_id)?;
    let device_changed = capture.as_ref().is_none_or(|handle| {
        handle.selection().id != desired.id
            || handle.selection().using_default_fallback != desired.using_default_fallback
    });
    let gain_changed = (*capture_gain - config.audio.gain).abs() > f32::EPSILON;
    if !device_changed && !gain_changed {
        return Ok(false);
    }
    let next_capture = audio::start_capture(
        &config.audio.preferred_device_id,
        config.audio.gain,
        frame_tx.clone(),
        Some(overlay.waveform_cell()),
        Some(Arc::clone(recording_active)),
        Some(audio_event_tx.clone()),
    )?;
    let preferred_restored = was_using_fallback && !next_capture.selection().using_default_fallback;
    log_audio_selection(next_capture.selection());
    *capture = Some(next_capture);
    *capture_gain = config.audio.gain;
    Ok(preferred_restored)
}

pub(crate) fn audio_error_is_current(
    active_generation: Option<u64>,
    error_generation: u64,
) -> bool {
    active_generation == Some(error_generation)
}
