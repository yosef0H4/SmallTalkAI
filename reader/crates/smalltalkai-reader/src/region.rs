//! Reading or copying the text in a part of the screen.
use super::*;

/// End picker prewarm while excluding a concurrent cache publication.
pub(crate) fn end_ocr_prewarm_phase(
    intent_gate: &Mutex<()>,
    epoch: &AtomicU64,
    current: impl FnOnce() -> bool,
) -> Result<()> {
    let _intent = intent_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(current(), "OCR request was canceled");
    epoch.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

// OCR copy has its own lifetime and never advances the speech generation.
pub(crate) fn commit_current_ocr<T>(
    intent_gate: &Mutex<()>,
    current: impl FnOnce() -> bool,
    commit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let _intent = intent_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(current(), "OCR request was canceled");
    commit()
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn copy_region_with_target(
    app: &App,
    epoch: u64,
    language: Option<String>,
    target: read_along_capture::Target,
) -> Result<()> {
    copy_region_inner(app, epoch, language, Some(target), None)
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn copy_region_inner(
    app: &App,
    epoch: u64,
    language: Option<String>,
    saved_target: Option<read_along_capture::Target>,
    repeat_revision: Option<u64>,
) -> Result<()> {
    let current = || {
        app.inner.copy_epoch.load(Ordering::Acquire) == epoch
            && !app.inner.shutdown.load(Ordering::Acquire)
    };
    let directory = data_dir().join("capture");
    std::fs::create_dir_all(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut image = directory.join(format!("{}.png", Uuid::new_v4()));
    let config = app
        .inner
        .store
        .load()?
        .routed(reader_core::routing::Feature::Ocr, language.as_deref())?;
    // Copy has its own cancellation epoch and never prewarms a voice worker.
    let prewarm_active = Arc::new(AtomicBool::new(true));
    let prewarm_flag = Arc::clone(&prewarm_active);
    let prewarm_marker = Arc::new(AtomicU64::new(0));
    let worker_marker = Arc::clone(&prewarm_marker);
    let prewarm_app = app.clone();
    let prewarm_config = config.clone();
    std::thread::spawn(move || {
        let current = || {
            prewarm_flag.load(Ordering::Acquire)
                && prewarm_app.inner.copy_epoch.load(Ordering::Acquire) == epoch
                && !prewarm_app.inner.shutdown.load(Ordering::Acquire)
        };
        if let Err(error) = prepare_ocr(
            &prewarm_app,
            &prewarm_config,
            20_000_000,
            true,
            true,
            Some(&worker_marker),
            current,
        ) {
            tracing::debug!(%error, "OCR copy prewarm ended");
        }
    });
    {
        let mut activity = app.inner.ocr_activity.lock().unwrap();
        activity.begin(epoch);
        activity.set(epoch, "selecting_region");
    }
    // A new Windows overlay can take an exclusive game out of fullscreen.
    // Bring up the HUD after the initial screenshot is safely captured.
    if cfg!(not(windows)) || saved_target.is_some() {
        app.show_hud();
    }
    let result = (|| -> Result<()> {
        {
            let _region = app
                .inner
                .region_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            anyhow::ensure!(current(), "OCR copy canceled");
            #[cfg(target_os = "linux")]
            {
                let selected = match saved_target {
                    Some(target) => Some((target.clone(), target.capture(&current)?)),
                    None if read_along_capture::Target::supported_on_current_desktop() => {
                        Some(read_along_capture::Target::select(current)?)
                    }
                    None => None,
                };
                if let Some((target, captured)) = selected {
                    if let Some(revision) = repeat_revision {
                        app.complete_repeat_action(
                            revision,
                            repeat::RepeatPayload::Region {
                                action: repeat::RegionAction::Copy,
                                target,
                            },
                        );
                    }
                    image = captured;
                } else {
                    if let Some(revision) = repeat_revision {
                        app.complete_repeat_action(
                            revision,
                            repeat::RepeatPayload::Unavailable {
                                reason: "this desktop cannot bind a screenshot region to a specific window".into(),
                            },
                        );
                    }
                    region_capture::capture_region(&image, current)?;
                }
            }
            #[cfg(windows)]
            {
                let selected = match saved_target {
                    Some(target) => Some((target.clone(), target.capture(&current)?)),
                    None if read_along_capture::Target::supported_on_current_desktop() => {
                        Some(read_along_capture::Target::select(current)?)
                    }
                    None => None,
                };
                if let Some((target, captured)) = selected {
                    if let Some(revision) = repeat_revision {
                        app.complete_repeat_action(
                            revision,
                            repeat::RepeatPayload::Region {
                                action: repeat::RegionAction::Copy,
                                target,
                            },
                        );
                    }
                    image = captured;
                } else {
                    if let Some(revision) = repeat_revision {
                        app.complete_repeat_action(
                            revision,
                            repeat::RepeatPayload::Unavailable {
                                reason: "this desktop cannot bind a screenshot region to a specific window".into(),
                            },
                        );
                    }
                    let selector =
                        directory.join(format!("region-selector-{}.ps1", Uuid::new_v4()));
                    std::fs::write(
                        &selector,
                        include_str!("../../../assets/windows-region-selector.ps1"),
                    )?;
                    let capture = (|| -> Result<()> {
                        let mut child = Command::new("powershell.exe")
                            .args([
                                "-NoLogo",
                                "-NoProfile",
                                "-STA",
                                "-ExecutionPolicy",
                                "Bypass",
                                "-File",
                            ])
                            .arg(&selector)
                            .arg(&image)
                            .spawn()?;
                        let started = Instant::now();
                        loop {
                            if !current() || started.elapsed() > Duration::from_secs(180) {
                                let _ = child.kill();
                                let _ = child.wait();
                                bail!("screen-region capture canceled");
                            }
                            if let Some(status) = child.try_wait()? {
                                anyhow::ensure!(
                                    status.code() != Some(SELECTOR_CANCELED),
                                    "screen-region capture canceled"
                                );
                                anyhow::ensure!(
                                    status.success() && image.is_file(),
                                    "screen-region capture failed"
                                );
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Ok(())
                    })();
                    let _ = std::fs::remove_file(selector);
                    capture?;
                }
            }
        }
        anyhow::ensure!(current(), "OCR copy canceled");
        {
            let mut activity = app.inner.ocr_activity.lock().unwrap();
            if activity.generation == epoch {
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
                activity.set(epoch, "recognizing");
            }
        }
        app.show_hud();
        let text = run_ocr(app, &config, &image, 20_000_000, true, current, None)?;
        anyhow::ensure!(current(), "OCR copy canceled");
        // The guard rebaselines while suppression is still held, so delayed listener
        // events see the copied text as the baseline instead of starting speech.
        let _region = app
            .inner
            .region_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        commit_current_ocr(&app.inner.intent_gate, current, || {
            finish_ocr_copy(app, &text, || {
                let _suppression = app.suppress_clipboard_watcher();
                app.inner.ocr_activity.lock().unwrap().set(epoch, "copying");
                copy_ocr_text(&text)
            });
            app.show_hud();
            Ok(())
        })
    })();
    finish_copy_prewarm(
        &app.inner,
        &prewarm_active,
        &prewarm_marker,
        config.ocr.idle_timeout_secs,
    );
    let _ = std::fs::remove_file(image);
    app.inner.ocr_activity.lock().unwrap().set(epoch, "idle");
    result
}

/// How the program that marks a part of the screen ends after Escape.
#[cfg(windows)]
const SELECTOR_CANCELED: i32 = 2;

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn finish_ocr_copy(app: &App, text: &str, copy: impl FnOnce() -> Result<()>) {
    let text = text.trim();
    if text.is_empty() {
        app.set_notice("reader.ocr_empty".into(), TOLD);
        return;
    }
    let mut chars = text.chars();
    let excerpt: String = chars.by_ref().take(240).collect();
    let mut preview = excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
    if chars.next().is_some() {
        preview.push('…');
    }
    let message = match copy() {
        Ok(()) => "Text copied",
        Err(error) => {
            tracing::warn!(%error, "OCR clipboard delivery failed");
            "reader.ocr_clipboard_failed"
        }
    };
    app.set_notice_with_preview(message.into(), TOLD, Some(preview));
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn start_region_prewarm(app: &App, generation: u64) -> Result<()> {
    let config = app.inner.store.load()?;
    let (capture_epoch, ocr_prewarm_epoch) = {
        let _intent = app
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(
            app.inner.generation.accepts(generation),
            "screen capture was canceled"
        );
        (
            app.inner.capture_epoch.fetch_add(1, Ordering::AcqRel) + 1,
            app.inner.ocr_prewarm_epoch.fetch_add(1, Ordering::AcqRel) + 1,
        )
    };
    let warm_config =
        reading_hint::prewarm(&config, app.inner.route_language.lock().unwrap().as_deref());
    let speculative_epoch = app.inner.speculative_epoch.load(Ordering::Acquire);
    let ocr_config = config.routed(
        reader_core::routing::Feature::Ocr,
        app.inner.route_language.lock().unwrap().as_deref(),
    );
    let ocr_warm = app.clone();
    std::thread::spawn(move || {
        if let Ok(config) = ocr_config {
            if ocr_warm.inner.generation.accepts(generation)
                && ocr_warm.inner.capture_epoch.load(Ordering::Acquire) == capture_epoch
                && ocr_warm.inner.ocr_prewarm_epoch.load(Ordering::Acquire) == ocr_prewarm_epoch
            {
                if let Err(error) =
                    prepare_ocr(&ocr_warm, &config, 20_000_000, false, true, None, || {
                        ocr_warm.inner.generation.accepts(generation)
                            && ocr_warm.inner.capture_epoch.load(Ordering::Acquire) == capture_epoch
                            && ocr_warm.inner.ocr_prewarm_epoch.load(Ordering::Acquire)
                                == ocr_prewarm_epoch
                    })
                {
                    tracing::debug!(%error, "OCR prewarm failed");
                }
            }
        }
    });
    let warm = app.clone();
    std::thread::spawn(move || {
        let Ok(warm_config) = warm_config else {
            return;
        };
        let preparation = warm.inner.tts.prepare_with_cancel(
            &warm_config,
            Some(&warm.inner.intent_gate),
            Some(generation),
            || {
                warm.inner.generation.accepts(generation)
                    && warm.inner.speculative_epoch.load(Ordering::Acquire) == speculative_epoch
                    && warm.inner.capture_epoch.load(Ordering::Acquire) == capture_epoch
            },
        );
        if let Err(error) = preparation {
            if !warm.inner.generation.accepts(generation)
                || warm.inner.speculative_epoch.load(Ordering::Acquire) != speculative_epoch
                || warm.inner.capture_epoch.load(Ordering::Acquire) != capture_epoch
            {
                tracing::debug!(%error, "voice preparation canceled with screen capture");
                warm.schedule_idle_lease_if_current();
                return;
            }
            tracing::warn!(%error,"voice preparation failed while selecting screen region");
            warm.report_intent_failure(generation, "Voice preparation failed", &error, true);
        } else if warm.inner.generation.accepts(generation)
            && warm.inner.capture_epoch.load(Ordering::Acquire) == capture_epoch
        {
            warm.schedule_unload(warm_config.playback.keep_warm_seconds, generation);
        } else {
            warm.schedule_idle_lease_if_current();
        }
    });
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn read_region_hotkey(app: &App) -> Result<()> {
    let generation = app.begin_read_intent_with_pending(true)?;
    app.show_hud();
    read_region_hotkey_at(app, generation)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_region_hotkey_at(app: &App, generation: u64) -> Result<()> {
    let repeat_revision = app.begin_repeat_action("read-region");
    app.inner
        .activity
        .lock()
        .unwrap()
        .set(generation, "selecting_region");
    let result = read_region_hotkey_inner(app, generation, repeat_revision);
    if let Err(error) = &result {
        app.report_intent_failure(generation, "Screen read failed", error, false);
    }
    result
}

#[cfg(target_os = "linux")]
pub(crate) fn read_region_hotkey_inner(
    app: &App,
    generation: u64,
    repeat_revision: u64,
) -> Result<()> {
    anyhow::ensure!(
        app.inner.generation.accepts(generation),
        "screen capture was canceled"
    );
    start_region_prewarm(app, generation)?;
    let current =
        || app.inner.generation.accepts(generation) && !app.inner.shutdown.load(Ordering::Acquire);
    let _region = app
        .inner
        .region_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let selected = if read_along_capture::Target::supported_on_current_desktop() {
        Some(read_along_capture::Target::select(current)?)
    } else {
        None
    };
    let path = if let Some((target, image)) = selected {
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Region {
                action: repeat::RegionAction::Read,
                target,
            },
        );
        image
    } else {
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Unavailable {
                reason: "this desktop cannot bind a screenshot region to a specific window".into(),
            },
        );
        let dir = data_dir().join("capture");
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        let path = dir.join(format!("{}.png", Uuid::new_v4()));
        region_capture::capture_region(&path, current)?;
        path
    };
    let _image_cleanup = privacy::TemporaryFile(path.clone());
    anyhow::ensure!(current(), "screen capture was canceled");
    app.read_image_at(path.to_str().context("invalid image path")?, generation)?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn read_region_hotkey(app: &App) -> Result<()> {
    let generation = app.begin_read_intent_with_pending(true)?;
    read_region_hotkey_at(app, generation)
}

#[cfg(windows)]
pub(crate) fn read_region_hotkey_at(app: &App, generation: u64) -> Result<()> {
    let repeat_revision = app.begin_repeat_action("read-region");
    app.inner
        .activity
        .lock()
        .unwrap()
        .set(generation, "selecting_region");
    let result = read_region_hotkey_inner(app, generation, repeat_revision);
    if let Err(error) = &result {
        app.report_intent_failure(generation, "Screen read failed", error, false);
    }
    result
}

#[cfg(windows)]
pub(crate) fn read_region_hotkey_inner(
    app: &App,
    generation: u64,
    repeat_revision: u64,
) -> Result<()> {
    let _region = app
        .inner
        .region_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    anyhow::ensure!(
        app.inner.generation.accepts(generation),
        "screen capture was canceled"
    );
    start_region_prewarm(app, generation)?;
    let directory = data_dir().join("capture");
    std::fs::create_dir_all(&directory)?;
    let current =
        || app.inner.generation.accepts(generation) && !app.inner.shutdown.load(Ordering::Acquire);
    let path = if read_along_capture::Target::supported_on_current_desktop() {
        let (target, image) = read_along_capture::Target::select(current)?;
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Region {
                action: repeat::RegionAction::Read,
                target,
            },
        );
        image
    } else {
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Unavailable {
                reason: "this desktop cannot bind a screenshot region to a specific window".into(),
            },
        );
        let selector = directory.join("region-selector.ps1");
        std::fs::write(
            &selector,
            include_str!("../../../assets/windows-region-selector.ps1"),
        )?;
        let image = directory.join(format!("{}.png", Uuid::new_v4()));
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&selector)
            .arg(&image)
            .spawn()
            .context("starting the Windows screen-region selector")?;
        let incarnation = Uuid::new_v4().to_string();
        let identity = ChildKill::new(&child, incarnation.clone())?;
        if let Err(error) = app.publish_capture(generation, identity, "screen selector") {
            let _ = child.wait();
            let _ = std::fs::remove_file(selector);
            let _ = std::fs::remove_file(&image);
            return Err(error);
        }
        let status = child
            .wait()
            .context("waiting for the Windows screen-region selector")?;
        {
            let mut capture = app
                .inner
                .capture_kill
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if capture
                .as_ref()
                .is_some_and(|identity| identity.incarnation == incarnation)
            {
                *capture = None;
            }
        }
        let _ = std::fs::remove_file(selector);
        if !current() {
            let _ = std::fs::remove_file(&image);
            bail!("screen capture was canceled");
        }
        if !status.success() || !image.is_file() {
            let _ = std::fs::remove_file(image);
            if status.code() == Some(SELECTOR_CANCELED) {
                bail!("screen-region capture canceled");
            }
            bail!("screen-region capture failed");
        }
        image
    };
    let _image_cleanup = privacy::TemporaryFile(path.clone());
    anyhow::ensure!(current(), "screen capture was canceled");
    app.read_image_at(
        path.to_str().context("invalid captured image path")?,
        generation,
    )?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_region_hotkey(_app: &App) -> Result<()> {
    bail!("screen-region capture is not available on this platform")
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_region_hotkey_at(_app: &App, _generation: u64) -> Result<()> {
    bail!("screen-region capture is not available on this platform")
}

#[cfg(any(target_os = "linux", windows))]
pub(crate) fn run_owned_output(
    app: &App,
    generation: u64,
    mut command: Command,
    label: &str,
    timeout: Duration,
) -> Result<Output> {
    use std::io::Read;
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command
        .spawn()
        .with_context(|| format!("starting {label}"))?;
    let incarnation = Uuid::new_v4().to_string();
    let identity = ChildKill::new(&child, incarnation.clone())?;
    let lifecycle = app
        .inner
        .pause_lifecycle_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut capture = app
        .inner
        .capture_kill
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !app.inner.generation.accepts(generation) || capture.is_some() {
        drop(capture);
        drop(lifecycle);
        identity.terminate(label)?;
        let _ = child.wait();
        bail!("{label} was canceled or superseded");
    }
    *capture = Some(identity);
    drop(capture);
    drop(lifecycle);
    let mut stdout = child
        .stdout
        .take()
        .context("selection helper stdout missing")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout
            .by_ref()
            .take((MAX_TEXT_BYTES + 1) as u64)
            .read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        let current = app.inner.generation.accepts(generation);
        if !current || Instant::now() >= deadline {
            let _ = app.kill_capture_if(&incarnation);
            let _ = child.wait();
            let _ = reader.join();
            bail!(if current {
                format!("{label} timed out")
            } else {
                format!("{label} was canceled")
            });
        }
        if let Some(status) = child.try_wait().context("waiting for selection helper")? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    {
        let mut guard = app
            .inner
            .capture_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .as_ref()
            .is_some_and(|entry| entry.incarnation == incarnation)
        {
            *guard = None;
        }
    }
    let stdout = reader
        .join()
        .map_err(|_| anyhow::anyhow!("{label} output reader failed"))?;
    anyhow::ensure!(
        stdout.len() <= MAX_TEXT_BYTES,
        "{label} output is too large"
    );
    Ok(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

pub(crate) fn copy_ocr_text(text: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    let mut command = if !reader_core::clipboard_route::through_x11() {
        let mut c = Command::new("wl-copy");
        c.args(["--type", "text/plain;charset=utf-8"]);
        c
    } else {
        let mut c = Command::new("xclip");
        c.args(["-selection", "clipboard", "-in"]);
        c
    };
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile","-NonInteractive","-STA","-Command","[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false); $text = [Console]::In.ReadToEnd(); Set-Clipboard -Value $text -ErrorAction Stop"]);
        c
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    anyhow::bail!("Clipboard copying is unsupported");
    #[cfg(any(target_os = "linux", windows))]
    {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        child
            .stdin
            .take()
            .context("Clipboard input unavailable")?
            .write_all(text.as_bytes())?;
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() > Duration::from_secs(3) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Clipboard copy timed out");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        anyhow::ensure!(child.wait()?.success(), "Clipboard copy failed");
        Ok(())
    }
}
