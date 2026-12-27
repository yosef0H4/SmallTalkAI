//! Turns text into speech, sentence by sentence.
use super::*;

impl App {
    pub(crate) fn start_text_at(
        &self,
        source: String,
        text: String,
        generation: u64,
    ) -> Result<String> {
        self.start_text_at_with_mode(source, text, generation, None)
    }
    pub(crate) fn start_text_at_with_mode(
        &self,
        source: String,
        text: String,
        generation: u64,
        mode: Option<ProcessingMode>,
    ) -> Result<String> {
        let (config, session, sentence) = self.plan_text(source, &text, generation, mode)?;
        self.show_hud();
        let app = self.clone();
        std::thread::spawn(move || app.run_session(config, session, sentence));
        Ok(format!("Reading started · {}", text_preview(&text)))
    }
    /// Picks the voice, splits the text and makes it the current reading. `run_session` speaks it.
    pub(crate) fn plan_text(
        &self,
        source: String,
        text: &str,
        generation: u64,
        mode: Option<ProcessingMode>,
    ) -> Result<(AppConfig, Session, usize)> {
        self.show_read_phase(generation, "detecting_language");
        let mut saved = self.inner.store.load()?;
        if let Some(mode) = mode {
            saved.speech.processing_mode = mode;
        }
        let config =
            saved.routed_text(text, self.inner.route_language.lock().unwrap().as_deref())?;
        if saved.speech.selection.mode == reader_core::routing::SelectionMode::AutoDetect {
            *self.inner.route_language.lock().unwrap() = Some(config.speech.language.clone());
        }
        {
            let mut activity = self.inner.activity.lock().unwrap();
            if activity.generation == generation {
                activity.language = Some(config.speech.language.clone());
                activity.model = Path::new(&config.speech.model_dir)
                    .file_name()
                    .map(|v| v.to_string_lossy().into_owned());
                activity.runtime = Path::new(&config.speech.runtime_dir)
                    .file_name()
                    .map(|v| v.to_string_lossy().into_owned());
                activity.set(generation, "synthesizing");
            }
        }
        let units = plan_speech(text, config.speech.processing_mode)?;
        let lifecycle = self
            .inner
            .pause_lifecycle_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(
            self.inner.generation.accepts(generation),
            "reading request was superseded"
        );
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(
            self.inner.generation.accepts(generation),
            "reading request was superseded"
        );
        let first_route = if config.speech.selection.mode
            != reader_core::routing::SelectionMode::FollowKeyboard
        {
            units
                .first()
                .and_then(|unit| reader_core::language::detect(&unit.text))
                .and_then(|language| {
                    config
                        .routed(reader_core::routing::Feature::Tts, Some(&language))
                        .ok()
                })
                .unwrap_or_else(|| config.clone())
        } else {
            config.clone()
        };
        self.inner.speculative_epoch.fetch_add(1, Ordering::AcqRel);
        self.inner
            .tts
            .resolve_speculation(generation, &first_route)?;
        self.inner.read_pending.store(false, Ordering::Release);
        drop(intent);
        self.inner.audio.replace(generation);
        let job_id = Uuid::new_v4().to_string();
        let sentence = units.first().map(|u| u.sentence_index).unwrap_or(0);
        let session = Session {
            kept: None,
            job_id: job_id.clone(),
            generation,
            source: source.clone(),
            preparation: Arc::new(chunk_stream::Progress::new(units.len())),
            units,
        };
        *self.inner.session.lock().unwrap() = Some(session.clone());
        drop(lifecycle);
        Ok((config, session, sentence))
    }
    pub(crate) fn run_session(&self, config: AppConfig, session: Session, from_sentence: usize) {
        let start = Instant::now();
        let mut failure = None;
        let mut lead = config.playback.lead_ms;
        let first_unit = session
            .units
            .iter()
            .position(|unit| unit.sentence_index >= from_sentence)
            .unwrap_or(session.units.len());
        for index in first_unit..session.units.len() {
            let unit = &session.units[index];
            if !self.inner.generation.accepts(session.generation) {
                break;
            }
            let unit_config = match media_routing::unit_route(&config, &unit.text) {
                Ok(config) => config,
                Err(error) => {
                    failure = Some(error.to_string());
                    break;
                }
            };
            if reader_core::launch::prepare_speech_text(
                &unit_config,
                &unit.text,
                unit.starts_in_code,
            )
            .trim()
            .is_empty()
            {
                continue;
            }
            {
                let mut activity = self.inner.activity.lock().unwrap();
                if activity.generation == session.generation {
                    activity.language = Some(unit_config.speech.language.clone());
                    activity.model = Path::new(&unit_config.speech.model_dir)
                        .file_name()
                        .map(|v| v.to_string_lossy().into_owned());
                    activity.runtime = Path::new(&unit_config.speech.runtime_dir)
                        .file_name()
                        .map(|v| v.to_string_lossy().into_owned());
                }
            }
            self.inner
                .tts
                .desktop_priority_waiters
                .fetch_add(1, Ordering::AcqRel);
            let _desktop_priority = DesktopTtsPriority(&self.inner.tts.desktop_priority_waiters);
            if lead > 0 {
                if let Err(error) = self.push_silence(&config, &session, unit, lead) {
                    failure = Some(error.to_string());
                    break;
                }
                lead = 0;
            }
            if let Err(error) = self.speak_unit(&unit_config, &session, unit) {
                if self.inner.generation.accepts(session.generation) {
                    failure = Some(error.to_string())
                };
                break;
            }
            if !self.inner.generation.accepts(session.generation) {
                break;
            }
            session.preparation.mark(index);
            if let Err(error) = reading_hint::record(&unit_config) {
                tracing::debug!(%error, "could not save last voice route");
            }
            if session
                .units
                .get(index + 1)
                .is_some_and(|next| next.sentence_index != unit.sentence_index)
            {
                let gap = config.playback.sentence_gap_ms;
                if let Err(error) = self.push_silence(&config, &session, unit, gap) {
                    failure = Some(error.to_string());
                    break;
                }
            }
        }
        let whole = failure.is_none() && self.inner.generation.accepts(session.generation);
        if let Some(phrase) = session.kept.as_ref().filter(|_| whole) {
            if let Err(error) = phrase.finish() {
                tracing::debug!(%error, "the sentence was not kept");
            }
        }
        self.inner.audio.finish(session.generation);
        if let Err(error) = self.inner.audio.wait_drained(session.generation) {
            failure = Some(error.to_string())
        }
        if self.inner.generation.accepts(session.generation) {
            let mut current = self.inner.session.lock().unwrap();
            if current
                .as_ref()
                .is_some_and(|active| active.generation == session.generation)
            {
                *current = None;
            }
        }
        if self.inner.generation.accepts(session.generation) {
            self.inner.activity.lock().unwrap().set(
                session.generation,
                if failure.is_some() { "error" } else { "idle" },
            );
        }
        if let Some(error) = failure.filter(|_| self.inner.generation.accepts(session.generation)) {
            let message = if config.privacy.hide_text_in_notifications {
                "Reading stopped".to_owned()
            } else {
                format!("Reading stopped: {error}")
            };
            self.set_notice(message, Duration::from_secs(4));
            self.show_hud();
            tracing::error!(%error,"reading session failed");
        }
        self.clear_clipboard_read_generation(session.generation);
        if self.inner.generation.accepts(session.generation) {
            self.schedule_unload(config.playback.keep_warm_seconds, session.generation);
        } else {
            self.schedule_idle_lease_if_current();
        }
        tracing::info!(elapsed_ms=start.elapsed().as_millis(),source=%session.source,generation=session.generation,"reading producer finished");
    }
    /// Speaks one part of a text, from its kept sound if there is one.
    fn speak_unit(&self, config: &AppConfig, session: &Session, unit: &SpeechUnit) -> Result<()> {
        let part = session.kept.as_ref().map(|phrase| {
            let text =
                reader_core::launch::prepare_speech_text(config, &unit.text, unit.starts_in_code);
            phrase.part(config, &text)
        });
        let Some(part) = part else {
            return self
                .inner
                .tts
                .synthesize(self, config, session, unit, |_, _| {});
        };
        if let Some((samples, rate)) = reader_core::phrases::load(&part) {
            return self.play_samples(config, session, unit, &samples, rate);
        }
        // When an online voice fails, another one may speak, but that one is not kept.
        let mut only = config.clone();
        only.speech.fallback_to_local = false;
        let mut made = (Vec::new(), 0);
        let tts = &self.inner.tts;
        let spoken = tts.synthesize(self, &only, session, unit, |samples, rate| {
            made.0.extend_from_slice(samples);
            made.1 = rate;
        });
        if spoken.is_err()
            && made.1 == 0
            && config.speech.fallback_to_local
            && matches!(
                config.speech.provider,
                SpeechProvider::OpenAiCompatible { .. }
            )
        {
            return tts.synthesize(self, config, session, unit, |_, _| {});
        }
        spoken?;
        if made.1 > 0 && self.inner.generation.accepts(session.generation) {
            if let Err(error) = reader_core::phrases::store(&part, &made.0, made.1) {
                tracing::debug!(%error, "the sentence was not kept");
            }
        }
        Ok(())
    }
    /// Plays a piece of speech as part of the current reading.
    pub(crate) fn play_samples(
        &self,
        config: &AppConfig,
        session: &Session,
        unit: &SpeechUnit,
        samples: &[i16],
        rate: u32,
    ) -> Result<()> {
        let current = || self.inner.generation.accepts(session.generation);
        let audio = &self.inner.audio;
        if !audio.open(&config.playback, session.generation, &current)? {
            return Ok(());
        }
        let samples = resample(samples, rate, audio.output_rate());
        let (sentence, unit) = chunk_stream::tags(unit);
        audio.push(
            AudioFrame {
                generation: session.generation,
                sentence,
                unit,
                samples: &samples,
            },
            &config.playback,
            current,
        )?;
        if !samples.is_empty() && current() {
            let mut activity = self.inner.activity.lock().unwrap();
            if activity.generation == session.generation {
                if activity.phase == "paused" {
                    activity.before_pause = "reading";
                } else {
                    activity.set(session.generation, "reading");
                }
            }
        }
        Ok(())
    }
    fn push_silence(
        &self,
        config: &AppConfig,
        session: &Session,
        unit: &SpeechUnit,
        milliseconds: u16,
    ) -> Result<()> {
        let samples = self.inner.audio.output_rate() as usize * usize::from(milliseconds) / 1000;
        if samples == 0 {
            return Ok(());
        }
        let (sentence, unit) = chunk_stream::tags(unit);
        self.inner.audio.push_all(
            AudioFrame {
                generation: session.generation,
                sentence,
                unit,
                samples: &vec![0; samples],
            },
            &config.playback,
            || self.inner.generation.accepts(session.generation),
        )
    }
    pub(crate) fn schedule_unload(&self, seconds: u16, generation: u64) {
        self.unload_after(Duration::from_secs(u64::from(seconds)), generation);
    }
    fn unload_after(&self, wait: Duration, generation: u64) {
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
        if !self.inner.generation.accepts(generation) {
            return;
        }
        let Some(incarnation) = self.idle_worker_incarnation() else {
            return;
        };
        let lease = self.inner.idle_lease_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let deadline = Instant::now() + wait;
        *self
            .inner
            .idle_deadline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(deadline);
        let worker = Arc::clone(&self.inner);
        self.inner.idle_timer.schedule(deadline, move || {
            if worker.idle_lease_epoch.load(Ordering::Acquire) != lease {
                return;
            }
            if let Some(wait) = worker.tts.kept_for_window() {
                App { inner: worker }.unload_after(wait, generation);
                return;
            }
            let lifecycle = worker
                .pause_lifecycle_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let intent = worker
                .intent_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if worker.idle_lease_epoch.load(Ordering::Acquire) != lease {
                return;
            }
            #[cfg(target_os = "linux")]
            let no_clipboard_owner = worker
                .clipboard_owner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_none();
            #[cfg(not(target_os = "linux"))]
            let no_clipboard_owner = true;
            let retired = worker.tts.retire_if(Some(&incarnation), || {
                worker.generation.accepts(generation)
                    && worker.idle_lease_epoch.load(Ordering::Acquire) == lease
                    && !worker.read_pending.load(Ordering::Acquire)
                    && audio_is_idle(&worker.audio)
                    && worker
                        .session
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .is_none()
                    && !server_tts_in_use(&worker)
                    && worker.drafts.lock().unwrap().is_empty()
                    && worker.capture_kill.lock().unwrap().is_none()
                    && no_clipboard_owner
            });
            drop(intent);
            drop(lifecycle);
            if matches!(retired, Ok(true)) {
                worker.idle_lease_epoch.fetch_add(1, Ordering::AcqRel);
                *worker.idle_deadline.lock().unwrap() = None;
                write_device_report("Stopped · lease expired", false);
                App {
                    inner: Arc::clone(&worker),
                }
                .show_hud();
            } else if let Err(error) = retired {
                tracing::warn!(%error,"idle voice worker cleanup failed");
            } else {
                let mut deadline = worker.idle_deadline.lock().unwrap();
                if worker.idle_lease_epoch.load(Ordering::Acquire) == lease {
                    *deadline = None;
                }
            }
        });
        drop(intent);
        drop(lifecycle);
    }
    pub(crate) fn schedule_idle_lease_if_current(&self) {
        self.schedule_configured_unload(self.inner.generation.current());
    }
    pub(crate) fn schedule_configured_unload(&self, generation: u64) {
        if let Ok(config) = self.inner.store.load() {
            self.schedule_unload(config.playback.keep_warm_seconds, generation);
        }
    }
    pub(crate) fn schedule_paused_release(&self, generation: u64, lease: u64) {
        let inner = Arc::clone(&self.inner);
        let incarnation = inner.tts.incarnation();
        let timeout = inner
            .store
            .load()
            .map(|config| config.playback.keep_warm_seconds)
            .unwrap_or(300);
        self.inner.pause_timer.schedule(
            Instant::now() + Duration::from_secs(u64::from(timeout)),
            move || {
                let lifecycle = inner
                    .pause_lifecycle_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if inner.pause_lease_epoch.load(Ordering::Acquire) != lease
                    || !inner.generation.accepts(generation)
                {
                    return;
                }
                let mut session = inner
                    .session
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(mut preserved) = session.clone() else {
                    return;
                };
                if preserved.generation != generation {
                    return;
                }
                let intent = inner
                    .intent_gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(next_generation) = inner.generation.advance_from(generation) else {
                    return;
                };
                drop(intent);
                preserved.generation = next_generation;
                inner.audio.stop(next_generation);
                if !inner.generation.accepts(next_generation) {
                    return;
                }
                inner.audio.pause(true, next_generation);
                *session = Some(preserved);
                inner
                    .paused_restart_generation
                    .store(next_generation, Ordering::Release);
                drop(session);
                drop(lifecycle);
                if let Some(incarnation) = incarnation {
                    release_paused_worker(inner, incarnation, next_generation, lease);
                }
            },
        );
    }
    pub(crate) fn file_speech_route(&self, input: &str) -> Result<(String, AppConfig)> {
        anyhow::ensure!(
            std::fs::metadata(input)?.len() <= MAX_TEXT_BYTES as u64,
            "Text file exceeds limit"
        );
        let text = std::fs::read_to_string(input)?;
        let saved = self.inner.store.load()?;
        let language =
            if saved.speech.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard {
                query_keyboard_language().ok()
            } else {
                None
            };
        let config = saved.routed_text(&text, language.as_deref())?;
        Ok((text, config))
    }
    pub(crate) fn play_file(
        &self,
        input: &str,
        processing_mode: Option<ProcessingMode>,
    ) -> Result<LocalReply> {
        let (text, mut config) = self.file_speech_route(input)?;
        if let Some(mode) = processing_mode {
            config.speech.processing_mode = mode;
        }
        self.play_text(&text, config, self.inner.generation.current(), None)
    }
    pub(crate) fn play_text(
        &self,
        text: &str,
        config: AppConfig,
        generation: u64,
        preview_id: Option<u64>,
    ) -> Result<LocalReply> {
        let playback = config.playback.clone();
        let audio = &self.inner.audio;
        audio.replace_with_preview(generation, preview_id);
        let current = || self.inner.generation.accepts(generation);
        let generated = synthesize_media_units(
            &self.inner.tts,
            config.clone(),
            text,
            MediaOptions {
                voice: None,
                speed: config.speech.speed,
                max_samples: media_routing::MAX_SAMPLES,
                request_id: None,
                lifetime: None,
                current: &current,
            },
            |_, pcm, rate| {
                if !pcm.is_empty() && audio.open(&playback, generation, &current)? {
                    let samples = resample(pcm, rate, audio.output_rate());
                    audio.push(
                        AudioFrame {
                            generation,
                            sentence: 0,
                            unit: 0,
                            samples: &samples,
                        },
                        &playback,
                        current,
                    )?;
                }
                Ok(())
            },
        );
        audio.finish(generation);
        let played = audio.wait_drained(generation);
        generated?;
        played?;
        Ok(LocalReply::ok("Playback complete"))
    }
}
