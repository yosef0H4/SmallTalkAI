//! Reading along: page after page of what is on the screen.
use super::*;

pub(crate) fn read_along_input(
    settings: &reader_core::config::ReadAlongSettings,
    target: &read_along_capture::Target,
) -> read_along_capture::AdvanceAction {
    match settings.action {
        reader_core::config::ReadAlongAction::Key => settings
            .sequence
            .clone()
            .map(read_along_capture::AdvanceAction::Sequence)
            .unwrap_or_else(|| {
                read_along_capture::AdvanceAction::Key(settings.advance_key.clone())
            }),
        reader_core::config::ReadAlongAction::Click => read_along_capture::AdvanceAction::Click {
            x: target.region.width / 2,
            y: target.region.height / 2,
        },
    }
}

pub(crate) fn receive_read_along<T>(
    receiver: std::sync::mpsc::Receiver<Result<T, String>>,
    current: &dyn Fn() -> bool,
) -> Result<T> {
    loop {
        anyhow::ensure!(current(), "read-along was canceled");
        match receiver.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => return result.map_err(anyhow::Error::msg),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

pub(crate) fn wait_read_along_settle(
    advanced: Instant,
    delay_ms: u16,
    current: &dyn Fn() -> bool,
) -> Result<()> {
    loop {
        anyhow::ensure!(current(), "read-along was canceled");
        let remaining = read_along::settle_remaining(delay_ms, advanced.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

pub(crate) struct ReadAlongRun {
    pub(crate) controller: read_along::Controller,
    pub(crate) target: read_along_capture::Target,
    pub(crate) app_generation: u64,
    pub(crate) settings: reader_core::config::ReadAlongSettings,
    pub(crate) prepared: Option<PreparedReadAlongPage>,
    pub(crate) next_activity: Option<ReadAlongNextActivity>,
    pub(crate) next_progress: Option<Arc<chunk_stream::Progress>>,
    pub(crate) first_advance: Option<std::sync::mpsc::Receiver<Result<Instant, String>>>,
    pub(crate) preparation: read_along::Preparation,
    pub(crate) active_stream: Option<Arc<AtomicU64>>,
}

#[derive(Clone, Serialize)]
pub(crate) struct ReadAlongNextActivity {
    pub(crate) phase: &'static str,
    #[serde(skip)]
    pub(crate) waiting_until: Option<Instant>,
}

pub(crate) struct PreparedReadAlongPage {
    pub(crate) text: String,
    pub(crate) processing_mode: ProcessingMode,
    pub(crate) first: PreparedReadAlongChunk,
    pub(crate) progress: Arc<chunk_stream::Progress>,
    pub(crate) remaining: chunk_stream::Receiver<Result<Option<PreparedReadAlongChunk>, String>>,
    pub(crate) playing_generation: Arc<AtomicU64>,
}

pub(crate) struct PreparedReadAlongChunk {
    pub(crate) unit: SpeechUnit,
    pub(crate) samples: Vec<i16>,
    pub(crate) rate: u32,
    pub(crate) route: AppConfig,
}

impl PreparedReadAlongChunk {
    fn length(&self) -> Duration {
        media_routing::length(self.samples.len(), self.rate)
    }
}

impl App {
    pub(crate) fn action_read_along(&self) -> Result<String> {
        if self.inner.read_along_active.load(Ordering::Acquire) {
            return self.action_stop_read_along();
        }
        self.start_read_along(None)
    }
    pub(crate) fn start_read_along(
        &self,
        saved_target: Option<read_along_capture::Target>,
    ) -> Result<String> {
        let config = self.inner.store.load()?;
        let repeat_revision = self.begin_repeat_action("read-along");
        let generation = self.begin_read_intent_with_pending(true)?;
        self.inner.read_along_active.store(true, Ordering::Release);
        if let Some(target) = &saved_target {
            self.complete_repeat_action(
                repeat_revision,
                repeat::RepeatPayload::ReadAlong {
                    target: target.clone(),
                },
            );
        }
        self.inner
            .activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set(generation, "selecting_region");
        if cfg!(not(windows)) || saved_target.is_some() {
            self.show_hud();
        }
        let app = self.clone();
        std::thread::spawn(move || {
            let current = || app.inner.generation.accepts(generation);
            let selected = match saved_target {
                Some(target) => target.capture(&current).map(|image| (target, image)),
                None => {
                    let _ = start_region_prewarm(&app, generation);
                    read_along_capture::Target::select(current)
                }
            };
            let (target, image) = match selected {
                Ok(selected) => selected,
                Err(error) => {
                    app.report_intent_failure(
                        generation,
                        "Read-along selection failed",
                        &error,
                        false,
                    );
                    return;
                }
            };
            let _image_cleanup = privacy::TemporaryFile(image.clone());
            if !app.inner.generation.accepts(generation) {
                return;
            }
            app.show_hud();
            app.complete_repeat_action(
                repeat_revision,
                repeat::RepeatPayload::ReadAlong {
                    target: target.clone(),
                },
            );
            let action = match config.read_along.action {
                reader_core::config::ReadAlongAction::Key => config
                    .read_along
                    .sequence
                    .clone()
                    .map(read_along_capture::AdvanceAction::Sequence)
                    .unwrap_or_else(|| {
                        read_along_capture::AdvanceAction::Key(
                            config.read_along.advance_key.clone(),
                        )
                    }),
                reader_core::config::ReadAlongAction::Click => {
                    read_along_capture::AdvanceAction::Click {
                        x: target.region.width / 2,
                        y: target.region.height / 2,
                    }
                }
            };
            if let Err(error) = target.prepare_input(&action, &current) {
                let _ = std::fs::remove_file(&image);
                app.report_intent_failure(
                    generation,
                    "Read-along input permission failed",
                    &error,
                    false,
                );
                return;
            }
            // Advance from the captured snapshot while its OCR and speech begin.
            let first_advance = config.read_along.prefetch.then(|| {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let app = app.clone();
                let target = target.clone();
                let settings = config.read_along.clone();
                std::thread::spawn(move || {
                    let current = || {
                        app.inner.generation.accepts(generation)
                            && app.inner.activity.lock().unwrap().phase != "paused"
                    };
                    let result = target
                        .advance(
                            read_along_input(&settings, &target),
                            settings.background_advance,
                            &current,
                            &|_| {},
                        )
                        .map(|_| Instant::now())
                        .map_err(|error| error.to_string());
                    let _ = tx.send(result);
                });
                rx
            });
            let text = match app.recognize_read_along_page(&target, image, generation) {
                Ok(text) if !text.trim().is_empty() => text,
                Ok(_) => {
                    let error = anyhow::anyhow!("the selected region contains no readable text");
                    app.report_intent_failure(generation, "Read-along OCR failed", &error, false);
                    return;
                }
                Err(error) => {
                    app.report_intent_failure(generation, "Read-along OCR failed", &error, false);
                    return;
                }
            };
            if let Err(error) = app.start_text_at("read-along".into(), text.clone(), generation) {
                tracing::warn!(%error, "starting read-along speech failed");
                app.report_intent_failure(generation, "Read-along start failed", &error, false);
                return;
            }
            let mut controller = read_along::Controller::new(config.read_along.retry_count);
            let read_along_generation = controller.generation();
            controller.set_current_page(read_along_generation, text_fingerprint(&text));
            controller.request_advance(read_along_generation, false, false);
            *app.inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ReadAlongRun {
                controller,
                target,
                app_generation: generation,
                settings: config.read_along.clone(),
                prepared: None,
                next_activity: None,
                next_progress: None,
                first_advance,
                preparation: read_along::Preparation::new(config.read_along.prefetch),
                active_stream: None,
            });
            if config.read_along.prefetch {
                app.start_read_along_prefetch(read_along_generation);
            }
            app.wait_for_read_along_audio(read_along_generation);
        });
        Ok("Read-along started".into())
    }
    pub(crate) fn failed_read_along_area_is_saved(&self) -> bool {
        let inactive = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none();
        let failed = self
            .inner
            .activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recover_read_along;
        let saved = self
            .inner
            .repeat_action
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .has_read_along_target();
        inactive && failed && saved
    }
    pub(crate) fn action_read_along_next(&self) -> Result<String> {
        if self.failed_read_along_area_is_saved() {
            return self.action_repeat();
        }

        if audio_is_paused(&self.inner.audio) {
            self.action_resume()?;
            return Ok("Read-along resumed".into());
        }
        let failed = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|run| run.controller.failed());
        if failed {
            self.action_resume()?;
            return Ok("Retrying the pending read-along page".into());
        }
        let decision = {
            let mut run = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let run = run.as_mut().context("read-along is not active")?;
            let generation = run.controller.generation();
            let audio_finished = audio_is_idle(&self.inner.audio);
            run.controller
                .request_advance(generation, run.settings.prefetch, audio_finished)
        };
        match decision {
            read_along::AdvanceDecision::CaptureNextPage => {
                let generation = self
                    .inner
                    .read_along
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .controller
                    .generation();
                self.start_read_along_prefetch(generation);
                Ok("Preparing the next read-along page".into())
            }
            read_along::AdvanceDecision::PromotePreparedPage => {
                let generation = self
                    .inner
                    .read_along
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .controller
                    .generation();
                self.promote_read_along_page(generation)?;
                Ok("Read-along advanced".into())
            }
            read_along::AdvanceDecision::WaitForAudio => {
                let generation = self
                    .inner
                    .read_along
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .controller
                    .generation();
                self.wait_for_read_along_audio(generation);
                Ok("Read-along will advance when the current page finishes".into())
            }
            read_along::AdvanceDecision::WaitForPreparedPage => {
                Ok("Preparing the next read-along page".into())
            }
            read_along::AdvanceDecision::PauseAfterAudio => {
                self.action_pause()?;
                Ok("Read-along paused after the current page".into())
            }
            read_along::AdvanceDecision::Ignore => bail!("read-along advance was superseded"),
        }
    }
    pub(crate) fn action_stop_read_along(&self) -> Result<String> {
        if let Some(mut run) = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            run.controller.cancel();
        }
        self.action_stop()?;
        Ok("Read-along stopped".into())
    }
    pub(crate) fn start_read_along_prefetch(&self, generation: u64) {
        let (target, settings, app_generation, first_advance, advance, cached_text) = {
            let mut state = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(run) = state.as_mut() else { return };
            if run.controller.request_prefetch(generation)
                != read_along::AdvanceDecision::CaptureNextPage
            {
                return;
            }
            run.next_activity = Some(ReadAlongNextActivity {
                phase: "advancing",
                waiting_until: None,
            });
            (
                run.target.clone(),
                run.settings.clone(),
                run.app_generation,
                run.first_advance.take(),
                run.preparation.begin_advance(),
                run.preparation.text.clone(),
            )
        };
        let app = self.clone();
        std::thread::spawn(move || {
            let current = || app.read_along_is_current(generation, app_generation);
            let result = (|| -> Result<PreparedReadAlongPage> {
                while current() && app.inner.activity.lock().unwrap().phase == "paused" {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let advancing =
                    || current() && app.inner.activity.lock().unwrap().phase != "paused";
                let waiting = std::cell::Cell::new(false);
                let show_waiting = |value| {
                    if waiting.replace(value) != value && current() {
                        if value {
                            app.set_notice(
                                "Read-along waiting for selected window".into(),
                                Duration::from_secs(3600),
                            );
                        } else if app.inner.notice.lock().unwrap().text
                            == "Read-along waiting for selected window"
                        {
                            app.set_notice(String::new(), Duration::ZERO);
                        }
                        app.show_hud();
                    }
                };
                // Input is outside processing retries: delivery can fail after a partial action.
                let advanced = if let Some(pending) = first_advance {
                    receive_read_along(pending, &current)?
                } else {
                    if advance {
                        target.advance(
                            read_along_input(&settings, &target),
                            settings.background_advance,
                            &advancing,
                            &show_waiting,
                        )?;
                    }
                    Instant::now()
                };
                let retrying = |attempt| {
                    if current() {
                        app.set_notice(
                            format!("Read-along retry {attempt}/{}", settings.retry_count),
                            Duration::from_secs(5),
                        );
                        app.show_hud();
                    }
                };
                let text = if let Some(text) = cached_text {
                    let mut state = app
                        .inner
                        .read_along
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let run = state
                        .as_mut()
                        .filter(|run| run.controller.accepts(generation))
                        .context("read-along was canceled")?;
                    anyhow::ensure!(
                        run.controller
                            .ocr_result(generation, text_fingerprint(&text))
                            == read_along::OcrDecision::Prepared,
                        "pending page was superseded"
                    );
                    text
                } else {
                    read_along::retry(
                        settings.retry_count,
                        &current,
                        || {
                            app.set_read_along_next_activity(generation, app_generation, "waiting");
                            if let Some(run) = app
                                .inner
                                .read_along
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .as_mut()
                                .filter(|run| run.controller.accepts(generation))
                            {
                                if let Some(activity) = &mut run.next_activity {
                                    activity.waiting_until = Some(
                                        advanced
                                            + Duration::from_millis(u64::from(settings.delay_ms)),
                                    );
                                }
                            }
                            wait_read_along_settle(advanced, settings.delay_ms, &current)?;
                            app.set_read_along_next_activity(
                                generation,
                                app_generation,
                                "capturing",
                            );
                            let image = target.capture(&current)?;
                            app.set_read_along_next_activity(generation, app_generation, "ocr");
                            let text =
                                app.recognize_read_along_page(&target, image, app_generation)?;
                            anyhow::ensure!(
                                !text.trim().is_empty(),
                                "no readable text in the selected region"
                            );
                            let route = app.inner.store.load()?.routed_text(
                                &text,
                                app.inner.route_language.lock().unwrap().as_deref(),
                            )?;
                            anyhow::ensure!(
                                plan_speech(&text, route.speech.processing_mode)?
                                    .iter()
                                    .any(|unit| !reader_core::launch::prepare_speech_text(
                                        &route,
                                        &unit.text,
                                        unit.starts_in_code
                                    )
                                    .trim()
                                    .is_empty()),
                                "no readable speech remains after text cleanup"
                            );
                            let mut state = app
                                .inner
                                .read_along
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let run = state
                                .as_mut()
                                .filter(|run| run.controller.accepts(generation))
                                .context("read-along was canceled")?;
                            match run
                                .controller
                                .ocr_result(generation, text_fingerprint(&text))
                            {
                                read_along::OcrDecision::Prepared => {
                                    run.preparation.text = Some(text.clone());
                                    Ok(text)
                                }
                                read_along::OcrDecision::RetryUnchanged
                                | read_along::OcrDecision::PauseAfterAudio => {
                                    bail!("the selected region did not advance to new text")
                                }
                                read_along::OcrDecision::Ignore => {
                                    bail!("pending page was superseded")
                                }
                            }
                        },
                        retrying,
                    )?
                };
                app.set_read_along_next_activity(generation, app_generation, "tts");
                let page_route = app
                    .inner
                    .store
                    .load()?
                    .routed_text(&text, app.inner.route_language.lock().unwrap().as_deref())?;
                let processing_mode = page_route.speech.processing_mode;
                let units = plan_speech(&text, processing_mode)?;
                let progress = Arc::new(chunk_stream::Progress::new(units.len()));
                if let Some(run) = app
                    .inner
                    .read_along
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_mut()
                    .filter(|run| run.controller.accepts(generation))
                {
                    run.next_progress = Some(progress.clone());
                }
                let playing_generation = Arc::new(AtomicU64::new(0));
                let mut pending = units.into_iter().enumerate();
                let first = loop {
                    let (index, unit) = pending
                        .next()
                        .context("no readable speech remains after text cleanup")?;
                    let chunk = app.prepare_read_along_chunk(
                        &page_route,
                        &unit,
                        settings.retry_count,
                        false,
                        &current,
                    )?;
                    if !chunk.samples.is_empty() {
                        progress.mark(index);
                        break chunk;
                    }
                };
                let first_length = first.length();
                let (sender, remaining) = chunk_stream::channel();
                let producer = app.clone();
                let playing = playing_generation.clone();
                let producer_progress = progress.clone();
                std::thread::spawn(move || {
                    let current = || {
                        sender.active()
                            && producer.inner.read_along_active.load(Ordering::Acquire)
                            && producer
                                .inner
                                .read_along
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .as_ref()
                                .is_some_and(|run| run.controller.accepts(generation))
                    };
                    let mut total = first_length;
                    for (index, unit) in pending {
                        if !current() {
                            return;
                        }
                        let priority = producer
                            .inner
                            .generation
                            .accepts(playing.load(Ordering::Acquire));
                        let chunk = producer
                            .prepare_read_along_chunk(
                                &page_route,
                                &unit,
                                settings.retry_count,
                                priority,
                                &current,
                            )
                            .and_then(|chunk| {
                                anyhow::ensure!(
                                    total + chunk.length() <= media_routing::LONGEST,
                                    "read-along page audio exceeds the five-minute limit"
                                );
                                Ok(chunk)
                            });
                        match chunk {
                            Ok(chunk) => {
                                if !chunk.samples.is_empty() {
                                    producer_progress.mark(index);
                                }
                                total += chunk.length();
                                if !chunk.samples.is_empty()
                                    && !sender.send(Ok(Some(chunk)), &current)
                                {
                                    return;
                                }
                            }
                            Err(error) if current() => {
                                let _ = sender.send(Err(error.to_string()), &current);
                                return;
                            }
                            Err(_) => return,
                        }
                    }
                    sender.send(Ok(None), &current);
                });
                Ok(PreparedReadAlongPage {
                    text,
                    processing_mode,
                    first,
                    progress,
                    remaining,
                    playing_generation,
                })
            })();
            let prepared = match result {
                Ok(prepared) if current() => prepared,
                Ok(_) => return,
                Err(error) if current() => {
                    app.read_along_failed(generation, app_generation, error);
                    return;
                }
                Err(_) => return,
            };
            let mut state = app
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(run) = state.as_mut().filter(|run| {
                run.app_generation == app_generation && run.controller.accepts(generation)
            }) else {
                return;
            };
            run.prepared = Some(prepared);
            run.next_activity = Some(ReadAlongNextActivity {
                phase: "ready",
                waiting_until: None,
            });
            if audio_is_idle(&app.inner.audio) {
                let decision = run.controller.audio_finished(generation);
                drop(state);
                if decision == read_along::AdvanceDecision::PromotePreparedPage {
                    if let Err(error) = app.promote_read_along_page(generation) {
                        app.read_along_failed(generation, app_generation, error);
                    }
                }
            }
        });
    }
    pub(crate) fn prepare_read_along_chunk(
        &self,
        page_route: &AppConfig,
        unit: &SpeechUnit,
        retries: u8,
        priority: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<PreparedReadAlongChunk> {
        read_along::retry(
            retries,
            current,
            || {
                let route = media_routing::unit_route(page_route, &unit.text)?;
                if reader_core::launch::prepare_speech_text(&route, &unit.text, unit.starts_in_code)
                    .trim()
                    .is_empty()
                {
                    return Ok(PreparedReadAlongChunk {
                        unit: unit.clone(),
                        samples: Vec::new(),
                        rate: 1,
                        route,
                    });
                }
                let (samples, rate) = self.inner.tts.collect(
                    &route,
                    &unit.text,
                    SynthesisOptions {
                        priority,
                        starts_in_code: unit.starts_in_code,
                        voice: &route.speech.voice,
                        speed: route.speech.speed,
                        request_id: None,
                        lifetime: None,
                        current,
                    },
                )?;
                anyhow::ensure!(!samples.is_empty(), "speech provider returned no audio");
                let chunk = PreparedReadAlongChunk {
                    unit: unit.clone(),
                    samples,
                    rate,
                    route,
                };
                anyhow::ensure!(
                    chunk.length() <= Duration::from_secs(60),
                    "one part of the page is longer than a minute"
                );
                Ok(chunk)
            },
            |attempt| {
                if current() {
                    self.set_notice(
                        format!("Read-along retry {attempt}/{retries}"),
                        Duration::from_secs(3),
                    );
                    self.show_hud();
                }
            },
        )
    }
    pub(crate) fn set_read_along_next_activity(
        &self,
        generation: u64,
        app_generation: u64,
        phase: &'static str,
    ) {
        let mut state = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(run) = state.as_mut().filter(|run| {
            run.app_generation == app_generation && run.controller.accepts(generation)
        }) {
            run.next_activity = Some(ReadAlongNextActivity {
                phase,
                waiting_until: None,
            });
        }
    }
    pub(crate) fn read_along_is_current(&self, generation: u64, app_generation: u64) -> bool {
        self.inner.generation.accepts(app_generation)
            && self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .is_some_and(|run| {
                    run.app_generation == app_generation && run.controller.accepts(generation)
                })
    }
    pub(crate) fn read_along_failed(
        &self,
        generation: u64,
        app_generation: u64,
        error: anyhow::Error,
    ) {
        let decision = {
            let mut state = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(run) = state
                .as_mut()
                .filter(|run| run.app_generation == app_generation)
            else {
                return;
            };
            if !run.controller.accepts(generation) {
                return;
            }
            run.prepared = None;
            run.next_activity = None;
            run.next_progress = None;
            run.controller.capture_failed(generation)
        };
        tracing::warn!(%error, "read-along next page failed");
        if decision == read_along::AdvanceDecision::PauseAfterAudio {
            self.finish_failed_read_along(generation, app_generation, &error.to_string());
        } else {
            // Keep current speech intact; the failed controller cannot promote a page.
            self.tell_read_along_stopped(&error.to_string());
            self.wait_for_read_along_audio(generation);
        }
    }
    /// The reason, if it is a plain one, and always that it can go on from there.
    fn tell_read_along_stopped(&self, error: &str) {
        if let Some(reason) = reader_core::trouble::of_reading(error) {
            self.set_notice(format!("{READ_ALONG_STOPPED}{reason}"), TOLD);
        }
    }
    pub(crate) fn finish_failed_read_along(
        &self,
        generation: u64,
        app_generation: u64,
        error: &str,
    ) {
        let intent = self
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.inner.generation.accepts(app_generation)
            || !state.as_ref().is_some_and(|run| {
                run.app_generation == app_generation && run.controller.accepts(generation)
            })
        {
            return;
        }
        if let Some(mut run) = state.take() {
            run.controller.cancel();
        }
        self.inner.read_along_active.store(false, Ordering::Release);
        drop(state);
        *self.inner.session.lock().unwrap() = None;
        {
            let mut activity = self.inner.activity.lock().unwrap();
            activity.set(app_generation, "idle");
            activity.recover_read_along = true;
        }
        self.tell_read_along_stopped(error);
        drop(intent);
        self.show_hud();
    }
    pub(crate) fn wait_for_read_along_audio(&self, generation: u64) {
        let app = self.clone();
        std::thread::spawn(move || {
            while app
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .is_some_and(|run| {
                    run.controller.accepts(generation) && !audio_is_idle(&app.inner.audio)
                })
            {
                std::thread::sleep(Duration::from_millis(30));
            }
            let decision = {
                let mut state = app
                    .inner
                    .read_along
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(run) = state
                    .as_mut()
                    .filter(|run| run.controller.accepts(generation))
                else {
                    return;
                };
                run.controller.audio_finished(generation)
            };
            match decision {
                read_along::AdvanceDecision::PromotePreparedPage => {
                    let _ = app.promote_read_along_page(generation);
                }
                read_along::AdvanceDecision::PauseAfterAudio => {
                    let app_generation = app
                        .inner
                        .read_along
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .as_ref()
                        .map(|run| run.app_generation);
                    if let Some(app_generation) = app_generation {
                        app.finish_failed_read_along(
                            generation,
                            app_generation,
                            "retry limit reached",
                        );
                    }
                }
                read_along::AdvanceDecision::CaptureNextPage => {
                    app.start_read_along_prefetch(generation)
                }
                _ => {}
            }
        });
    }
    pub(crate) fn promote_read_along_page(&self, generation: u64) -> Result<()> {
        let (prepared, previous_generation, fingerprint) = {
            let mut state = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let run = state.as_mut().context("read-along is not active")?;
            anyhow::ensure!(
                run.controller.accepts(generation),
                "read-along page was superseded"
            );
            let prepared = run
                .prepared
                .take()
                .context("next page speech is not ready")?;
            let fingerprint = text_fingerprint(&prepared.text);
            (prepared, run.app_generation, fingerprint)
        };
        let app_generation = self
            .inner
            .generation
            .advance_from(previous_generation)
            .context("read-along was superseded")?;
        self.inner.audio.replace(app_generation);
        let units = plan_speech(&prepared.text, prepared.processing_mode)?;
        let session = Session {
            kept: None,
            options: Default::default(),
            job_id: Uuid::new_v4().to_string(),
            generation: app_generation,
            source: "read-along".into(),
            preparation: prepared.progress.clone(),
            units,
        };
        *self
            .inner
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session);
        {
            let mut state = self
                .inner
                .read_along
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let run = state.as_mut().context("read-along was stopped")?;
            run.app_generation = app_generation;
            run.active_stream = Some(prepared.playing_generation.clone());
            run.controller.promote(generation);
            run.controller.set_current_page(generation, fingerprint);
            run.preparation = read_along::Preparation::default();
            run.next_activity = None;
            run.next_progress = None;
            run.controller.request_advance(generation, false, false);
        }
        prepared
            .playing_generation
            .store(app_generation, Ordering::Release);
        let app = self.clone();
        std::thread::spawn(move || {
            let current = || app.inner.generation.accepts(app_generation);
            let mut next = Some(prepared.first);
            let mut previous: Option<(u32, u32)> = None;
            let result = (|| -> Result<()> {
                loop {
                    let chunk = match next.take() {
                        Some(chunk) => chunk,
                        None => match prepared.remaining.receive(&current)? {
                            Some(Ok(Some(chunk))) => chunk,
                            Some(Ok(None)) => break,
                            Some(Err(error)) => bail!(error),
                            None => break,
                        },
                    };
                    let (sentence, unit) = chunk_stream::tags(&chunk.unit);
                    if let Some((prior_sentence, prior_unit)) =
                        previous.filter(|(prior, _)| *prior != sentence)
                    {
                        let rate = app.inner.audio.output_rate();
                        let silence = vec![
                            0;
                            rate as usize
                                * chunk.route.playback.sentence_gap_ms as usize
                                / 1000
                        ];
                        app.inner.audio.push(
                            AudioFrame {
                                generation: app_generation,
                                sentence: prior_sentence,
                                unit: prior_unit,
                                samples: &silence,
                                rate,
                            },
                            &chunk.route.playback,
                            current,
                        )?;
                    }
                    app.inner.audio.push(
                        AudioFrame {
                            generation: app_generation,
                            sentence,
                            unit,
                            samples: &chunk.samples,
                            rate: chunk.rate,
                        },
                        &chunk.route.playback,
                        current,
                    )?;
                    previous = Some((sentence, unit));
                }
                Ok(())
            })();
            if current() {
                app.inner.audio.finish(app_generation);
                if let Some(run) = app
                    .inner
                    .read_along
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_mut()
                    .filter(|run| run.app_generation == app_generation)
                {
                    run.active_stream = None;
                }
                if let Err(error) = result {
                    app.read_along_failed(generation, app_generation, error);
                }
            }
        });
        self.inner
            .activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set(app_generation, "playing");
        self.show_hud();
        let prefetch = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|run| run.settings.prefetch);
        if prefetch {
            self.start_read_along_prefetch(generation);
        }
        self.wait_for_read_along_audio(generation);
        Ok(())
    }
}
