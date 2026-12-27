//! The program that reads text in pictures.
use super::*;

pub(crate) struct OcrWorker {
    pub(crate) child: Child,
    pub(crate) input: ChildStdin,
    pub(crate) output: BufReader<ChildStdout>,
    pub(crate) fingerprint: String,
    pub(crate) events: model_events::ModelEvents,
    pub(crate) model_id: String,
    pub(crate) runtime_id: String,
    pub(crate) language: String,
    pub(crate) native: bool,
    pub(crate) loaded: bool,
}

impl Drop for OcrWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.native {
            self.events.record(
                "ocr",
                &self.model_id,
                &self.runtime_id,
                &self.language,
                if self.loaded {
                    "unloaded"
                } else {
                    "loading_canceled"
                },
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OcrCacheDecision {
    PreserveForCapture,
    RetainUntilIdle,
}

pub(crate) fn ocr_cache_decision(preserve_for_capture: bool) -> OcrCacheDecision {
    if preserve_for_capture {
        OcrCacheDecision::PreserveForCapture
    } else {
        OcrCacheDecision::RetainUntilIdle
    }
}

pub(crate) fn with_ocr_worker<T>(
    app: &App,
    config: &AppConfig,
    max_image_pixels: u32,
    is_copy: bool,
    prewarm: (bool, Option<&AtomicU64>),
    current: impl Fn() -> bool,
    operation: impl FnOnce(&mut OcrWorker) -> Result<T>,
) -> Result<T> {
    let (preserve_for_capture, prewarm_marker) = prewarm;
    let _serial = app
        .inner
        .ocr_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(
        current() && !app.inner.shutdown.load(Ordering::Acquire),
        "OCR request was canceled"
    );
    let capture = data_dir().join("capture");
    std::fs::create_dir_all(&capture)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&capture, std::fs::Permissions::from_mode(0o700))?;
    }
    let allowed = capture
        .canonicalize()
        .context("private capture directory is unavailable")?;
    let provider = match config.ocr.provider {
        reader_core::OcrProvider::LocalPaddle => "local_paddle",
        _ => "openai_compatible",
    };
    let device = config.ocr.device.as_str();
    let fingerprint = format!(
        "{}|{}|{}|{}|{}|{:?}|{max_image_pixels}|{:?}",
        serde_json::to_string(&config.ocr.provider)?,
        config.ocr.language,
        config.ocr.model_dir.display(),
        config.ocr.runtime_dir.display(),
        device,
        config.ocr.worker_library,
        config.ocr.selection.single.webgpu_adapter_index()
    );
    let epoch = app.inner.ocr_epoch.fetch_add(1, Ordering::AcqRel) + 1;
    app.inner.ocr_timer.cancel();
    let mut slot = app
        .inner
        .ocr_worker
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.as_mut().is_some_and(|worker| {
        worker.fingerprint != fingerprint || !matches!(worker.child.try_wait(), Ok(None))
    }) {
        slot.take();
    }
    let mut worker = if let Some(worker) = slot.take() {
        worker
    } else {
        if provider == "local_paddle" {
            app.inner.model_events.record(
                "ocr",
                &model_events::identity(&config.ocr.model_dir),
                &model_events::identity(&config.ocr.runtime_dir),
                &config.ocr.language,
                "loading",
            );
        }
        let mut command = Command::new(sibling("smalltalkai-ocr")?);
        command.args(reader_core::launch::ocr_args(config, max_image_pixels));
        if device != "cpu"
            && config.ocr.selection.single.runtime.as_deref() == Some("paddle-webgpu")
        {
            configure_webgpu_worker(&mut command, &config.ocr.selection.single);
        }
        if let reader_core::OcrProvider::OpenAiCompatible { prompt, .. } = &config.ocr.provider {
            command.env(reader_core::provider_prompts::OCR_ENV, prompt);
            command.env(
                "SMALLTALKAI_OCR_API_KEY",
                reader_core::secrets::ocr_key()?.unwrap_or_default(),
            );
        } else {
            command.env_remove("SMALLTALKAI_OCR_API_KEY");
        }
        reader_core::native_paths::configure_worker_libraries(
            &mut command,
            &config.ocr.runtime_dir,
        )?;
        command
            .env("SMALLTALKAI_READER_CAPTURE_DIR", &allowed)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().context("starting OCR worker")?;
        let input = child.stdin.take().context("OCR worker stdin missing")?;
        let output = BufReader::new(child.stdout.take().context("OCR worker stdout missing")?);
        OcrWorker {
            child,
            input,
            output,
            fingerprint,
            events: app.inner.model_events.clone(),
            model_id: model_events::identity(&config.ocr.model_dir),
            runtime_id: model_events::identity(&config.ocr.runtime_dir),
            language: config.ocr.language.clone(),
            native: provider == "local_paddle",
            loaded: false,
        }
    };
    *app.inner.ocr_kill.lock().unwrap() = Some((
        ChildKill::new(&worker.child, Uuid::new_v4().to_string())?,
        is_copy,
    ));
    let response = if current() {
        operation(&mut worker)
    } else {
        Err(anyhow::anyhow!("OCR request was canceled"))
    };
    *app.inner.ocr_kill.lock().unwrap() = None;
    // Abort and the final publication share the same gate; no worker from a
    // canceled selection can be cached after Abort has finished cleanup.
    commit_current_ocr(&app.inner.intent_gate, current, || {
        let value = response?;
        if worker.native && !worker.loaded {
            worker.events.record(
                "ocr",
                &worker.model_id,
                &worker.runtime_id,
                &worker.language,
                "loaded",
            );
            worker.loaded = true;
        }
        match ocr_cache_decision(preserve_for_capture) {
            OcrCacheDecision::PreserveForCapture => {
                *slot = Some(worker);
                if let Some(marker) = prewarm_marker {
                    marker.store(epoch, Ordering::Release);
                }
            }
            OcrCacheDecision::RetainUntilIdle => {
                *slot = Some(worker);
                arm_ocr_idle(&app.inner, epoch, config.ocr.idle_timeout_secs);
            }
        }
        // Let Abort acquire OCR locks before releasing the intent gate. This
        // prevents it from missing a newly published prewarm.
        drop(slot);
        drop(_serial);
        Ok(value)
    })
}

// Caller holds the OCR gate when scheduling so a newer operation cannot have
// its timer replaced by an older prewarm's cleanup.
pub(crate) fn arm_ocr_idle(inner: &Arc<AppInner>, epoch: u64, seconds: u16) {
    let inner = Arc::clone(inner);
    let timer_inner = Arc::clone(&inner);
    inner.ocr_timer.schedule(
        Instant::now() + Duration::from_secs(u64::from(seconds)),
        move || {
            if timer_inner.ocr_epoch.load(Ordering::Acquire) == epoch {
                let mut slot = timer_inner.ocr_worker.lock().unwrap();
                if timer_inner.ocr_epoch.load(Ordering::Acquire) == epoch {
                    slot.take();
                }
            }
        },
    );
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn finish_copy_prewarm(
    inner: &Arc<AppInner>,
    active: &AtomicBool,
    marker: &Arc<AtomicU64>,
    seconds: u16,
) {
    // Publication and cancellation share this gate: after it is cleared, an
    // unfinished prewarm cannot publish a worker without an idle lease.
    {
        let _intent = inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        active.store(false, Ordering::Release);
    }
    let inner = Arc::clone(inner);
    let marker = Arc::clone(marker);
    std::thread::spawn(move || {
        let _serial = inner
            .ocr_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let epoch = marker.load(Ordering::Acquire);
        if copy_prewarm_should_arm(epoch, inner.ocr_epoch.load(Ordering::Acquire)) {
            arm_ocr_idle(&inner, epoch, seconds);
        }
    });
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn copy_prewarm_should_arm(published: u64, current: u64) -> bool {
    published != 0 && published == current
}

pub(crate) fn prepare_ocr(
    app: &App,
    config: &AppConfig,
    max_image_pixels: u32,
    is_copy: bool,
    preserve_for_capture: bool,
    prewarm_marker: Option<&AtomicU64>,
    current: impl Fn() -> bool,
) -> Result<()> {
    with_ocr_worker(
        app,
        config,
        max_image_pixels,
        is_copy,
        (preserve_for_capture, prewarm_marker),
        current,
        |worker| {
            write_json_frame(
                &mut worker.input,
                &WorkerRequest::Prepare {
                    voice: String::new(),
                    device: config.ocr.device.as_str().into(),
                },
            )?;
            loop {
                match read_worker_frame::<WorkerEvent>(&mut worker.output)? {
                    WorkerFrame::Control(WorkerEvent::Ready { .. }) => return Ok(()),
                    WorkerFrame::Control(WorkerEvent::Error { message, .. }) => {
                        bail!("OCR preparation failed: {message}")
                    }
                    WorkerFrame::Pcm { .. } => bail!("unexpected PCM during OCR preparation"),
                    _ => {}
                }
            }
        },
    )
}

pub(crate) fn run_ocr(
    app: &App,
    config: &AppConfig,
    image: &Path,
    max_image_pixels: u32,
    is_copy: bool,
    current: impl Fn() -> bool,
    lifetime: Option<&request_lifetime::RequestLifetime>,
) -> Result<String> {
    let allowed = data_dir()
        .join("capture")
        .canonicalize()
        .context("private capture directory is unavailable")?;
    let image = image
        .canonicalize()
        .context("capture image is unavailable")?;
    if !image.starts_with(&allowed) {
        bail!("image path is outside the app-private capture directory")
    }
    with_ocr_worker(
        app,
        config,
        max_image_pixels,
        is_copy,
        (false, None),
        || current() && !app.inner.shutdown.load(Ordering::Acquire),
        |worker| {
            if let Some(lifetime) = lifetime {
                lifetime.check()?;
            }
            let job = Uuid::new_v4().to_string();
            write_json_frame(
                &mut worker.input,
                &WorkerRequest::Recognize {
                    job_id: job.clone(),
                    generation: 1,
                    image_path: image.to_string_lossy().into_owned(),
                    language: config.ocr.language.clone(),
                },
            )?;
            let mut text = None;
            loop {
                if let Some(lifetime) = lifetime {
                    lifetime.check()?;
                }
                match read_worker_frame::<WorkerEvent>(&mut worker.output)? {
                    WorkerFrame::Control(WorkerEvent::Ready { .. }) => {
                        if let Some(lifetime) = lifetime {
                            lifetime
                                .set_stage(reader_core::request_budget::RequestStage::Inference);
                        }
                    }
                    WorkerFrame::Control(WorkerEvent::Text {
                        job_id,
                        generation: 1,
                        text: recognized,
                    }) if job_id == job => text = Some(recognized),
                    WorkerFrame::Control(WorkerEvent::Finished {
                        job_id,
                        generation: 1,
                    }) if job_id == job => break,
                    WorkerFrame::Control(WorkerEvent::Error { message, .. }) => {
                        bail!("OCR failed: {message}")
                    }
                    _ => {}
                }
            }
            text.context("OCR worker returned no text")
        },
    )
    .inspect(|text| privacy::text_metadata("ocr", text))
}

impl App {
    pub(crate) fn read_image(&self, path: &str) -> Result<String> {
        let generation = self.begin_read_intent_with_pending(true)?;
        let result = self.read_image_at(path, generation);
        if let Err(error) = &result {
            self.report_intent_failure(generation, "Screen read failed", error, false);
        }
        result
    }
    pub(crate) fn read_image_at(&self, path: &str, generation: u64) -> Result<String> {
        self.read_image_at_source(Path::new(path), generation, "screen region")
    }
    pub(crate) fn read_image_at_source(
        &self,
        image: &Path,
        generation: u64,
        source: &str,
    ) -> Result<String> {
        let recognized = self.recognize_image_at_source(image, generation)?;
        self.start_text_at(source.into(), recognized, generation)
    }
    pub(crate) fn recognize_image_at_source(
        &self,
        image: &Path,
        generation: u64,
    ) -> Result<String> {
        anyhow::ensure!(
            self.inner.generation.accepts(generation),
            "OCR request was canceled"
        );
        let background = self
            .inner
            .read_along
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|run| run.app_generation == generation);
        if !background {
            self.show_read_phase(generation, "recognizing");
        }
        // End the picker-only prewarm phase before the real OCR can queue.
        // An older generation must never invalidate a newer selection.
        end_ocr_prewarm_phase(
            &self.inner.intent_gate,
            &self.inner.ocr_prewarm_epoch,
            || self.inner.generation.accepts(generation),
        )?;
        let config = self.inner.store.load()?.routed(
            reader_core::routing::Feature::Ocr,
            self.inner.route_language.lock().unwrap().as_deref(),
        )?;
        if !background {
            let mut activity = self.inner.activity.lock().unwrap();
            if activity.generation == generation {
                activity.language = Some(config.ocr.language.clone());
                activity.model = config
                    .ocr
                    .model_dir
                    .file_name()
                    .map(|v| v.to_string_lossy().into_owned());
                activity.runtime = config
                    .ocr
                    .runtime_dir
                    .file_name()
                    .map(|v| v.to_string_lossy().into_owned());
            }
        }
        let recognized = run_ocr(
            self,
            &config,
            image,
            20_000_000,
            false,
            || self.inner.generation.accepts(generation),
            None,
        )?;
        if !self.inner.generation.accepts(generation) {
            bail!("OCR request was canceled")
        };
        Ok(recognized)
    }
    pub(crate) fn recognize_read_along_image(
        &self,
        image: &Path,
        generation: u64,
    ) -> Result<String> {
        let result = self.recognize_image_at_source(image, generation);
        if let Err(error) = std::fs::remove_file(image) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!(%error, "could not remove read-along capture image");
            }
        }
        result
    }
    pub(crate) fn recognize_read_along_page(
        &self,
        target: &read_along_capture::Target,
        image: PathBuf,
        generation: u64,
    ) -> Result<String> {
        let current = || self.inner.generation.accepts(generation);
        let mut image = image;
        for attempt in 0..3 {
            let result = self.recognize_read_along_image(&image, generation);
            let empty = match &result {
                Ok(text) => text.trim().is_empty(),
                Err(error) => error.chain().any(|cause| {
                    cause
                        .to_string()
                        .to_ascii_lowercase()
                        .contains("no readable text")
                }),
            };
            if !empty || attempt == 2 {
                return result;
            }
            // Retry the same page during a transient animation or blank frame.
            // Only the outer unchanged-page retry is allowed to send another key.
            for _ in 0..5 {
                anyhow::ensure!(current(), "read-along OCR canceled");
                std::thread::sleep(Duration::from_millis(100));
            }
            image = target.capture(&current)?;
        }
        unreachable!()
    }
}
