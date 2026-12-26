//! Keeps the clipboard alive, and watches for notices.
use super::*;

#[cfg(target_os = "linux")]
pub(crate) fn clipboard_cache_socket() -> PathBuf {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(data_dir);
    runtime_dir.join("smalltalkai").join("clipboard-cache.sock")
}

#[cfg(target_os = "linux")]
pub(crate) fn clipboard_cache_daemon() -> Result<()> {
    let socket_path = clipboard_cache_socket();
    let cleanup_path = socket_path.clone();
    ctrlc::set_handler(move || {
        let _ = fs::remove_file(&cleanup_path);
        std::process::exit(0);
    })?;
    smalltalkai::common::wayland_clipboard::serve_cache_daemon(&socket_path)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clipboard_cache_daemon() -> Result<()> {
    bail!("clipboard cache daemon is Linux-only")
}

#[cfg(target_os = "linux")]
pub(crate) fn clipboard_cache_status() -> Result<()> {
    let status =
        smalltalkai::common::wayland_clipboard::query_cache_status(&clipboard_cache_socket())?;
    println!("{}", serde_json::to_string(&status)?);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clipboard_cache_status() -> Result<()> {
    bail!("clipboard cache status is Linux-only")
}

/// Keeps the clipboard cache running while it is wanted. It only wakes for a changed setting,
/// an exited cache, or a cache that has not answered yet.
#[cfg(target_os = "linux")]
pub(crate) fn start_clipboard_cache_supervisor(config_path: PathBuf) -> Arc<AtomicBool> {
    use smalltalkai::common::wayland_clipboard::{query_cache_status, set_cache_enabled};
    const CHECK: Duration = Duration::from_millis(500);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    std::thread::spawn(move || {
        let mut settings = wait::FileWatch::new(&[&config_path]);
        let mut child = None::<(Child, Option<std::os::fd::OwnedFd>)>;
        let mut restart_delay = Duration::from_secs(1);
        let mut next_start = Instant::now();
        let mut healthy = false;
        let mut observed = false;
        loop {
            if thread_stop.load(Ordering::SeqCst) {
                let _ = set_cache_enabled(&clipboard_cache_socket(), false);
                break;
            }
            let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
            // X11 answers a paste quickly enough without keeping the clipboard ready.
            let enabled = wayland
                && !reader_core::clipboard_route::through_x11()
                && AppConfig::load_from(&config_path)
                    .is_ok_and(|config| config.output.preserve_clipboard);
            if child
                .as_mut()
                .is_some_and(|(process, _)| process.try_wait().ok().flatten().is_some())
            {
                child = None;
                if healthy {
                    restart_delay = Duration::from_secs(1);
                }
                healthy = false;
                next_start = Instant::now() + restart_delay;
                restart_delay = grow_clipboard_cache_backoff(restart_delay);
            }
            if enabled {
                if child.is_none() && Instant::now() >= next_start {
                    let spawn = std::env::current_exe().and_then(|exe| {
                        ProcessCommand::new(exe)
                            .arg("clipboard-cache-daemon")
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::inherit())
                            .spawn()
                    });
                    match spawn {
                        Ok(process) => {
                            let exit = wait::exit_of(&process);
                            child = Some((process, exit));
                            if !observed {
                                start_clipboard_notice_observer(config_path.clone());
                                observed = true;
                            }
                        }
                        Err(_) => {
                            next_start = Instant::now() + restart_delay;
                            restart_delay = grow_clipboard_cache_backoff(restart_delay);
                        }
                    }
                } else if child.is_some() {
                    let _ = set_cache_enabled(&clipboard_cache_socket(), true);
                    if query_cache_status(&clipboard_cache_socket()).is_ok() {
                        healthy = true;
                        restart_delay = Duration::from_secs(1);
                    }
                }
            } else {
                healthy = false;
                restart_delay = Duration::from_secs(1);
                next_start = Instant::now();
                if child.is_some() {
                    let _ = set_cache_enabled(&clipboard_cache_socket(), false);
                }
            }
            let timeout = match &child {
                Some((_, Some(_))) if healthy => None,
                Some(_) => Some(CHECK),
                None if enabled => Some(next_start.saturating_duration_since(Instant::now())),
                // The desktop may still be starting and has not told us which kind it is.
                None if !wayland && std::env::var_os("DISPLAY").is_none() => {
                    Some(Duration::from_secs(1))
                }
                None => None,
            };
            let exit = child.as_ref().and_then(|(_, exit)| exit.as_ref());
            let exit = exit.map(|exit| exit.as_fd());
            settings.wait(exit.as_slice(), timeout);
        }
    });
    stop
}

// Observation never runs on the Wayland receive loop. Only bounded phase
// metadata crosses the socket; notices cannot delay or expose copied content.
#[cfg(target_os = "linux")]
pub(crate) fn start_clipboard_notice_observer(config_path: PathBuf) {
    use smalltalkai::common::wayland_clipboard::{wait_cache_status, CachePhase, CacheStatus};
    const SHOWN: Duration = Duration::from_millis(500);
    std::thread::spawn(move || {
        let mut settings = wait::FileWatch::new(&[&config_path]);
        let mut known = CacheStatus::default();
        // Notices that were just switched on start with the next copy.
        let mut skip = false;
        let mut pending = None::<(u64, Option<CachePhase>, Instant)>;
        loop {
            let wanted = AppConfig::load_from(&config_path).is_ok_and(|config| {
                config.diagnostics.clipboard_buffer_notices && config.output.preserve_clipboard
            });
            if !wanted {
                skip = true;
                known = CacheStatus::default();
                pending = None;
                settings.wait(&[], None);
                continue;
            }
            let timeout = match pending {
                Some((_, Some(_), since)) => SHOWN.saturating_sub(since.elapsed()),
                _ => Duration::from_secs(3600),
            };
            let Ok(status) = wait_cache_status(&clipboard_cache_socket(), &known, timeout) else {
                known = CacheStatus::default();
                pending = None;
                settings.wait(&[], Some(Duration::from_secs(1)));
                continue;
            };
            let skip = std::mem::take(&mut skip);
            let seen = if status.instance == known.instance {
                known.latest_event()
            } else {
                pending = None;
                0
            };
            let events = status.events.iter().filter(|event| {
                !skip && event.sequence > seen && event.generation == status.generation
            });
            for event in events {
                if event.phase == CachePhase::Buffering {
                    shell_notice("notice.clipboardBuffering", false);
                    pending = Some((event.generation, None, Instant::now()));
                } else {
                    let since = pending.map_or(Instant::now(), |(_, _, since)| since);
                    pending = Some((event.generation, Some(event.phase), since));
                }
            }
            if let Some((generation, Some(phase), since)) = pending {
                if generation != status.generation {
                    pending = None;
                } else if since.elapsed() >= SHOWN {
                    let (id, warning) = match phase {
                        CachePhase::Ready => ("notice.clipboardReady", false),
                        CachePhase::Cancelled => ("notice.clipboardCancelled", false),
                        CachePhase::Failed => ("notice.clipboardFailed", true),
                        CachePhase::Buffering => unreachable!(),
                    };
                    shell_notice(id, warning);
                    pending = None;
                }
            }
            known = status;
        }
    });
}

#[cfg(target_os = "linux")]
pub(crate) fn grow_clipboard_cache_backoff(delay: Duration) -> Duration {
    (delay * 2).min(Duration::from_secs(30))
}
