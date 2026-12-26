use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
#[cfg(target_os = "linux")]
use reader_core::wait;
#[cfg(target_os = "linux")]
use smalltalkai::common::hyprland;
use smalltalkai::common::service_command::Switch;
use smalltalkai::common::shell_protocol::{
    DeliveryPhase, NoticeLevel, ServiceEvent, ShellCommand, ShellResponse,
};
use smalltalkai::config::{
    replace_file_atomic, unique_atomic_temp_path, AppConfig, LinuxHotkeyBackend, TextDeliveryMode,
};
use smalltalkai::localization::tr;
#[cfg(target_os = "linux")]
use smalltalkai::localization::Locale;
#[cfg(target_os = "linux")]
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as ProcessCommand, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APP: &str = "smalltalkai-linux";
/// Commands the service answers at once.
const QUICK: Duration = Duration::from_secs(5);
static DICTATION_ACTION_LOCK: Mutex<()> = Mutex::new(());
#[cfg(target_os = "linux")]
const PORTAL_APP_ID: &str = smalltalkai::config::LINUX_DESKTOP_ID;

#[derive(Debug, Parser)]
#[command(name = "smalltalkai-linux", about = "Rust Linux shell for SmallTalkAI")]
struct Args {
    #[command(subcommand)]
    command: LinuxCommand,
}

#[derive(Debug, Subcommand)]
enum LinuxCommand {
    #[command(flatten)]
    Administration(smalltalkai::admin::Command),
    Media {
        #[command(subcommand)]
        command: smalltalkai::cli::MediaCommand,
    },
    Daemon {
        #[arg(long)]
        config: Option<PathBuf>,
    },
    Toggle {
        #[arg(long, default_value_t = 90.0)]
        timeout: f64,
        #[arg(long)]
        shift_insert: bool,
    },
    Stop {
        #[arg(long, default_value_t = 90.0)]
        timeout: f64,
        #[arg(long)]
        shift_insert: bool,
    },
    Repeat,
    ShowShortcuts,
    ReadSelection,
    ReadRegion,
    ReadAlong,
    CopyRegion,
    ReadClipboard,
    StopReading,
    ListenClipboard,
    #[command(hide = true)]
    ClipboardOwner {
        #[arg(long)]
        primary: bool,
    },
    #[command(hide = true)]
    ClipboardTransaction {
        #[arg(long)]
        primary: bool,
    },
    #[command(hide = true)]
    ClipboardCacheDaemon,
    #[command(hide = true)]
    ClipboardCacheStatus,
    Cancel,
    UnloadModel,
    Shutdown,
    Status,
    Launch,
    Settings,
    ConfigureShortcuts,
    CycleDelivery,
    ToggleCleanup,
    /// Turn live subtitles on or off
    Subtitles {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    /// Keep the subtitles in place ("on"), or let them be moved ("off")
    SubtitlesLock {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    PrintShortcutCommands,
    InstallUserService,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct SessionState {
    recording: bool,
    session_id: u64,
    updated_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingSource {
    Command,
    #[cfg(any(target_os = "linux", test))]
    Tray,
    #[cfg(any(target_os = "linux", test))]
    Hotkey,
}

impl RecordingSource {
    fn label(self) -> &'static str {
        match self {
            Self::Command => "command",
            #[cfg(any(target_os = "linux", test))]
            Self::Tray => "tray",
            #[cfg(any(target_os = "linux", test))]
            Self::Hotkey => "hotkey",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingTransition {
    Start,
    Stop,
}

fn recording_transition(recording: bool) -> RecordingTransition {
    if recording {
        RecordingTransition::Stop
    } else {
        RecordingTransition::Start
    }
}

fn main() -> Result<()> {
    #[cfg(target_os = "linux")]
    smalltalkai::localization::set_language(match saved_ui_locale() {
        Locale::Ar => smalltalkai::config::UiLanguage::Ar,
        Locale::En => smalltalkai::config::UiLanguage::En,
    });
    match Args::parse().command {
        LinuxCommand::Administration(command) => smalltalkai::admin::dispatch(command),
        LinuxCommand::Media { command } => smalltalkai::cli::run_media(command),
        LinuxCommand::Daemon { config } => daemon(config),
        LinuxCommand::Toggle {
            timeout,
            shift_insert,
        } => toggle(timeout, shift_insert),
        LinuxCommand::Stop {
            timeout,
            shift_insert,
        } => stop(timeout, shift_insert),
        LinuxCommand::Repeat => retry_delivery(),
        LinuxCommand::ShowShortcuts => show_shortcuts(),
        LinuxCommand::ReadSelection => {
            smalltalkai::reader::action("read_selection", "").map(|_| ())
        }
        LinuxCommand::ReadRegion => smalltalkai::reader::action("read_region", "").map(|_| ()),
        LinuxCommand::ReadAlong => smalltalkai::reader::action("read_along", "").map(|_| ()),
        LinuxCommand::CopyRegion => smalltalkai::reader::action("copy_region", "").map(|_| ()),
        LinuxCommand::ReadClipboard => {
            smalltalkai::reader::action("read_clipboard", "").map(|_| ())
        }
        LinuxCommand::StopReading => smalltalkai::reader::action("stop", "").map(|_| ()),
        LinuxCommand::ListenClipboard => {
            smalltalkai::reader::action("listen_clipboard", "").map(|_| ())
        }
        LinuxCommand::ClipboardOwner { primary } => private_clipboard_owner(primary),
        LinuxCommand::ClipboardTransaction { primary } => clipboard_transaction_owner(primary),
        LinuxCommand::ClipboardCacheDaemon => clipboard_cache_daemon(),
        LinuxCommand::ClipboardCacheStatus => clipboard_cache_status(),
        LinuxCommand::Cancel => cancel(true),
        LinuxCommand::UnloadModel => unload_model(),
        LinuxCommand::Shutdown => shutdown(),
        LinuxCommand::Status => status(),
        LinuxCommand::Launch => launch(),
        LinuxCommand::Settings => settings(),
        LinuxCommand::ConfigureShortcuts => configure_shortcuts(),
        LinuxCommand::CycleDelivery => toggle_linux_delivery_mode(),
        LinuxCommand::ToggleCleanup => toggle_linux_cleanup(),
        LinuxCommand::Subtitles { state } => subtitles(state),
        LinuxCommand::SubtitlesLock { state } => lock_subtitles(state),
        LinuxCommand::PrintShortcutCommands => print_shortcut_commands(),
        LinuxCommand::InstallUserService => install_user_service(),
    }
}

#[cfg(target_os = "linux")]
fn clipboard_cache_socket() -> PathBuf {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(data_dir);
    runtime_dir.join("smalltalkai").join("clipboard-cache.sock")
}

#[cfg(target_os = "linux")]
fn clipboard_cache_daemon() -> Result<()> {
    let socket_path = clipboard_cache_socket();
    let cleanup_path = socket_path.clone();
    ctrlc::set_handler(move || {
        let _ = fs::remove_file(&cleanup_path);
        std::process::exit(0);
    })?;
    smalltalkai::common::wayland_clipboard::serve_cache_daemon(&socket_path)
}

#[cfg(not(target_os = "linux"))]
fn clipboard_cache_daemon() -> Result<()> {
    bail!("clipboard cache daemon is Linux-only")
}

#[cfg(target_os = "linux")]
fn clipboard_cache_status() -> Result<()> {
    let status =
        smalltalkai::common::wayland_clipboard::query_cache_status(&clipboard_cache_socket())?;
    println!("{}", serde_json::to_string(&status)?);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn clipboard_cache_status() -> Result<()> {
    bail!("clipboard cache status is Linux-only")
}

struct OwnedChild(Child);

impl OwnedChild {
    fn wait_for(&mut self, timeout: Duration) -> std::io::Result<Option<ExitStatus>> {
        #[cfg(target_os = "linux")]
        let exit = wait::exit_of(&self.0);
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.0.try_wait()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if status.is_some() || remaining.is_zero() {
                return Ok(status);
            }
            #[cfg(target_os = "linux")]
            #[cfg(target_os = "linux")]
            wait::wait_for_exit(exit.as_ref(), remaining);
            #[cfg(not(target_os = "linux"))]
            std::thread::sleep(Duration::from_millis(20));
            #[cfg(not(target_os = "linux"))]
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn daemon(config: Option<PathBuf>) -> Result<()> {
    if let Some(path) = &config {
        std::env::set_var("SMALLTALKAI_CONFIG", path);
    }
    ensure_dirs()?;
    let daemon_lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data_dir().join("linux-daemon.lock"))?;
    daemon_lock
        .try_lock()
        .context("this SmallTalkAI profile already has a capture daemon")?;
    #[cfg(target_os = "linux")]
    fs::write(shortcut_state_file(), "{}\n")?;
    #[cfg(target_os = "linux")]
    wait_for_graphical_environment(Duration::from_secs(60));
    let capture = find_exe("smalltalkai-capture")?;
    let mut cmd = ProcessCommand::new(capture);
    write_capture_token()?;
    cmd.arg("--token-file")
        .arg(token_file())
        .arg("--state-file")
        .arg(state_file());
    if let Some(path) = config.as_ref() {
        cmd.arg("--config").arg(path);
    } else {
        cmd.arg("--config").arg(AppConfig::config_path());
    }
    cmd.env("SMALLTALKAI_LINUX", "1");
    let mut child = OwnedChild(cmd.spawn().context("starting capture service")?);
    let child_pid = child.0.id();
    fs::write(pid_file(), format!("{}\n", std::process::id()))
        .context("writing linux daemon pid file")?;
    let _runtime_markers = RuntimeMarkerGuard;
    println!("[{APP}] capture service pid={child_pid}");

    #[cfg(target_os = "linux")]
    let _tray_handle = start_linux_tray();

    #[cfg(target_os = "linux")]
    start_linux_hotkeys()?;

    let stopping = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&stopping);
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    let (stop_requested, stop) = std::io::pipe().context("opening the signal pipe")?;
    let stop = Mutex::new(Some(stop));
    ctrlc::set_handler(move || {
        signal.store(true, Ordering::SeqCst);
        // Closing the pipe wakes the loop below.
        stop.lock().unwrap().take();
    })
    .context("installing signal handler")?;
    #[cfg(target_os = "linux")]
    start_login_observer(AppConfig::config_path());
    #[cfg(target_os = "linux")]
    let cache_supervisor_stop =
        start_clipboard_cache_supervisor(config.unwrap_or_else(AppConfig::config_path));

    #[cfg(target_os = "linux")]
    let exit = wait::exit_of(&child.0);
    let status = loop {
        if stopping.load(Ordering::SeqCst) {
            let _ = service_request(ShellCommand::Shutdown, QUICK);
            let grace = AppConfig::load_from(&AppConfig::config_path())
                .unwrap_or_default()
                .speech
                .worker_shutdown_grace_ms;
            let budget = smalltalkai::capture::inference_supervisor::shared_shutdown_budget(
                Duration::from_millis(grace),
            );
            let _ = child.wait_for(budget + Duration::from_secs(1));
            break Ok(None);
        }
        match child.0.try_wait() {
            Ok(None) => {}
            result => break result,
        }
        #[cfg(target_os = "linux")]
        match &exit {
            Some(exit) => wait::readable(&[exit.as_fd(), stop_requested.as_fd()], None),
            None => wait::readable(&[stop_requested.as_fd()], Some(Duration::from_millis(500))),
        };
        #[cfg(not(target_os = "linux"))]
        std::thread::sleep(Duration::from_millis(100));
    };
    drop(child);
    #[cfg(target_os = "linux")]
    {
        cache_supervisor_stop.store(true, Ordering::SeqCst);
        let _ = smalltalkai::common::wayland_clipboard::set_cache_enabled(
            &clipboard_cache_socket(),
            false,
        );
    }
    if smalltalkai::reader::status().is_some() {
        let _ = smalltalkai::reader::action("shutdown", "");
    }
    if let Some(status) = status.context("waiting for capture service")? {
        anyhow::ensure!(status.success(), "capture service exited with {status}");
    }
    Ok(())
}

/// Keeps the clipboard cache running while it is wanted. It only wakes for a changed setting,
/// an exited cache, or a cache that has not answered yet.
#[cfg(target_os = "linux")]
fn start_clipboard_cache_supervisor(config_path: PathBuf) -> Arc<AtomicBool> {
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
fn start_clipboard_notice_observer(config_path: PathBuf) {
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

/// Keeps the login service in step with "Start with my computer" in Settings.
#[cfg(target_os = "linux")]
fn start_login_observer(config_path: PathBuf) {
    std::thread::spawn(move || {
        let mut settings = wait::FileWatch::new(&[&config_path]);
        // Off is only acted on once it is chosen here, so that a service which was turned on
        // with systemctl stays on.
        let mut known = false;
        loop {
            if let Ok(config) = AppConfig::load_from(&config_path) {
                let wanted = config.general.start_at_login;
                if wanted != known {
                    known = wanted;
                    let action = if wanted { "enable" } else { "disable" };
                    let done = command_output(ProcessCommand::new("systemctl").args([
                        "--user",
                        action,
                        "smalltalkai-linux.service",
                    ]));
                    eprintln!("[{APP}] start at login: {action} ok={}", done.is_some());
                }
            }
            settings.wait(&[], None);
        }
    });
}

#[cfg(target_os = "linux")]
fn grow_clipboard_cache_backoff(delay: Duration) -> Duration {
    (delay * 2).min(Duration::from_secs(30))
}

#[cfg(target_os = "linux")]
fn start_linux_hotkeys() -> Result<()> {
    let requested = AppConfig::load()?.general.linux_hotkey_backend;
    write_hotkey_backend_state(requested, requested, "starting", None)?;
    std::thread::spawn(move || hotkey_supervisor(requested));
    Ok(())
}

#[cfg(target_os = "linux")]
fn hotkey_supervisor(requested: LinuxHotkeyBackend) {
    let mut retry = Duration::from_secs(1);
    loop {
        refresh_graphical_environment();
        let wayland = is_wayland_session();
        let has_x11 = std::env::var_os("DISPLAY").is_some();
        let resolved = requested;
        if !wayland && !has_x11 {
            let _ = write_hotkey_backend_state(
                requested,
                resolved,
                "waiting_for_desktop",
                Some("Waiting for the graphical session environment"),
            );
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        eprintln!(
            "[{APP}] shortcut backend={} session={} desktop={}",
            hotkey_backend_label(resolved),
            std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".to_owned()),
            std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".to_owned())
        );
        let result = match resolved {
            LinuxHotkeyBackend::Portal => futures_lite::future::block_on(portal_shortcuts_loop()),
            LinuxHotkeyBackend::X11 if wayland => {
                let message = "Native X11 shortcuts cannot observe native Wayland applications";
                let _ = write_hotkey_backend_state(
                    requested,
                    LinuxHotkeyBackend::Desktop,
                    "needs_setup",
                    Some(message),
                );
                return;
            }
            LinuxHotkeyBackend::X11 => x11_shortcuts_loop(),
            LinuxHotkeyBackend::Desktop => {
                let _ = write_hotkey_backend_state(requested, resolved, "needs_setup", None);
                return;
            }
        };
        let error = match result {
            // The shortcuts changed. Listen for the new ones right away.
            Ok(()) => {
                retry = Duration::from_secs(1);
                continue;
            }
            Err(error) => format!("{error:#}"),
        };
        eprintln!(
            "[{APP}] {} shortcut listener unavailable; retrying in {}s: {error}",
            hotkey_backend_label(resolved),
            retry.as_secs()
        );
        let _ = write_shortcut_state(Vec::new());
        let _ = write_hotkey_backend_state(requested, resolved, "retrying", Some(&error));
        std::thread::sleep(retry);
        retry = (retry * 2).min(Duration::from_secs(30));
    }
}

#[cfg(target_os = "linux")]
fn hotkey_backend_label(backend: LinuxHotkeyBackend) -> &'static str {
    match backend {
        LinuxHotkeyBackend::Portal => "portal",
        LinuxHotkeyBackend::X11 => "X11",
        LinuxHotkeyBackend::Desktop => "desktop-managed",
    }
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(target_os = "linux")]
fn wait_for_graphical_environment(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        refresh_graphical_environment();
        if is_wayland_session() || std::env::var_os("DISPLAY").is_some() {
            return;
        }
        if Instant::now() >= deadline {
            eprintln!("[{APP}] graphical environment was not ready after {timeout:?}; shortcut registration will keep retrying");
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(target_os = "linux")]
fn refresh_graphical_environment() {
    let Some(output) =
        command_output(ProcessCommand::new("systemctl").args(["--user", "show-environment"]))
    else {
        return;
    };
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if matches!(
            key,
            "DISPLAY"
                | "WAYLAND_DISPLAY"
                | "XDG_SESSION_TYPE"
                | "XDG_CURRENT_DESKTOP"
                | "HYPRLAND_INSTANCE_SIGNATURE"
                | "DBUS_SESSION_BUS_ADDRESS"
        ) && !value.is_empty()
        {
            std::env::set_var(key, value);
        }
    }
}

struct RuntimeMarkerGuard;

impl Drop for RuntimeMarkerGuard {
    fn drop(&mut self) {
        cleanup_runtime_markers();
    }
}

fn cleanup_runtime_markers() {
    for path in [
        pid_file(),
        state_file(),
        shortcut_request_file(),
        shortcut_result_file(),
    ] {
        let _ = fs::remove_file(path);
    }
    if let Ok(previous) = read_session() {
        let _ = write_session(&SessionState {
            recording: false,
            session_id: next_session_id(previous.session_id),
            updated_at: now_secs(),
        });
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
struct LinuxTray {
    locale: Locale,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "smalltalkai".to_owned()
    }

    fn title(&self) -> String {
        "SmallTalkAI".to_owned()
    }

    fn text_direction(&self) -> ksni::TextDirection {
        if self.locale == Locale::Ar {
            ksni::TextDirection::RightToLeft
        } else {
            ksni::TextDirection::LeftToRight
        }
    }

    fn icon_name(&self) -> String {
        "smalltalkai".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        static ICONS: std::sync::OnceLock<Vec<ksni::Icon>> = std::sync::OnceLock::new();
        ICONS
            .get_or_init(|| {
                let sizes: &[&[u8]] = &[
                    include_bytes!("../../icons/hicolor/16x16/apps/smalltalkai.png"),
                    include_bytes!("../../icons/hicolor/22x22/apps/smalltalkai.png"),
                    include_bytes!("../../icons/hicolor/24x24/apps/smalltalkai.png"),
                    include_bytes!("../../icons/hicolor/32x32/apps/smalltalkai.png"),
                    include_bytes!("../../icons/hicolor/48x48/apps/smalltalkai.png"),
                ];
                sizes
                    .iter()
                    .filter_map(|bytes| {
                        let png = image::load_from_memory(bytes).ok()?.into_rgba8();
                        let (width, height) = png.dimensions();
                        let mut data = png.into_raw();
                        for pixel in data.as_chunks_mut::<4>().0 {
                            pixel.rotate_right(1);
                        }
                        Some(ksni::Icon {
                            width: width as i32,
                            height: height as i32,
                            data,
                        })
                    })
                    .collect()
            })
            .clone()
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "SmallTalkAI".to_owned(),
            description: smalltalkai::localization::translate(self.locale, "menu.tip", &[]),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if let Err(error) = settings() {
            eprintln!("[{APP}] tray settings action failed: {error:#}");
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};

        #[derive(serde::Deserialize)]
        struct Item<'a> {
            action: &'a str,
            label: &'a str,
            alternate: Option<&'a str>,
            linux_icon: Option<&'a str>,
        }

        static GROUPS: std::sync::LazyLock<Vec<Vec<Item<'static>>>> =
            std::sync::LazyLock::new(|| {
                serde_json::from_str(include_str!("../../assets/tray-menu.json"))
                    .expect("validated shared tray menu")
            });

        let recording = read_session().is_ok_and(|state| state.recording);
        let mut menu = Vec::new();
        for group in GROUPS.iter() {
            let items = group.iter().filter_map(|item| {
                let icon = item.linux_icon?;
                let action = item.action;
                let label = if recording {
                    item.alternate.unwrap_or(item.label)
                } else {
                    item.label
                };
                Some(
                    StandardItem {
                        label: smalltalkai::localization::translate(self.locale, label, &[]),
                        icon_name: icon.to_owned(),
                        activate: Box::new(move |_| {
                            std::thread::spawn(move || {
                                if let Err(error) = activate_tray_action(action) {
                                    eprintln!("[{APP}] tray {action} failed: {error:#}");
                                }
                            });
                        }),
                        ..Default::default()
                    }
                    .into(),
                )
            });
            let mut items = items.peekable();
            if items.peek().is_none() {
                continue;
            }
            if !menu.is_empty() {
                menu.push(MenuItem::Separator);
            }
            menu.extend(items);
        }
        menu
    }
}

#[cfg(target_os = "linux")]
fn activate_tray_action(action: &str) -> Result<()> {
    match action {
        "record" => toggle_recording(RecordingSource::Tray, 90.0, false),
        "read_region" | "read_along" | "copy_region" => {
            smalltalkai::reader::action(action, "").map(drop)
        }
        "abort" => cancel(false),
        "settings" => settings(),
        "unload" => unload_all_models(),
        "subtitles" => subtitles(Switch::Toggle),
        "exit" => shutdown(),
        _ => bail!("unknown Linux tray action: {action}"),
    }
}

#[cfg(target_os = "linux")]
fn start_linux_tray() -> Option<ksni::blocking::Handle<LinuxTray>> {
    use ksni::blocking::TrayMethods;
    let locale = saved_ui_locale();
    match (LinuxTray { locale }).assume_sni_available(true).spawn() {
        Ok(handle) => {
            let watcher = handle.clone();
            std::thread::spawn(move || {
                let mut files = wait::FileWatch::new(&[&AppConfig::config_path(), &session_file()]);
                let mut previous = (locale, false);
                loop {
                    files.wait(&[], None);
                    let next = (
                        saved_ui_locale(),
                        read_session().is_ok_and(|state| state.recording),
                    );
                    if next != previous {
                        let locale = next.0;
                        watcher.update(move |tray| tray.locale = locale);
                        previous = next;
                    }
                }
            });
            Some(handle)
        }
        Err(error) => {
            eprintln!("[{APP}] system tray unavailable: {error}");
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn saved_ui_locale() -> Locale {
    let language = fs::read(AppConfig::config_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|value| serde_json::from_value(value["general"]["ui_language"].clone()).ok())
        .unwrap_or_default();
    smalltalkai::localization::resolve(language)
}

fn toggle(timeout_s: f64, shift_insert: bool) -> Result<()> {
    toggle_recording(RecordingSource::Command, timeout_s, shift_insert)
}

fn toggle_recording(source: RecordingSource, timeout_s: f64, shift_insert: bool) -> Result<()> {
    let action = DICTATION_ACTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_service()?;
    let state = read_session()?;
    match recording_transition(state.recording) {
        RecordingTransition::Stop => {
            println!(
                "[{APP}] recording stop requested source={} session={}",
                source.label(),
                state.session_id
            );
            let pending = request_stop_recording(state.session_id)?;
            drop(action);
            finish_stop_recording(pending, timeout_s, shift_insert)
        }
        RecordingTransition::Start => {
            let session_id = next_session_id(state.session_id);
            let next_state = SessionState {
                recording: true,
                session_id,
                updated_at: now_secs(),
            };
            // Publish the new generation before IPC so an older helper that is
            // waiting to deliver text cannot race the replacement recording.
            write_session(&next_state)?;
            let result = match service_request(
                ShellCommand::StartRecording {
                    session_id,
                    target_window: None,
                    preview_language: None,
                },
                Duration::from_secs(35),
            ) {
                Ok(result) => result,
                Err(error) => {
                    let _ = write_session(&state);
                    return Err(error);
                }
            };
            if result
                .values
                .get("recording")
                .is_some_and(|value| value == "skipped")
            {
                write_session(&SessionState {
                    recording: false,
                    ..next_state
                })?;
                return Ok(());
            }
            write_seq(read_seq()?.max(max_event_seq(&result.events)))?;
            println!(
                "[{APP}] recording started source={} session={session_id}",
                source.label()
            );
            Ok(())
        }
    }
}

fn stop(timeout_s: f64, shift_insert: bool) -> Result<()> {
    let action = DICTATION_ACTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_service()?;
    let state = read_session()?;
    if !state.recording {
        return Ok(());
    }
    let session_id = if state.session_id == 0 {
        next_session_id(0)
    } else {
        state.session_id
    };
    let pending = request_stop_recording(session_id)?;
    drop(action);
    finish_stop_recording(pending, timeout_s, shift_insert)
}

#[derive(Debug)]
struct PendingTranscript {
    session_id: u64,
    after: u64,
    initial: TranscriptOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TranscriptOutcome {
    Pending,
    Transcript(String),
    Terminal,
}

fn request_stop_recording(session_id: u64) -> Result<PendingTranscript> {
    let after = read_seq()?;
    let result = service_request(
        ShellCommand::StopRecording { session_id },
        Duration::from_secs(35),
    )?;
    write_session(&SessionState {
        recording: false,
        session_id,
        updated_at: now_secs(),
    })?;
    let after = after.max(max_event_seq(&result.events));
    let initial = transcript_outcome(&result.events, session_id);
    write_seq(after)?;
    Ok(PendingTranscript {
        session_id,
        after,
        initial,
    })
}

fn finish_stop_recording(
    pending: PendingTranscript,
    timeout_s: f64,
    shift_insert: bool,
) -> Result<()> {
    let outcome = match pending.initial {
        TranscriptOutcome::Pending => {
            wait_for_transcript(pending.session_id, pending.after, timeout_s)?
        }
        outcome => outcome,
    };
    let TranscriptOutcome::Transcript(transcript) = outcome else {
        println!(
            "[{APP}] no transcript produced for session={}",
            pending.session_id
        );
        return Ok(());
    };
    if !delivery_session_is_current(&read_session()?, pending.session_id) {
        signal_delivery_complete(pending.session_id)?;
        println!(
            "[{APP}] discarded superseded transcript session={}",
            pending.session_id
        );
        return Ok(());
    }
    let delivery = (|| -> Result<(&'static str, usize)> {
        let text = transform_text(&transcript)?;
        if !delivery_session_is_current(&read_session()?, pending.session_id) {
            bail!("dictation was superseded before delivery");
        }
        remember_delivery(pending.session_id, &text)?;
        let action = deliver_text(&text, shift_insert, pending.session_id)?;
        Ok((action, text.chars().count()))
    })();
    let completion = signal_delivery_complete(pending.session_id);
    let (action, chars) = delivery?;
    completion?;
    println!("[{APP}] {action} transcript chars={chars}");
    Ok(())
}

fn delivery_session_is_current(state: &SessionState, session_id: u64) -> bool {
    !state.recording && state.session_id == session_id
}

fn signal_delivery_complete(session_id: u64) -> Result<()> {
    service_request(ShellCommand::DeliveryComplete { session_id }, QUICK)?;
    Ok(())
}

/// Asks the capture service directly. Refusals are returned as errors.
fn service_request(command: ShellCommand, timeout: Duration) -> Result<ShellResponse> {
    let response = smalltalkai::common::service_client::request(&state_file(), command, timeout)?;
    anyhow::ensure!(response.ok, "{}", response.message);
    Ok(response)
}

fn remember_delivery(session_id: u64, text: &str) -> Result<()> {
    if !text.is_empty() && text.len() <= 1024 * 1024 {
        service_request(
            ShellCommand::RememberDelivery {
                session_id,
                text: text.to_owned(),
            },
            QUICK,
        )?;
    }
    Ok(())
}

fn retry_delivery() -> Result<()> {
    retry_delivery_with_release(None)
}

fn retry_delivery_with_release(released: Option<std::sync::mpsc::Receiver<()>>) -> Result<()> {
    let result = retry_delivery_inner(released);
    if result.is_err() {
        shell_notice("notice.retryFailed", true);
    }
    result
}

fn shell_notice(id: &str, warning: bool) {
    #[cfg(target_os = "linux")]
    let text = smalltalkai::localization::translate(saved_ui_locale(), id, &[]);
    #[cfg(not(target_os = "linux"))]
    let text = tr(id);
    let _ = service_request(
        ShellCommand::ShowNotice {
            level: if warning {
                NoticeLevel::Warning
            } else {
                NoticeLevel::Info
            },
            text,
        },
        QUICK,
    );
}

fn retry_delivery_inner(released: Option<std::sync::mpsc::Receiver<()>>) -> Result<()> {
    let action = DICTATION_ACTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !AppConfig::load()?.general.enabled {
        shell_notice("notice.retryDisabled", true);
        return Ok(());
    }
    let response = service_request(ShellCommand::LastDelivery, QUICK).ok();
    let dictation_at = response
        .as_ref()
        .and_then(|response| response.values.get("remembered_at_ms"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if smalltalkai::reader::repeat_if_newer(dictation_at)? {
        println!("[{APP}] repeated last reading action");
        return Ok(());
    }
    let Some(text) = response
        .as_ref()
        .and_then(|response| response.values.get("text"))
        .filter(|text| !text.is_empty())
    else {
        shell_notice("notice.retryEmpty", true);
        return Ok(());
    };
    invalidate_delivery_session()?;
    service_request(ShellCommand::Cancel, QUICK)?;
    let session_id = read_session()?.session_id;
    service_request(ShellCommand::BeginDelivery { session_id }, QUICK)?;
    drop(action);
    let result = (|| {
        if let Some(released) = released {
            loop {
                anyhow::ensure!(
                    read_session()
                        .is_ok_and(|state| delivery_session_is_current(&state, session_id)),
                    "retry superseded while waiting for release"
                );
                match released.recv_timeout(Duration::from_millis(50)) {
                    Ok(()) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        #[cfg(target_os = "linux")]
        wait_retry_modifiers()?;
        // The cached text is already transformed. Never add another trailing space.
        deliver_text(text, false, session_id)
    })();
    // Complete on failure too; a failed retry must not leave a permanent overlay.
    let _ = service_request(ShellCommand::DeliveryComplete { session_id }, QUICK);
    let outcome = result?;
    shell_notice(retry_outcome_notice(outcome), outcome == "copied");
    println!("[{APP}] retry: {outcome}");
    Ok(())
}

fn retry_outcome_notice(outcome: &str) -> &'static str {
    match outcome {
        "copied" => "notice.retryCopied",
        "cancelled" => "notice.cancelled",
        _ => "notice.retrySent",
    }
}

#[cfg(target_os = "linux")]
fn wait_retry_modifiers() -> Result<()> {
    // Wayland exposes shortcut deactivation, not the global physical key state.
    // Allow its release events to settle before sending another chord.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        std::thread::sleep(Duration::from_millis(150));
        return Ok(());
    }
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    let modifiers = KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if connection.query_pointer(root)?.reply()?.mask & modifiers == KeyButMask::default() {
            return Ok(());
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "release the shortcut modifiers before retrying"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn cancel(wait_for_reader: bool) -> Result<()> {
    // Keep dictation cancellation independent of the Reader's IPC timeout.
    let reader = std::thread::Builder::new()
        .name("reader-abort".into())
        .spawn(|| {
            if let Err(error) = smalltalkai::reader::action("stop", "") {
                eprintln!("[{APP}] reader stop failed: {error:#}");
            }
        });
    let dictation = cancel_dictation();
    match reader {
        Ok(worker) if wait_for_reader => {
            // The one-shot CLI must keep the worker alive until it reaps its child.
            let _ = worker.join();
        }
        Err(error) => eprintln!("[{APP}] could not start reader stop: {error}"),
        Ok(_) => {}
    }
    dictation
}

fn cancel_dictation() -> Result<()> {
    let _action = DICTATION_ACTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_service()?;
    invalidate_delivery_session()?;
    service_request(ShellCommand::Cancel, QUICK)?;
    // A portal shortcut can run in the long-lived daemon after Settings saves
    // another locale. Resolve this notice from disk rather than startup state.
    shell_notice("notice.cancelled", true);
    println!("[{APP}] cancelled");
    Ok(())
}

fn unload_model() -> Result<()> {
    ensure_service()?;
    service_request(ShellCommand::UnloadModel, QUICK)?;
    println!("[{APP}] unload requested");
    Ok(())
}

#[cfg(target_os = "linux")]
fn unload_all_models() -> Result<()> {
    let aborted = cancel(false);
    let speech = unload_model();
    let reader = smalltalkai::reader::action("unload", "");
    aborted?;
    speech?;
    reader?;
    Ok(())
}

fn invalidate_delivery_session() -> Result<()> {
    let state = read_session()?;
    write_session(&SessionState {
        recording: false,
        session_id: next_session_id(state.session_id),
        updated_at: now_secs(),
    })
}

fn shutdown() -> Result<()> {
    if smalltalkai::reader::status().is_some() {
        let _ = smalltalkai::reader::action("shutdown", "");
    }
    // systemd's ExecStop can run after the tray has already stopped capture.
    let capture_state = state_file();
    if !capture_state.try_exists()? {
        return Ok(());
    }
    invalidate_delivery_session()?;
    match service_request(ShellCommand::Shutdown, QUICK) {
        Ok(_) => println!("[{APP}] shutdown requested"),
        Err(_) if !capture_state.try_exists()? => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

fn status() -> Result<()> {
    let result = smalltalkai::common::service_client::request(
        &state_file(),
        ShellCommand::Ping,
        Duration::from_secs(3),
    )
    .unwrap_or_else(|error| ShellResponse::error(format!("{error:#}")));
    print!(
        "{}",
        smalltalkai::common::service_command::render_response(result.clone())
    );
    println!("token_file\t{}", token_file().display());
    println!("state_file\t{}", state_file().display());
    println!("session_file\t{}", session_file().display());
    if result.ok {
        Ok(())
    } else {
        bail!("{}", result.message)
    }
}

/// The service says in its tooltip what went wrong.
fn subtitles(state: Switch) -> Result<()> {
    let on = state.wanted();
    service_request(ShellCommand::Subtitles { on }, QUICK).map(drop)
}
fn lock_subtitles(state: Switch) -> Result<()> {
    let locked = state.wanted();
    service_request(ShellCommand::SubtitlesLock { locked }, QUICK).map(drop)
}

fn print_shortcut_commands() -> Result<()> {
    let exe = find_exe("smalltalkai-linux").unwrap_or_else(|_| std::env::current_exe().unwrap());
    println!("Toggle dictation: {} toggle", exe.display());
    println!("Cancel dictation: {} cancel", exe.display());
    println!("Retry last action: {} repeat", exe.display());
    println!("Show shortcuts: {} show-shortcuts", exe.display());
    println!("Read selection:   {} read-selection", exe.display());
    println!("Listen to copies: {} listen-clipboard", exe.display());
    println!("Read screen:      {} read-region", exe.display());
    println!("Read along:       {} read-along", exe.display());
    println!("Copy screen text: {} copy-region", exe.display());
    println!("Switch delivery:  {} cycle-delivery", exe.display());
    println!("Toggle AI cleanup: {} toggle-cleanup", exe.display());
    println!("Subtitles:        {} subtitles", exe.display());
    println!("Lock subtitles:   {} subtitles-lock", exe.display());
    println!("Unload model:     {} unload-model", exe.display());
    println!("Start program:    systemctl --user start smalltalkai-linux.service");
    println!("Close program:    {} shutdown", exe.display());
    Ok(())
}

fn settings() -> Result<()> {
    ensure_dirs()?;
    let executable = find_exe("smalltalkai-settings")?;
    let mut command = ProcessCommand::new(executable);
    command.arg("--state-file").arg(state_file());
    let mut child = command.spawn().context("starting SmallTalkAI Settings")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn launch() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let status = ProcessCommand::new("systemctl")
            .args(["--user", "start", "smalltalkai-linux.service"])
            .status()
            .context("starting the SmallTalkAI user service")?;
        anyhow::ensure!(status.success(), "systemd could not start SmallTalkAI");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if service_request(ShellCommand::Ping, Duration::from_secs(1)).is_ok() {
                return settings();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        bail!("SmallTalkAI started, but capture did not become ready within 10 seconds")
    }
    #[cfg(not(target_os = "linux"))]
    {
        settings()
    }
}

fn show_shortcuts() -> Result<()> {
    service_request(ShellCommand::ShowShortcuts, QUICK)?;
    Ok(())
}

fn configure_shortcuts() -> Result<()> {
    let config = AppConfig::load()?;
    let uses_portal = config.general.linux_hotkey_backend == LinuxHotkeyBackend::Portal;
    if uses_portal {
        anyhow::ensure!(
            pid_file().exists(),
            "SmallTalkAI is not running; start the app before setting up shortcuts"
        );
        let request = shortcut_request_file();
        let result = shortcut_result_file();
        let _ = fs::remove_file(&result);
        fs::write(&request, format!("{}\n", now_secs()))
            .context("requesting portal shortcut configuration")?;
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while std::time::Instant::now() < deadline {
            if let Ok(message) = fs::read_to_string(&result) {
                let _ = fs::remove_file(&result);
                if let Some(error) = message.strip_prefix("error:") {
                    bail!("Portal shortcut configuration failed: {}", error.trim());
                }
                println!("[{APP}] {}", message.trim());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_file(&request);
        let detail = fs::read_to_string(hotkey_backend_state_file())
            .ok()
            .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
            .and_then(|state| state["error"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "the shortcut portal has not become ready; finish any pending permission dialog and try again".to_owned());
        bail!("Portal shortcut configuration did not respond: {detail}");
    }
    for (program, argument) in [
        ("kcmshell6", "kcm_keys"),
        ("systemsettings", "kcm_keys"),
        ("kcmshell5", "keys"),
        ("systemsettings5", "keys"),
        ("gnome-control-center", "keyboard"),
    ] {
        if command_exists(program) {
            ProcessCommand::new(program)
                .arg(argument)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .with_context(|| format!("opening {program}"))?;
            println!("[{APP}] opened desktop shortcut settings with {program}");
            return Ok(());
        }
    }
    print_shortcut_commands()?;
    bail!("No desktop shortcut settings application was detected; bind the commands printed above")
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
enum PortalEvent {
    Restarted,
    Activated(String),
    Deactivated(String),
    Changed(Vec<(String, String)>),
    Closed,
    Request,
    Compositor,
    Settings,
}

/// The portal's own way to write keys: `Meta+Shift+Z` is `LOGO+SHIFT+z`.
#[cfg(target_os = "linux")]
fn portal_trigger(chord: &str) -> Option<String> {
    let parts: Vec<_> = chord.split('+').map(str::trim).collect();
    let (key, modifiers) = parts.split_last()?;
    let mut trigger = Vec::new();
    for modifier in modifiers {
        trigger.push(match modifier.to_ascii_lowercase().as_str() {
            "meta" | "super" | "win" => "LOGO",
            "ctrl" | "control" => "CTRL",
            "alt" => "ALT",
            "shift" => "SHIFT",
            _ => return None,
        });
    }
    let key = match key.to_ascii_lowercase().as_str() {
        "" | "none" | "capslock" => return None,
        "enter" | "return" => "Return".to_owned(),
        "esc" | "escape" => "Escape".to_owned(),
        "pageup" | "pgup" => "Page_Up".to_owned(),
        "pagedown" | "pgdown" | "pgdn" => "Page_Down".to_owned(),
        "tab" | "insert" | "delete" | "home" | "end" | "left" | "right" | "up" | "down" => {
            key[..1].to_ascii_uppercase() + &key[1..].to_ascii_lowercase()
        }
        "backspace" => "BackSpace".to_owned(),
        name if name.len() > 1 && name.starts_with('f') => name.to_ascii_uppercase(),
        name => name.to_owned(),
    };
    trigger.push(&key);
    Some(trigger.join("+"))
}

#[cfg(target_os = "linux")]
async fn portal_shortcuts_loop() -> Result<()> {
    use ashpd::desktop::global_shortcuts::{
        BindShortcutsOptions, ConfigureShortcutsOptions, GlobalShortcuts, NewShortcut,
    };
    use ashpd::desktop::CreateSessionOptions;
    use ashpd::zbus;
    use futures_lite::FutureExt;
    use futures_util::{FutureExt as FuturesUtilFutureExt, StreamExt};

    match ashpd::register_host_app(PORTAL_APP_ID.parse()?).await {
        // Portals before 1.19 have no register and look at the service's name instead.
        Ok(()) | Err(ashpd::Error::PortalNotFound(_)) => {}
        // Since 1.22 a connection can only register once, and this runs again for every change
        // of the shortcuts. The first registration still holds.
        Err(error) if error.to_string().contains("already associated") => {}
        Err(error) => return Err(error.into()),
    }
    let portal = GlobalShortcuts::new().await?;
    // A portal that stops or crashes forgets the session without closing it. So does the
    // desktop's own part of it, which has a name of its own.
    let restarted = portal.receive_owner_changed().await?;
    let restarted = StreamExt::map(restarted, |_| ());
    let parts = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns("org.freedesktop.impl.portal")
        .build()?;
    let parts = zbus::MessageStream::for_match_rule(parts, portal.connection(), None).await?;
    let parts = StreamExt::filter_map(parts, |message| {
        let stopped = message.is_ok_and(|message| {
            let names = message.body();
            let names = names.deserialize::<(&str, &str, &str)>();
            names.is_ok_and(|(_, old, new)| !old.is_empty() && new.is_empty())
        });
        std::future::ready(stopped.then_some(()))
    });
    let mut restarted = futures_util::stream::select(restarted, parts);
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await?;
    let locale = saved_ui_locale();
    let config = AppConfig::load()?;
    let label = |action: &smalltalkai::shortcuts::Shortcut| {
        smalltalkai::localization::translate(locale, action.label, &[])
    };
    let chord = |id: &str| {
        smalltalkai::shortcuts::configured(&config, Some(&config.reading.shortcuts))
            .find(|(configured, chord)| *configured == id && !hotkey_is_none(chord))
            .map(|(_, chord)| chord.to_owned())
    };
    let shortcuts: Vec<_> = smalltalkai::shortcuts::ACTIONS
        .iter()
        .map(|action| {
            // The desktop still decides, but without a suggestion every action starts unassigned.
            let suggested = chord(action.id).and_then(|chord| portal_trigger(&chord));
            NewShortcut::new(action.id, label(action)).preferred_trigger(suggested.as_deref())
        })
        .collect();
    let request = portal
        .bind_shortcuts(&session, &shortcuts, None, BindShortcutsOptions::default())
        .await?;
    let bound = request.response()?;
    let mut hyprland = if hyprland::running() {
        let wanted = smalltalkai::shortcuts::ACTIONS
            .iter()
            .filter_map(|action| {
                let chord = hyprland::Chord::parse(&chord(action.id)?)?;
                Some((action.id.to_owned(), label(action), chord))
            })
            .collect();
        let events = hyprland::Events::connect()?;
        let mut keys = hyprland::Shortcuts::bind(PORTAL_APP_ID, wanted)?;
        write_shortcut_state(keys.apply()?)?;
        Some((keys, events))
    } else {
        write_shortcut_state(
            bound
                .shortcuts()
                .iter()
                .map(|item| (item.id().to_owned(), item.trigger_description().to_owned()))
                .collect(),
        )?;
        None
    };
    let mut settings = wait::FileWatch::new(&[&AppConfig::config_path()]);
    let requested = config.general.linux_hotkey_backend;
    write_hotkey_backend_state(requested, LinuxHotkeyBackend::Portal, "active", None)?;
    let mut activated = portal.receive_activated().await?;
    let mut deactivated = portal.receive_deactivated().await?;
    let mut changed = portal.receive_shortcuts_changed().await?;
    let mut closed = session.receive_closed().await?;
    let mut requests = wait::FileWatch::new(&[&shortcut_request_file()]);
    // One request may already wait from before the portal was ready.
    let mut check_requests = shortcut_request_file().exists();
    loop {
        let activation = FuturesUtilFutureExt::map(activated.next(), |value| {
            value
                .map(|item| PortalEvent::Activated(item.shortcut_id().to_owned()))
                .unwrap_or(PortalEvent::Closed)
        });
        let deactivation = FuturesUtilFutureExt::map(deactivated.next(), |value| {
            value
                .map(|item| PortalEvent::Deactivated(item.shortcut_id().to_owned()))
                .unwrap_or(PortalEvent::Closed)
        });
        let shortcut_change = FuturesUtilFutureExt::map(changed.next(), |value| {
            value
                .map(|item| {
                    PortalEvent::Changed(
                        item.shortcuts()
                            .iter()
                            .map(|shortcut| {
                                (
                                    shortcut.id().to_owned(),
                                    shortcut.trigger_description().to_owned(),
                                )
                            })
                            .collect(),
                    )
                })
                .unwrap_or(PortalEvent::Closed)
        });
        let session_closed = FuturesUtilFutureExt::map(closed.next(), |_| PortalEvent::Closed);
        let request = async {
            if !std::mem::take(&mut check_requests) {
                match requests
                    .descriptor()
                    .and_then(|descriptor| async_io::Async::new_nonblocking(descriptor).ok())
                {
                    Some(descriptor) => drop(descriptor.readable().await),
                    None => drop(async_io::Timer::after(Duration::from_millis(250)).await),
                }
            }
            PortalEvent::Request
        };
        // Only Hyprland takes its keys from Settings. Other desktops keep their own.
        let own_keys = async {
            let Some((_, events)) = &hyprland else {
                return std::future::pending().await;
            };
            let news = async {
                match async_io::Async::new_nonblocking(&events.stream) {
                    Ok(stream) => drop(stream.readable().await),
                    Err(_) => drop(async_io::Timer::after(Duration::from_secs(1)).await),
                }
                PortalEvent::Compositor
            };
            let saved = async {
                match settings
                    .descriptor()
                    .and_then(|descriptor| async_io::Async::new_nonblocking(descriptor).ok())
                {
                    Some(descriptor) => drop(descriptor.readable().await),
                    None => drop(async_io::Timer::after(Duration::from_secs(1)).await),
                }
                PortalEvent::Settings
            };
            news.or(saved).await
        };
        let event = activation
            .or(deactivation)
            .or(shortcut_change)
            .or(session_closed)
            .or(FuturesUtilFutureExt::map(restarted.next(), |_| {
                PortalEvent::Restarted
            }))
            .or(request)
            .or(own_keys)
            .await;
        match event {
            PortalEvent::Activated(id) => {
                if !portal_activation_allowed(&id) {
                    continue;
                }
                eprintln!("[{APP}] portal shortcut activated id={id}");
                dispatch_shortcut_activation(id);
            }
            PortalEvent::Deactivated(id) => {
                dispatch_shortcut_deactivation(id);
            }
            PortalEvent::Changed(shortcuts) if hyprland.is_none() => {
                write_shortcut_state(shortcuts)?
            }
            PortalEvent::Changed(_) => {}
            PortalEvent::Compositor => {
                if let Some((keys, events)) = &mut hyprland {
                    if events.reloaded()? {
                        eprintln!("[{APP}] Hyprland loaded its configuration again; binding keys");
                        write_shortcut_state(keys.apply()?)?;
                    }
                }
            }
            PortalEvent::Settings => {
                settings.changed();
                // A half-written file says nothing yet. The next write wakes this again.
                if AppConfig::load().is_ok_and(|next| {
                    next.general != config.general
                        || next.reading.shortcuts != config.reading.shortcuts
                }) {
                    return Ok(());
                }
            }
            ended @ (PortalEvent::Closed | PortalEvent::Restarted) => {
                // Dropping the sender abandons a held retry when its portal
                // session disappears; it must not paste after reconnecting.
                retry_shortcut_gate()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pending
                    .take();
                let _ = write_shortcut_state(Vec::new());
                if matches!(ended, PortalEvent::Restarted) {
                    eprintln!("[{APP}] the desktop portal restarted; asking for the keys again");
                    return Ok(());
                }
                bail!("GlobalShortcuts portal session closed");
            }
            PortalEvent::Request => {
                requests.changed();
                if shortcut_request_file().exists() {
                    let _ = fs::remove_file(shortcut_request_file());
                    let result = if portal.version() >= 2 {
                        portal
                            .configure_shortcuts(
                                &session,
                                None,
                                ConfigureShortcutsOptions::default(),
                            )
                            .await
                            .map(|_| "portal shortcut configuration opened".to_owned())
                            .map_err(|error| error.to_string())
                    } else {
                        Err(
                            "GlobalShortcuts portal version 1 does not support ConfigureShortcuts"
                                .to_owned(),
                        )
                    };
                    let body = match result {
                        Ok(message) => message,
                        Err(error) => format!("error: {error}"),
                    };
                    let _ = fs::write(shortcut_result_file(), body);
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
struct X11Shortcut {
    id: &'static str,
    keycode: u8,
    modifiers: u16,
    label: String,
}

#[cfg(target_os = "linux")]
fn enable_x11_detectable_autorepeat(connection: &impl x11rb::connection::Connection) -> Result<()> {
    // Do not interpret the synthetic release/press pairs of X11 autorepeat as
    // real releases. They would otherwise deliver a held retry repeatedly.
    {
        use x11rb::protocol::xkb::{ConnectionExt, PerClientFlag, ID};
        connection.xkb_use_extension(1, 0)?.reply()?;
        let flag = PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let reply = connection
            .xkb_per_client_flags(
                ID::USE_CORE_KBD.into(),
                flag,
                flag,
                0_u32.into(),
                0_u32.into(),
                0_u32.into(),
            )?
            .reply()?;
        anyhow::ensure!(
            reply.value & flag == flag,
            "X11 detectable autorepeat is unavailable"
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn x11_shortcuts_loop() -> Result<()> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, EventMask, Grab, GrabMode, ModMask};
    use x11rb::protocol::Event;

    let (connection, screen_index) =
        x11rb::connect(None).context("connecting to the X11 server")?;
    let root = connection.setup().roots[screen_index].root;
    enable_x11_detectable_autorepeat(&connection)?;
    let mut settings = wait::FileWatch::new(&[&AppConfig::config_path()]);
    let config = AppConfig::load()?;
    let shortcuts = smalltalkai::shortcuts::configured(&config, Some(&config.reading.shortcuts))
        .filter(|(_, chord)| !hotkey_is_none(chord))
        .map(|(id, chord)| parse_x11_shortcut(&connection, id, chord))
        .collect::<Result<Vec<_>>>()?;

    // Lock modifiers must not make an otherwise valid shortcut stop working.
    let lock_variants = [
        0_u16,
        u16::from(ModMask::LOCK),
        u16::from(ModMask::M2),
        u16::from(ModMask::LOCK | ModMask::M2),
    ];
    for shortcut in &shortcuts {
        for locks in lock_variants {
            connection
                .grab_key(
                    false,
                    root,
                    ModMask::from(shortcut.modifiers | locks),
                    shortcut.keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .check()
                .with_context(|| {
                    format!(
                        "shortcut {} conflicts with another X11 application",
                        shortcut.label
                    )
                })?;
        }
    }
    connection.change_window_attributes(
        root,
        &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
            .event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
    )?;
    connection.flush()?;
    write_shortcut_state(
        shortcuts
            .iter()
            .map(|item| (item.id.to_owned(), item.label.clone()))
            .collect(),
    )?;
    write_hotkey_backend_state(
        config.general.linux_hotkey_backend,
        LinuxHotkeyBackend::X11,
        "active",
        None,
    )?;

    let mut pressed = BTreeMap::new();
    loop {
        let Some(event) = connection.poll_for_event()? else {
            if settings.wait(&[connection.stream().as_fd()], None)
                // A half-written file says nothing yet. The next write wakes this again.
                && AppConfig::load().is_ok_and(|next| {
                    next.general != config.general
                        || next.reading.shortcuts != config.reading.shortcuts
                })
            {
                // Release the old keys before the next connection asks for its own.
                connection
                    .ungrab_key(Grab::ANY, root, ModMask::ANY)?
                    .check()?;
                return Ok(());
            }
            continue;
        };
        match event {
            Event::KeyPress(event) => {
                if let Some(shortcut) = shortcuts.iter().find(|item| {
                    item.keycode == event.detail
                        && modifiers_match(item.modifiers, event.state.into())
                }) {
                    if !pressed.contains_key(&event.detail)
                        && portal_activation_allowed(shortcut.id)
                    {
                        pressed.insert(event.detail, shortcut.id);
                        dispatch_shortcut_activation(shortcut.id.to_owned());
                    }
                }
            }
            Event::KeyRelease(event) => {
                // The user may release a modifier before the trigger key.
                if let Some(id) = pressed.remove(&event.detail) {
                    dispatch_shortcut_deactivation(id.to_owned());
                }
            }
            _ => {}
        }
    }
}

#[cfg(target_os = "linux")]
fn modifiers_match(expected: u16, actual: u16) -> bool {
    use x11rb::protocol::xproto::ModMask;
    let ignored = u16::from(ModMask::LOCK | ModMask::M2);
    actual & !ignored == expected
}

#[cfg(target_os = "linux")]
fn parse_x11_shortcut<C: x11rb::connection::Connection>(
    connection: &C,
    id: &'static str,
    chord: &str,
) -> Result<X11Shortcut> {
    use x11rb::protocol::xproto::{ConnectionExt, ModMask};
    let mut modifiers = 0_u16;
    let mut key = None;
    for part in chord
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "shift" => modifiers |= u16::from(ModMask::SHIFT),
            "ctrl" | "control" => modifiers |= u16::from(ModMask::CONTROL),
            "alt" => modifiers |= u16::from(ModMask::M1),
            "meta" | "super" | "win" => modifiers |= u16::from(ModMask::M4),
            "capslock" | "caps_lock" => bail!(
                "Caps Lock cannot be used safely as an X11 chord modifier; use Meta, Ctrl, Alt, or Shift"
            ),
            value if key.replace(value.to_owned()).is_some() => {
                bail!("hotkey {chord:?} contains more than one non-modifier key")
            }
            _ => {}
        }
    }
    let key = key.context("hotkey must contain one non-modifier key")?;
    let keysym = x11_keysym(&key).with_context(|| format!("unsupported X11 key {key:?}"))?;
    let setup = connection.setup();
    let count = setup.max_keycode - setup.min_keycode + 1;
    let reply = connection
        .get_keyboard_mapping(setup.min_keycode, count)?
        .reply()?;
    let per = usize::from(reply.keysyms_per_keycode);
    let keycode = reply
        .keysyms
        .chunks(per)
        .position(|symbols| symbols.contains(&keysym))
        .map(|offset| setup.min_keycode + offset as u8)
        .with_context(|| format!("key {key:?} is not present in the active X11 keyboard layout"))?;
    Ok(X11Shortcut {
        id,
        keycode,
        modifiers,
        label: chord.to_owned(),
    })
}

#[cfg(target_os = "linux")]
fn x11_keysym(key: &str) -> Option<u32> {
    let lower = key.to_ascii_lowercase();
    if lower.chars().count() == 1 {
        return lower.chars().next().map(u32::from);
    }
    match lower.as_str() {
        "space" => Some(0x20),
        "tab" => Some(0xff09),
        "enter" | "return" => Some(0xff0d),
        "escape" | "esc" => Some(0xff1b),
        "backspace" => Some(0xff08),
        "insert" => Some(0xff63),
        "delete" => Some(0xffff),
        "home" => Some(0xff50),
        "end" => Some(0xff57),
        "pageup" => Some(0xff55),
        "pagedown" => Some(0xff56),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        value if value.starts_with('f') => value[1..]
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=35).contains(n))
            .map(|n| 0xffbd + n),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn write_hotkey_backend_state(
    requested: LinuxHotkeyBackend,
    active: LinuxHotkeyBackend,
    status: &str,
    error: Option<&str>,
) -> Result<()> {
    let value = serde_json::json!({
        "requested": format!("{requested:?}").to_ascii_lowercase(),
        "active": format!("{active:?}").to_ascii_lowercase(),
        "status": status,
        "error": error,
    });
    fs::write(
        hotkey_backend_state_file(),
        serde_json::to_string_pretty(&value)? + "\n",
    )?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn portal_activation_allowed(id: &str) -> bool {
    static LAST: std::sync::OnceLock<Mutex<BTreeMap<String, Instant>>> = std::sync::OnceLock::new();
    let now = Instant::now();
    let mut last = LAST
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last
        .get(id)
        .is_some_and(|previous| now.duration_since(*previous) < Duration::from_millis(350))
    {
        return false;
    }
    last.insert(id.to_owned(), now);
    true
}

#[cfg(target_os = "linux")]
fn dispatch_shortcut_activation(id: String) {
    if id == "record" {
        let (state, _) = record_release_gate();
        state.lock().unwrap().pressed = true;
    }
    if id == "retry" {
        let Some(released) = retry_shortcut_gate()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .arm()
        else {
            return;
        };
        std::thread::spawn(move || {
            if let Err(error) = retry_delivery_with_release(Some(released)) {
                eprintln!("[{APP}] retry shortcut failed: {error:#}");
            }
        });
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = handle_portal_activation(&id) {
            eprintln!("[{APP}] shortcut {id} failed: {error:#}");
        }
    });
}

#[cfg(target_os = "linux")]
fn dispatch_shortcut_deactivation(id: String) {
    eprintln!("[{APP}] shortcut deactivated id={id}");
    if id == "record" {
        let (state, changed) = record_release_gate();
        let mut state = state.lock().unwrap();
        state.pressed = false;
        state.released_at = Some(Instant::now());
        changed.notify_all();
    }
    if id == "retry" {
        retry_shortcut_gate()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release();
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = handle_portal_deactivation(&id) {
            eprintln!("[{APP}] shortcut release {id} failed: {error:#}");
        }
    });
}

#[cfg(target_os = "linux")]
fn handle_portal_activation(id: &str) -> Result<()> {
    match id {
        "record" => {
            let config = AppConfig::load()?;
            if config.general.recording_mode == smalltalkai::config::RecordingMode::Hold
                && read_session()?.recording
            {
                Ok(())
            } else {
                toggle_recording(RecordingSource::Hotkey, 90.0, false)
            }
        }
        "cancel" => cancel(false),
        "delivery" => toggle_linux_delivery_mode(),
        "cleanup" => toggle_linux_cleanup(),
        "subtitles" => subtitles(Switch::Toggle),
        "subtitles-lock" => lock_subtitles(Switch::Toggle),
        "shortcuts" => show_shortcuts(),
        "read-selection" => smalltalkai::reader::action("read_selection", "").map(|_| ()),
        "read-region" => smalltalkai::reader::action("read_region", "").map(|_| ()),
        "read-along" => smalltalkai::reader::action("read_along", "").map(|_| ()),
        "copy-region" => smalltalkai::reader::action("copy_region", "").map(|_| ()),
        "listen-clipboard" => smalltalkai::reader::action("listen_clipboard", "").map(|_| ()),
        _ => Ok(()),
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct RecordReleaseState {
    pressed: bool,
    released_at: Option<Instant>,
}

#[cfg(target_os = "linux")]
fn record_release_gate() -> &'static (Mutex<RecordReleaseState>, std::sync::Condvar) {
    static GATE: std::sync::OnceLock<(Mutex<RecordReleaseState>, std::sync::Condvar)> =
        std::sync::OnceLock::new();
    GATE.get_or_init(|| {
        (
            Mutex::new(RecordReleaseState::default()),
            std::sync::Condvar::new(),
        )
    })
}

#[cfg(target_os = "linux")]
fn wait_record_release(is_current: &impl Fn() -> bool) -> Result<()> {
    let gate = record_release_gate();
    if gate.0.lock().unwrap().pressed {
        shell_notice("notice.recordRelease", false);
    }
    wait_record_release_on(gate, is_current)
}

#[cfg(target_os = "linux")]
fn wait_record_release_on(
    gate: &(Mutex<RecordReleaseState>, std::sync::Condvar),
    is_current: &impl Fn() -> bool,
) -> Result<()> {
    let (state, changed) = gate;
    let mut state = state.lock().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    if state.pressed {
        eprintln!("[{APP}] delivery waiting for recording shortcut release");
    }
    while state.pressed {
        anyhow::ensure!(
            is_current(),
            "dictation superseded while waiting for shortcut release"
        );
        anyhow::ensure!(
            Instant::now() < deadline,
            "release the recording shortcut before delivery; dictation kept for Retry"
        );
        state = changed
            .wait_timeout(state, Duration::from_millis(50))
            .unwrap()
            .0;
    }
    // Portal deactivation can precede the remaining modifier releases. Apply
    // the same settling window as Retry, only after a real recording release.
    let settle = state
        .released_at
        .map(|released| Duration::from_millis(150).saturating_sub(released.elapsed()));
    drop(state);
    if let Some(settle) = settle {
        std::thread::sleep(settle);
    }
    anyhow::ensure!(is_current(), "dictation superseded before delivery");
    Ok(())
}

// Arm synchronously before spawning work so a quick release cannot race the
// activation thread. Repeated Activated events do not queue more deliveries.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct RetryShortcutGate {
    pending: Option<std::sync::mpsc::Sender<()>>,
}

#[cfg(target_os = "linux")]
impl RetryShortcutGate {
    fn arm(&mut self) -> Option<std::sync::mpsc::Receiver<()>> {
        if self.pending.is_some() {
            return None;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.pending = Some(sender);
        Some(receiver)
    }

    fn release(&mut self) {
        if let Some(sender) = self.pending.take() {
            let _ = sender.send(());
        }
    }
}

#[cfg(target_os = "linux")]
fn retry_shortcut_gate() -> &'static Mutex<RetryShortcutGate> {
    static GATE: std::sync::OnceLock<Mutex<RetryShortcutGate>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| Mutex::new(RetryShortcutGate::default()))
}

#[cfg(target_os = "linux")]
fn handle_portal_deactivation(id: &str) -> Result<()> {
    if id != "record" {
        return Ok(());
    }
    if AppConfig::load().is_ok_and(|config| {
        config.general.recording_mode == smalltalkai::config::RecordingMode::Hold
    }) {
        stop(90.0, false)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn toggle_linux_delivery_mode() -> Result<()> {
    let (mode, language) = AppConfig::update(|config| {
        let modes = &config.output.enabled_delivery_modes;
        let current = modes
            .iter()
            .position(|mode| *mode == config.output.delivery_mode);
        let mode = modes[current.map_or(0, |index| (index + 1) % modes.len())];
        config.output.delivery_mode = mode;
        Ok((mode, config.general.ui_language))
    })?;
    let _ = service_request(ShellCommand::ReloadConfig, QUICK);
    smalltalkai::localization::set_language(language);
    let mode_id = match mode {
        TextDeliveryMode::SmartPaste => "delivery.smart_paste",
        TextDeliveryMode::Type => "delivery.type",
        TextDeliveryMode::Clipboard => "delivery.clipboard",
        TextDeliveryMode::PasteShiftInsert => "delivery.paste_shift_insert",
        TextDeliveryMode::PasteCtrlV => "delivery.paste_ctrl_v",
        TextDeliveryMode::PasteCtrlShiftV => "delivery.paste_ctrl_shift_v",
    };
    let text = tr(mode_id);
    let _ = service_request(
        ShellCommand::ShowNotice {
            level: NoticeLevel::Info,
            text: text.clone(),
        },
        Duration::from_secs(3),
    );
    println!("[{APP}] {text}");
    Ok(())
}

#[cfg(target_os = "linux")]
fn toggle_linux_cleanup() -> Result<()> {
    let enabled = AppConfig::update(|config| {
        config.cleanup.enabled = !config.cleanup.enabled;
        Ok(config.cleanup.enabled)
    })?;
    service_request(ShellCommand::ReloadConfig, QUICK)?;
    println!(
        "[{APP}] AI cleanup {}",
        if enabled { "enabled" } else { "disabled" }
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn toggle_linux_cleanup() -> Result<()> {
    bail!("AI cleanup shortcut toggling is only available on Linux")
}

#[cfg(target_os = "linux")]
fn hotkey_is_none(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "none" | "off" | "disabled"
    )
}

#[cfg(not(target_os = "linux"))]
fn toggle_linux_delivery_mode() -> Result<()> {
    bail!("delivery cycling is only available on Linux")
}

#[cfg(target_os = "linux")]
fn write_shortcut_state(shortcuts: Vec<(String, String)>) -> Result<()> {
    let value = shortcuts.into_iter().collect::<BTreeMap<_, _>>();
    fs::write(
        shortcut_state_file(),
        serde_json::to_string_pretty(&value)? + "\n",
    )?;
    // Do not stall the portal event loop or race capture startup. Refresh reads
    // the latest snapshot, so an older retry can never restore stale bindings.
    std::thread::spawn(|| {
        for _ in 0..20 {
            if service_request(ShellCommand::RefreshShortcuts, Duration::from_millis(150)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    Ok(())
}

fn install_user_service() -> Result<()> {
    let unit_dir = config_home().join("systemd").join("user");
    fs::create_dir_all(&unit_dir).context("creating systemd user dir")?;
    let exe = std::env::current_exe().context("resolving current executable")?;
    let unit = unit_dir.join("smalltalkai-linux.service");
    let body = format!(
        "[Unit]\nDescription=SmallTalkAI Linux capture daemon\nAfter=graphical-session.target xdg-desktop-portal.service\nPartOf=graphical-session.target\n\n[Service]\nType=simple\nExecStart={} daemon\nExecStop={} shutdown\nRestart=on-failure\nRestartSec=2\nTimeoutStopSec=15\n\n[Install]\nWantedBy=graphical-session.target\n",
        exe.display(),
        exe.display()
    );
    fs::write(&unit, body).with_context(|| format!("writing {}", unit.display()))?;
    install_desktop_entries(&exe)?;
    println!("Wrote {}", unit.display());
    println!("Run:");
    println!("  systemctl --user daemon-reload");
    println!("  systemctl --user enable --now smalltalkai-linux.service");
    Ok(())
}

fn install_desktop_entries(exe: &Path) -> Result<()> {
    let applications = data_home().join("applications");
    fs::create_dir_all(&applications)?;
    for (filename, name, command) in [
        (
            "io.github.yosef0H4.smalltalkai.desktop",
            "SmallTalkAI",
            "launch",
        ),
        (
            "smalltalkai-shortcuts.desktop",
            "Configure SmallTalkAI Shortcuts",
            "configure-shortcuts",
        ),
    ] {
        let body = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={} {command}\nTerminal=false\nCategories=Settings;AudioVideo;\n",
            exe.display()
        );
        fs::write(applications.join(filename), body)?;
    }
    fs::write(
        applications.join("smalltalkai-start.desktop"),
        "[Desktop Entry]\nType=Application\nName=Start SmallTalkAI\nExec=systemctl --user start smalltalkai-linux.service\nTerminal=false\nCategories=Utility;AudioVideo;\n",
    )?;
    fs::write(
        applications.join("smalltalkai-stop.desktop"),
        format!("[Desktop Entry]\nType=Application\nName=Exit SmallTalkAI\nExec={} shutdown\nTerminal=false\nCategories=Utility;AudioVideo;\n", exe.display()),
    )?;
    Ok(())
}

fn ensure_service() -> Result<()> {
    service_request(ShellCommand::Ping, Duration::from_secs(3))
        .context("capture service is not reachable. Start it with `smalltalkai-linux daemon`")?;
    Ok(())
}

fn wait_for_transcript(session_id: u64, after: u64, timeout_s: f64) -> Result<TranscriptOutcome> {
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(timeout_s.max(1.0));
    let mut seq = after;
    while std::time::Instant::now() < deadline {
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis()
            .clamp(50, 5_000) as u64;
        let result = service_request(
            ShellCommand::PollEvents {
                after_seq: seq,
                wait_ms: remaining,
            },
            Duration::from_secs(7),
        )?;
        if let Some(latest_seq) = result
            .values
            .get("latest_seq")
            .and_then(|value| value.parse::<u64>().ok())
        {
            if latest_seq < seq {
                seq = 0;
                write_seq(0)?;
                continue;
            }
        }
        seq = seq.max(max_event_seq(&result.events));
        write_seq(seq)?;
        let outcome = transcript_outcome(&result.events, session_id);
        if outcome != TranscriptOutcome::Pending {
            return Ok(outcome);
        }
    }
    eprintln!("[{APP}] transcript wait timed out for session={session_id}");
    Ok(TranscriptOutcome::Terminal)
}

fn transcript_outcome(events: &[ServiceEvent], session_id: u64) -> TranscriptOutcome {
    for event in events {
        if event.session_id != Some(session_id) {
            continue;
        }
        if event.kind == "transcript" {
            return TranscriptOutcome::Transcript(event.text.clone());
        }
        if event.kind == "notice" {
            let level = match event.level {
                NoticeLevel::Info => "info",
                NoticeLevel::Warning => "warning",
                NoticeLevel::Error => "error",
            };
            eprintln!("[{APP}] {level}: {}", event.text);
            if event
                .values
                .get("terminal")
                .is_some_and(|flag| flag == "true")
                || terminal_transcription_notice(&event.text)
            {
                return TranscriptOutcome::Terminal;
            }
        }
    }
    TranscriptOutcome::Pending
}

fn terminal_transcription_notice(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("no speech detected")
        || text.contains("recording too short")
        || text.contains("speech engine failed")
        || text.contains("speech model is missing")
        || text.contains("superseded by newer recording")
}

fn transform_text(text: &str) -> Result<String> {
    let cfg = AppConfig::load()?;
    let mut text = smalltalkai::common::text_transform::transform_transcript(
        text,
        cfg.output.remove_punctuation,
        cfg.output.lowercase,
        cfg.output.capitalize_i,
    );
    if cfg.output.trailing_space && !text.is_empty() {
        text.push(' ');
    }
    Ok(text)
}

fn delivery_progress(session_id: u64, phase: DeliveryPhase) {
    let _ = service_request(
        ShellCommand::DeliveryProgress { session_id, phase },
        Duration::from_millis(150),
    );
}

fn deliver_text(text: &str, force_shift_insert: bool, session_id: u64) -> Result<&'static str> {
    if text.is_empty() {
        return Ok("empty transcript skipped");
    }
    let started = Instant::now();
    delivery_progress(session_id, DeliveryPhase::WaitingForKeys);
    let config = AppConfig::load()?;
    // Held keys would mix with typed text or a paste shortcut. Copying sends no keys.
    #[cfg(target_os = "linux")]
    if config.output.delivery_mode != TextDeliveryMode::Clipboard {
        wait_record_release(&|| {
            read_session().is_ok_and(|state| delivery_session_is_current(&state, session_id))
        })?;
    }
    let asks = config.output.delivery_mode == TextDeliveryMode::SmartPaste
        && !config.output.smart_paste_rules.is_empty();
    let identity = asks.then(focused_app_identity).flatten();
    eprintln!(
        "[{APP}] delivery stage=target-ready elapsed_ms={}",
        started.elapsed().as_millis()
    );
    // GNOME does not say which app has the focus. This key pastes in terminals and elsewhere.
    let force_shift_insert = force_shift_insert || (asks && identity.is_none());
    let mode = config.output.delivery_for_app(identity.as_deref());
    delivery_progress(
        session_id,
        if mode == TextDeliveryMode::Type {
            DeliveryPhase::Typing
        } else {
            DeliveryPhase::Pasting
        },
    );
    let is_current = || read_session().is_ok_and(|s| delivery_session_is_current(&s, session_id));
    // The shell also has one-shot CLI processes: a process-local mutex cannot
    // prevent two dictations from publishing competing clipboard selections.
    let _clipboard_lock = if mode != TextDeliveryMode::Type {
        Some(acquire_clipboard_lock(&is_current)?)
    } else {
        None
    };
    if mode == TextDeliveryMode::Clipboard {
        publish_clipboard(text, false, &is_current)?.detach();
        return Ok("copied");
    }
    if mode == TextDeliveryMode::Type {
        let delay = typing_delay_ms(
            config.output.paced_typing_enabled,
            config.output.typing_speed_wpm,
        );
        match type_text(text, delay, &is_current) {
            Ok(()) => return Ok("typed"),
            // Nothing was sent. Pasting reaches the same place, and gives the clipboard back.
            Err(error) if error.to_string() == reader_core::local_ipc::TYPING_UNSUPPORTED => {
                eprintln!("[{APP}] {error}; pasting instead");
                let identity = focused_app_identity();
                let mode = match config.output.paste_for_app(identity.as_deref()) {
                    TextDeliveryMode::Type => TextDeliveryMode::PasteCtrlV,
                    mode => mode,
                };
                let _clipboard_lock = acquire_clipboard_lock(&is_current)?;
                delivery_progress(session_id, DeliveryPhase::Pasting);
                return paste_text(
                    text,
                    paste_key_for_mode(mode, force_shift_insert || identity.is_none()),
                    &is_current,
                    config.output.preserve_clipboard,
                    session_id,
                );
            }
            Err(error) if error.to_string() == reader_core::local_ipc::KEYS_UNSUPPORTED => {
                let _clipboard_lock = acquire_clipboard_lock(&is_current)?;
                return copy_instead(text, &is_current);
            }
            Err(error) => {
                if is_current() {
                    shell_notice("notice.typingStopped", true);
                }
                return Err(error);
            }
        }
    }
    if let Err(error) = prepare_input(&is_current) {
        if error.to_string() == reader_core::local_ipc::KEYS_UNSUPPORTED {
            return copy_instead(text, &is_current);
        }
        return Err(error);
    }
    paste_text(
        text,
        paste_key_for_mode(mode, force_shift_insert),
        &is_current,
        config.output.preserve_clipboard,
        session_id,
    )
}

#[cfg(target_os = "linux")]
fn clipboard_transaction_owner(primary: bool) -> Result<()> {
    if reader_core::clipboard_route::through_x11() {
        return smalltalkai::common::private_clipboard::serve_paste(primary);
    }
    if !primary
        && smalltalkai::common::wayland_clipboard::proxy_stdio(primary, &clipboard_cache_socket())?
    {
        return Ok(());
    }
    smalltalkai::common::wayland_clipboard::serve(primary)
}
#[cfg(not(target_os = "linux"))]
fn clipboard_transaction_owner(_: bool) -> Result<()> {
    bail!("Wayland clipboard transactions are Linux-only")
}

struct ClipboardTransaction {
    child: Option<std::process::Child>,
    input: std::process::ChildStdin,
    replies: std::sync::mpsc::Receiver<String>,
    stderr: std::sync::mpsc::Receiver<String>,
    finished: bool,
}
impl ClipboardTransaction {
    fn start(text: &str, primary: bool) -> Result<Self> {
        let mut command = ProcessCommand::new(std::env::current_exe()?);
        command.arg("clipboard-transaction");
        if primary {
            command.arg("--primary");
        }
        Self::start_process(text, command)
    }

    fn start_process(text: &str, mut command: ProcessCommand) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().context("clipboard transaction input")?;
        let output = child
            .stdout
            .take()
            .context("clipboard transaction output")?;
        let error_output = child
            .stderr
            .take()
            .context("clipboard transaction error output")?;
        let (sender, replies) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(output)
                .lines()
                .take(3)
                .map_while(Result::ok)
            {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let (stderr_sender, stderr) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Read;
            const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;
            let mut reader = std::io::BufReader::new(error_output);
            let mut captured = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        let remaining = MAX_DIAGNOSTIC_BYTES.saturating_sub(captured.len());
                        captured.extend_from_slice(&chunk[..count.min(remaining)]);
                    }
                }
            }
            let _ = stderr_sender.send(String::from_utf8_lossy(&captured).trim().to_owned());
        });
        let mut transaction = Self {
            child: Some(child),
            input,
            replies,
            stderr,
            finished: false,
        };
        writeln!(transaction.input, "{}", serde_json::to_string(text)?)?;
        #[cfg(target_os = "linux")]
        let startup_limit =
            smalltalkai::common::wayland_clipboard::BACKUP_LIMIT + Duration::from_secs(5);
        #[cfg(not(target_os = "linux"))]
        let startup_limit = Duration::from_secs(50);
        let ready = match transaction.replies.recv_timeout(startup_limit) {
            Ok(reply) => reply,
            Err(error) => {
                // The output can close just before the process counts as exited.
                #[cfg(target_os = "linux")]
                if let Some(child) = &transaction.child {
                    if let Some(exit) = wait::exit_of(child) {
                        wait::wait_for_exit(Some(&exit), Duration::from_millis(100));
                    }
                }
                let status = transaction
                    .child
                    .as_mut()
                    .and_then(|child| child.try_wait().ok().flatten())
                    .map(|status| status.to_string())
                    .unwrap_or_else(|| "still running".to_owned());
                let stderr = transaction
                    .stderr
                    .recv_timeout(Duration::from_millis(250))
                    .ok()
                    .filter(|stderr| !stderr.is_empty())
                    .map(|stderr| format!("; child stderr: {stderr}"))
                    .unwrap_or_default();
                bail!("clipboard backup unavailable: {error}; child exit status: {status}{stderr}");
            }
        };
        if ready != "ready" {
            bail!("clipboard transaction could not back up the original selection");
        }
        Ok(transaction)
    }
    fn arm(&mut self) -> Result<()> {
        writeln!(self.input, "arm")?;
        if self.replies.recv_timeout(Duration::from_secs(1))? != "armed" {
            bail!("clipboard changed before paste shortcut");
        }
        Ok(())
    }
    fn poll(&mut self) -> Option<String> {
        let result = self.replies.try_recv().ok()?;
        self.finished = true;
        Some(result)
    }
}
impl Drop for ClipboardTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = writeln!(self.input, "abort");
            // The child restores its backup and remains the original owner.
            // Killing it here would discard that clipboard after restoration.
            let _ = self.replies.recv_timeout(Duration::from_secs(2));
        }
        // Reap later too: the restored owner lives until the next copy. A daemon
        // must not accumulate zombies when those short-lived owners exit.
        if let Some(mut child) = self.child.take() {
            let _ = std::thread::Builder::new()
                .name("clipboard-owner-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

fn preserving_paste(
    text: &str,
    key: PasteKey,
    is_current: &impl Fn() -> bool,
    session_id: u64,
) -> Result<&'static str> {
    let preparation = Instant::now();
    delivery_progress(session_id, DeliveryPhase::PreparingClipboard);
    eprintln!("[{APP}] paste stage=clipboard-preparation");
    let mut transactions = vec![ClipboardTransaction::start(text, false)?];
    eprintln!(
        "[{APP}] paste stage=clipboard-ready elapsed_ms={}",
        preparation.elapsed().as_millis()
    );
    if key == PasteKey::ShiftInsert {
        transactions.push(ClipboardTransaction::start(text, true)?);
    }
    if !is_current() {
        bail!("dictation superseded before paste");
    }
    for transaction in &mut transactions {
        transaction.arm()?;
    }
    delivery_progress(session_id, DeliveryPhase::Pasting);
    eprintln!("[{APP}] paste stage=shortcut-send key={key:?}");
    if !is_current() {
        bail!(
            "paste shortcut unavailable; original clipboard restored and dictation kept for Retry"
        );
    }
    send_paste_key(key, is_current)?;
    for transaction in &mut transactions {
        writeln!(transaction.input, "sent")?;
    }
    delivery_progress(session_id, DeliveryPhase::WaitingForPaste);
    eprintln!("[{APP}] paste stage=waiting-for-read");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for transaction in &mut transactions {
            if let Some(reply) = transaction.poll() {
                if reply == "restored" {
                    return Ok("paste read (clipboard restored)");
                }
                if reply == "replaced" {
                    bail!("clipboard replaced during paste; newer copy kept and dictation kept for Retry");
                }
            }
        }
        if !is_current() || Instant::now() >= deadline || transactions.iter().all(|t| t.finished) {
            bail!("paste read was not confirmed; original clipboard restored and dictation kept for Retry");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
fn private_clipboard_owner(primary: bool) -> Result<()> {
    smalltalkai::common::private_clipboard::serve_x11(primary)
}
#[cfg(not(target_os = "linux"))]
fn private_clipboard_owner(_primary: bool) -> Result<()> {
    bail!("X11 clipboard owner is Linux-only")
}

fn acquire_clipboard_lock(is_current: &impl Fn() -> bool) -> Result<fs::File> {
    let path = AppConfig::state_dir().join("clipboard-delivery.lock");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if !is_current() {
            bail!("dictation superseded before clipboard delivery");
        }
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => bail!("clipboard delivery is busy: {error}"),
        }
    }
}

fn clipboard_tools() -> Result<smalltalkai::common::clipboard::ClipboardTools> {
    use smalltalkai::common::clipboard::{ClipboardKind, ClipboardTools};
    #[cfg(target_os = "linux")]
    let wayland = !reader_core::clipboard_route::through_x11();
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    if wayland {
        if let (Some(publisher), Some(reader)) =
            (which_like("wl-copy", ""), which_like("wl-paste", ""))
        {
            return Ok(ClipboardTools {
                kind: ClipboardKind::Wayland,
                publisher,
                reader,
            });
        }
        bail!("Install wl-clipboard to publish and verify the Wayland clipboard");
    }
    for (name, kind) in [
        ("xclip", ClipboardKind::Xclip),
        ("xsel", ClipboardKind::Xsel),
    ] {
        if let Some(path) = which_like(name, "") {
            return Ok(ClipboardTools {
                kind,
                publisher: path.clone(),
                reader: path,
            });
        }
    }
    bail!("Install xclip or xsel to publish and verify the X11 clipboard")
}

fn publish_clipboard(
    text: &str,
    primary: bool,
    is_current: &impl Fn() -> bool,
) -> Result<smalltalkai::common::clipboard::PublishedClipboard> {
    clipboard_tools()?.publish(text, primary, is_current, Duration::from_secs(3))
}

fn paste_text(
    text: &str,
    key: PasteKey,
    is_current: &impl Fn() -> bool,
    preserve_clipboard: bool,
    session_id: u64,
) -> Result<&'static str> {
    if preserve_clipboard {
        return preserving_paste(text, key, is_current, session_id)
            .inspect_err(|_| shell_notice("notice.clipboardPreserveUnavailable", true));
    }
    let publish = |primary| publish_clipboard(text, primary, is_current);
    let clipboard = publish(false)?;
    let primary = if key == PasteKey::ShiftInsert {
        match publish(true) {
            Ok(primary) => Some(primary),
            Err(error) => {
                clipboard.detach();
                return Err(error);
            }
        }
    } else {
        None
    };
    if !is_current()
        || !clipboard.verify()?
        || primary
            .as_ref()
            .is_some_and(|p| !p.verify().unwrap_or(false))
        || !is_current()
    {
        bail!("clipboard changed or dictation superseded; paste was not sent");
    }
    // Key injection has no editor-insertion acknowledgement. Never restore an
    // older payload after a timer: the target may not have read this one yet.
    let sent = send_paste_key(key, is_current);
    clipboard.detach();
    if let Some(primary) = primary {
        primary.detach();
    }
    sent?;
    Ok("paste submitted (transcript retained in clipboard)")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteKey {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
}

fn paste_key_for_mode(mode: TextDeliveryMode, force_shift_insert: bool) -> PasteKey {
    if force_shift_insert {
        return PasteKey::ShiftInsert;
    }
    match mode {
        TextDeliveryMode::PasteCtrlShiftV => PasteKey::CtrlShiftV,
        TextDeliveryMode::SmartPaste | TextDeliveryMode::PasteCtrlV => PasteKey::CtrlV,
        TextDeliveryMode::PasteShiftInsert => PasteKey::ShiftInsert,
        TextDeliveryMode::Type | TextDeliveryMode::Clipboard => PasteKey::ShiftInsert,
    }
}

fn focused_app_identity() -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Ok(Some(identity)) = smalltalkai::reader::focused_app_identity() {
        return Some(identity);
    }
    find_native_paste_helper()
        .ok()
        .and_then(|helper| {
            smalltalkai::common::clipboard::output_bounded(
                ProcessCommand::new(helper).arg("--active-app"),
                Duration::from_secs(3),
            )
            .ok()
        })
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|identity| identity.trim().to_owned())
        .filter(|identity| !identity.is_empty())
}

fn send_paste_key(key: PasteKey, current: &impl Fn() -> bool) -> Result<()> {
    let key = match key {
        PasteKey::ShiftInsert => "Shift+Insert",
        PasteKey::CtrlShiftV => "Ctrl+Shift+V",
        PasteKey::CtrlV => "Ctrl+V",
    };
    smalltalkai::reader::desktop_input(serde_json::json!({"kind":"key","key":key}), current)
}

fn typing_delay_ms(paced: bool, words_per_minute: u64) -> u64 {
    if paced {
        60_000 / words_per_minute.max(1) / 5
    } else {
        0
    }
}

/// The last resort, so that the text is never lost: the user presses the paste keys.
fn copy_instead(text: &str, current: &impl Fn() -> bool) -> Result<&'static str> {
    publish_clipboard(text, false, current)?.detach();
    shell_notice("notice.copiedInstead", true);
    Ok("copied; this desktop does not let apps press keys")
}

/// Asks for the permission to send keys, where one is needed, before the clipboard changes.
fn prepare_input(current: &impl Fn() -> bool) -> Result<()> {
    smalltalkai::reader::desktop_input(serde_json::json!({"kind":"prepare"}), current)
}

fn type_text(text: &str, delay_ms: u64, current: &impl Fn() -> bool) -> Result<()> {
    smalltalkai::reader::desktop_input(
        serde_json::json!({"kind":"text","text":text,"delay_ms":delay_ms}),
        current,
    )
}

fn find_native_paste_helper() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    for path in [
        exe.parent()
            .unwrap_or(Path::new("."))
            .join("smalltalkai-paste"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/bin/smalltalkai-paste"),
        PathBuf::from("resources/bin/smalltalkai-paste"),
    ] {
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("native paste helper not found")
}

fn max_event_seq(events: &[ServiceEvent]) -> u64 {
    events.iter().map(|event| event.seq).max().unwrap_or(0)
}

fn ensure_dirs() -> Result<()> {
    fs::create_dir_all(AppConfig::local_data_dir())?;
    fs::create_dir_all(AppConfig::state_dir())?;
    let config_path = AppConfig::config_path();
    let config_dir = config_path.parent().context("config path has no parent")?;
    fs::create_dir_all(config_dir)?;
    Ok(())
}

fn write_capture_token() -> Result<()> {
    let bytes: [u8; 32] = rand::random();
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut file = tempfile::NamedTempFile::new_in(data_dir())?;
    writeln!(file, "{token}")?;
    file.persist(token_file())
        .context("saving capture authentication token")?;
    Ok(())
}

fn read_session() -> Result<SessionState> {
    if !session_file().exists() {
        return Ok(SessionState {
            recording: false,
            session_id: 0,
            updated_at: 0.0,
        });
    }
    let raw = fs::read_to_string(session_file())?;
    match serde_json::from_str(&raw) {
        Ok(state) => Ok(state),
        Err(error) => {
            eprintln!("[{APP}] ignoring invalid recording-session state: {error}");
            Ok(SessionState {
                recording: false,
                session_id: 0,
                updated_at: 0.0,
            })
        }
    }
}

fn write_session(state: &SessionState) -> Result<()> {
    ensure_dirs()?;
    write_runtime_state(
        &session_file(),
        &(serde_json::to_string_pretty(state)? + "\n"),
    )
}

fn read_seq() -> Result<u64> {
    if !seq_file().exists() {
        return Ok(0);
    }
    Ok(fs::read_to_string(seq_file())?.trim().parse().unwrap_or(0))
}

fn write_seq(seq: u64) -> Result<()> {
    ensure_dirs()?;
    write_runtime_state(&seq_file(), &format!("{seq}\n"))
}

fn write_runtime_state(path: &Path, body: &str) -> Result<()> {
    let temp = unique_atomic_temp_path(path);
    let mut file = fs::File::create(&temp)?;
    file.write_all(body.as_bytes())?;
    // Readers need a whole file, which the rename gives them. This state means nothing after a
    // power cut, so it does not wait for the disk.
    drop(file);
    replace_file_atomic(&temp, path)
}

fn next_session_id(current: u64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    current.saturating_add(1).max(now)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn find_exe(name: &str) -> Result<PathBuf> {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let current_exe = std::env::current_exe().context("resolving current executable")?;
    let mut candidates = vec![
        current_exe
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("{name}{suffix}")),
        PathBuf::from(format!("{name}{suffix}")),
    ];
    if let Some(env_dir) = std::env::var_os("SMALLTALKAI_BINDIR") {
        candidates.insert(0, PathBuf::from(env_dir).join(format!("{name}{suffix}")));
    }
    if let Some(hit) = std::env::var_os("PATH").and_then(|_| which_like(name, suffix)) {
        candidates.push(hit);
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!(
        "Could not find {name}. Build first with `cargo build --release` or set SMALLTALKAI_BINDIR."
    )
}

fn which_like(name: &str, suffix: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(format!("{name}{suffix}")))
        .find(|candidate| candidate.is_file())
}

fn command_exists(name: &str) -> bool {
    which_like(name, "").is_some()
}

#[cfg(target_os = "linux")]
fn command_output(cmd: &mut ProcessCommand) -> Option<String> {
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|output| {
            if output.status.success() {
                Some(String::from_utf8_lossy(&output.stdout).to_string())
            } else {
                None
            }
        })
}

fn data_dir() -> PathBuf {
    AppConfig::local_data_dir()
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        })
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share")
        })
}

fn token_file() -> PathBuf {
    data_dir().join("linux-token")
}

fn pid_file() -> PathBuf {
    data_dir().join("linux-daemon.pid")
}

fn session_file() -> PathBuf {
    data_dir().join("linux-recording-session.json")
}

fn seq_file() -> PathBuf {
    data_dir().join("linux-last-event-seq")
}

fn state_file() -> PathBuf {
    AppConfig::state_dir().join("linux-capture-state.json")
}

fn shortcut_request_file() -> PathBuf {
    data_dir().join("linux-configure-shortcuts.request")
}

fn shortcut_result_file() -> PathBuf {
    data_dir().join("linux-configure-shortcuts.result")
}

#[cfg(target_os = "linux")]
fn shortcut_state_file() -> PathBuf {
    data_dir().join("linux-shortcuts.json")
}

fn hotkey_backend_state_file() -> PathBuf {
    data_dir().join("linux-hotkey-backend.json")
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn read_along_cli_command_is_available() {
        assert!(super::Args::try_parse_from(["smalltalkai-linux", "read-along"]).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tray_groups_combined_actions_and_has_one_abort() {
        use ksni::{menu::MenuItem, Tray};
        let tray = super::LinuxTray {
            locale: super::Locale::En,
        };
        let menu = tray.menu();
        let labels: Vec<_> = menu
            .iter()
            .map(|item| match item {
                MenuItem::Standard(item) => item.label.as_str(),
                MenuItem::Separator => "|",
                _ => panic!("unexpected tray item"),
            })
            .collect();
        assert_eq!(
            &labels[1..],
            &[
                "|",
                "Read from screen",
                "Read page by page",
                "Copy text from screen",
                "Stop everything",
                "|",
                "Turn subtitles on or off",
                "|",
                "Settings",
                "Free up memory",
                "|",
                "Exit SmallTalkAI"
            ]
        );
        assert!(matches!(labels[0], "Start talking" | "Stop talking"));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn immediate_transcript_delivery_waits_for_record_release() {
        let gate = std::sync::Arc::new((
            std::sync::Mutex::new(super::RecordReleaseState {
                pressed: true,
                released_at: None,
            }),
            std::sync::Condvar::new(),
        ));
        let waiter_gate = std::sync::Arc::clone(&gate);
        let (sent, received) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            super::wait_record_release_on(&waiter_gate, &|| true).unwrap();
            sent.send(()).unwrap();
        });
        assert!(received
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err());
        let released = std::time::Instant::now();
        {
            let mut state = gate.0.lock().unwrap();
            state.pressed = false;
            state.released_at = Some(released);
            gate.1.notify_all();
        }
        received
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert!(released.elapsed() >= std::time::Duration::from_millis(150));
        waiter.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn superseded_dictation_does_not_wait_for_record_release() {
        let gate = (
            std::sync::Mutex::new(super::RecordReleaseState {
                pressed: true,
                released_at: None,
            }),
            std::sync::Condvar::new(),
        );
        assert!(super::wait_record_release_on(&gate, &|| false)
            .unwrap_err()
            .to_string()
            .contains("superseded"));
    }

    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn clipboard_startup_failure_includes_child_status_and_stderr() {
        let mut command = ProcessCommand::new("/bin/sh");
        command.args([
            "-c",
            "IFS= read -r line; printf 'private Wayland socket unavailable\\n' >&2; exit 23",
        ]);
        let error = match ClipboardTransaction::start_process("fixture text", command) {
            Ok(_) => panic!("failed clipboard child unexpectedly became ready"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("child exit status: exit status: 23"),
            "{error}"
        );
        assert!(
            error.contains("child stderr: private Wayland socket unavailable"),
            "{error}"
        );
    }

    /// Run only on a disposable X server via scripts/test-linux-paste.py.
    #[cfg(target_os = "linux")]
    #[test]
    fn x11_delayed_paste_end_to_end() {
        if std::env::var_os("SMALLTALKAI_PASTE_X11_E2E").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("target.py");
        fs::write(
            &script,
            r#"import tkinter as tk,sys,pathlib
root=tk.Tk();root.title('SmallTalkAI isolated paste target')
edit=tk.Text(root);edit.pack()
def paste(event):
    def consume():
        edit.insert('insert',root.clipboard_get())
        pathlib.Path(sys.argv[3]).write_text(edit.get('1.0','end-1c'))
    root.after(int(sys.argv[1]),consume)
    return 'break'
edit.bind('<Control-v>',paste)
def ready():
    edit.focus_force()
    pathlib.Path(sys.argv[2]).write_text('ready')
root.after(150,ready);root.mainloop()
"#,
        )
        .unwrap();
        for delay in [0, 800, 2500] {
            let ready = dir.path().join(format!("ready-{delay}"));
            let result = dir.path().join(format!("result-{delay}"));
            let mut target = ProcessCommand::new("python3")
                .arg(&script)
                .arg(delay.to_string())
                .arg(&ready)
                .arg(&result)
                .spawn()
                .unwrap();
            let ready_deadline = Instant::now() + Duration::from_secs(5);
            while !ready.exists() && Instant::now() < ready_deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(ready.exists(), "test editor did not become ready");
            let text = "hello world مرحبا 🙂";
            let outcome = paste_text(text, PasteKey::CtrlV, &|| true, false, 0);
            let deadline = Instant::now() + Duration::from_secs(5);
            while !result.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = target.kill();
            let _ = target.wait();
            assert_eq!(
                outcome.unwrap(),
                "paste submitted (transcript retained in clipboard)"
            );
            assert_eq!(
                fs::read_to_string(result).unwrap(),
                text,
                "delayed target must receive exactly one transcript"
            );
            let clipboard = smalltalkai::common::clipboard::output_bounded(
                ProcessCommand::new("xclip").args(["-selection", "clipboard", "-out"]),
                Duration::from_secs(1),
            )
            .unwrap();
            assert_eq!(
                clipboard.stdout,
                text.as_bytes(),
                "transcript must remain available after delayed consumption"
            );
        }
    }

    #[test]
    fn translated_terminal_notice_ends_the_wait() {
        let mut event = ServiceEvent::simple("notice");
        event.session_id = Some(42);
        event.level = NoticeLevel::Warning;
        event.text = "لم يُرصد كلام".into();
        assert_eq!(
            transcript_outcome(std::slice::from_ref(&event), 42),
            TranscriptOutcome::Pending
        );
        event.values.insert("terminal".into(), "true".into());
        assert_eq!(
            transcript_outcome(&[event], 42),
            TranscriptOutcome::Terminal
        );
    }

    #[test]
    fn next_session_id_is_monotonic() {
        assert!(next_session_id(42) >= 43);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn retry_shortcut_waits_for_release_and_ignores_held_repeats() {
        use std::sync::mpsc::TryRecvError;
        let mut gate = RetryShortcutGate::default();
        gate.release(); // An unmatched release cannot retry.
        let released = gate.arm().expect("first press arms retry");
        assert_eq!(released.try_recv(), Err(TryRecvError::Empty));
        assert!(gate.arm().is_none());
        gate.release(); // Even a release before the worker starts is retained.
        gate.release();
        assert_eq!(released.try_recv(), Ok(()));
        assert_eq!(released.try_recv(), Err(TryRecvError::Disconnected));
        assert!(gate.arm().is_some(), "next deliberate press is accepted");
    }

    #[test]
    fn retry_feedback_does_not_claim_clipboard_fallback_was_pasted() {
        assert_eq!(retry_outcome_notice("copied"), "notice.retryCopied");
        assert_eq!(retry_outcome_notice("typed"), "notice.retrySent");
        assert_eq!(
            retry_outcome_notice("paste submitted (transcript retained in clipboard)"),
            "notice.retrySent"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tray_labels_follow_resolved_locale() {
        use ksni::Tray;
        let english = LinuxTray { locale: Locale::En };
        let arabic = LinuxTray { locale: Locale::Ar };
        assert!(english.tool_tip().description.contains("Right-click"));
        assert!(arabic.tool_tip().description.contains("اضغط"));
        assert_eq!(english.text_direction(), ksni::TextDirection::LeftToRight);
        assert_eq!(arabic.text_direction(), ksni::TextDirection::RightToLeft);
        assert!(arabic.menu().into_iter().any(|item| match item {
            ksni::MenuItem::Standard(item) => item.label == "الإعدادات",
            _ => false,
        }));
    }

    #[test]
    fn tray_hotkey_and_command_share_toggle_state() {
        for source in [
            RecordingSource::Tray,
            RecordingSource::Hotkey,
            RecordingSource::Command,
        ] {
            assert!(!source.label().is_empty());
            assert_eq!(recording_transition(false), RecordingTransition::Start);
            assert_eq!(recording_transition(true), RecordingTransition::Stop);
        }
    }

    #[test]
    fn terminal_transcription_events_end_wait_immediately() {
        let no_speech = ServiceEvent {
            values: Default::default(),
            seq: 1,
            kind: "notice".to_owned(),
            session_id: Some(42),
            level: NoticeLevel::Warning,
            text: "No speech detected".to_owned(),
        };
        assert_eq!(
            transcript_outcome(&[no_speech], 42),
            TranscriptOutcome::Terminal
        );
        let transcript = ServiceEvent {
            values: Default::default(),
            seq: 2,
            kind: "transcript".to_owned(),
            session_id: Some(42),
            level: NoticeLevel::Info,
            text: "hello".to_owned(),
        };
        assert_eq!(
            transcript_outcome(&[transcript], 42),
            TranscriptOutcome::Transcript("hello".to_owned())
        );
        let superseded = ServiceEvent {
            values: Default::default(),
            seq: 3,
            kind: "notice".to_owned(),
            session_id: Some(42),
            level: NoticeLevel::Info,
            text: "Superseded by newer recording".to_owned(),
        };
        assert_eq!(
            transcript_outcome(&[superseded], 42),
            TranscriptOutcome::Terminal
        );
    }

    #[test]
    fn only_latest_completed_session_may_deliver() {
        let completed = SessionState {
            recording: false,
            session_id: 42,
            updated_at: 1.0,
        };
        assert!(delivery_session_is_current(&completed, 42));
        assert!(!delivery_session_is_current(&completed, 41));
        let cancelled = SessionState {
            recording: false,
            session_id: next_session_id(completed.session_id),
            ..completed
        };
        assert!(!delivery_session_is_current(&cancelled, 42));
        assert!(!delivery_session_is_current(
            &SessionState {
                recording: true,
                session_id: 43,
                updated_at: 2.0,
            },
            42
        ));
    }

    #[test]
    fn empty_transcript_does_not_publish_clipboard() {
        assert_eq!(
            deliver_text("", false, 0).unwrap(),
            "empty transcript skipped"
        );
    }

    #[test]
    fn typing_speed_matches_words_per_minute() {
        assert_eq!(typing_delay_ms(true, 60), 200);
        assert_eq!(typing_delay_ms(true, 450), 26);
        assert_eq!(typing_delay_ms(true, 850), 14);
        assert_eq!(typing_delay_ms(true, 1650), 7);
        assert_eq!(typing_delay_ms(true, 2000), 6);
        assert_eq!(typing_delay_ms(true, 4000), 3);
        assert_eq!(typing_delay_ms(false, 60), 0);
        assert_eq!(typing_delay_ms(false, 850), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn duplicate_portal_activation_is_debounced() {
        let id = format!("test-{}", std::process::id());
        assert!(portal_activation_allowed(&id));
        assert!(!portal_activation_allowed(&id));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn x11_global_shortcut_end_to_end() {
        if std::env::var_os("SMALLTALKAI_X11_E2E").is_none() {
            return;
        }
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
        use x11rb::protocol::Event;

        let (connection, screen_index) = x11rb::connect(None).expect("connect to test X server");
        enable_x11_detectable_autorepeat(&connection).expect("enable detectable autorepeat");
        let root = connection.setup().roots[screen_index].root;
        let shortcut = parse_x11_shortcut(&connection, "record", "Meta+Z").unwrap();
        connection
            .grab_key(
                false,
                root,
                ModMask::from(shortcut.modifiers),
                shortcut.keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .unwrap()
            .check()
            .unwrap();
        connection.flush().unwrap();
        let status = ProcessCommand::new("xdotool")
            .args(["key", "super+z"])
            .status()
            .expect("run xdotool");
        assert!(status.success());
        loop {
            if let Event::KeyPress(event) = connection.wait_for_event().unwrap() {
                assert_eq!(event.detail, shortcut.keycode);
                assert!(modifiers_match(shortcut.modifiers, event.state.into()));
                break;
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn x11_keysym_supports_named_and_function_keys() {
        assert_eq!(x11_keysym("Z"), Some(u32::from('z')));
        assert_eq!(x11_keysym("Escape"), Some(0xff1b));
        assert_eq!(x11_keysym("F12"), Some(0xffc9));
        assert_eq!(x11_keysym("F36"), None);
    }

    #[test]
    fn paste_key_uses_the_resolved_delivery_mode() {
        assert_eq!(
            paste_key_for_mode(TextDeliveryMode::PasteCtrlV, false),
            PasteKey::CtrlV
        );
        assert_eq!(
            paste_key_for_mode(TextDeliveryMode::PasteCtrlShiftV, false),
            PasteKey::CtrlShiftV
        );
        assert_eq!(
            paste_key_for_mode(TextDeliveryMode::PasteCtrlV, true),
            PasteKey::ShiftInsert
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn clipboard_cache_restart_backoff_is_bounded() {
        let mut delay = Duration::from_secs(1);
        for expected in [2, 4, 8, 16, 30, 30] {
            delay = grow_clipboard_cache_backoff(delay);
            assert_eq!(delay, Duration::from_secs(expected));
        }
    }
}
