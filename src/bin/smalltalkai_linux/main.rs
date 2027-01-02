use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
#[cfg(target_os = "linux")]
use reader_core::wait;
use smalltalkai::common::service_command::Switch;
use smalltalkai::common::shell_protocol::{
    DeliveryPhase, NoticeLevel, ServiceEvent, ShellCommand, ShellResponse,
};
#[cfg(target_os = "linux")]
use smalltalkai::common::{chord::Chord, gnome_keys, hyprland};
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

mod clipboard_cache;
mod clipboard_paste;
mod delivery;
mod desktop_session;
mod files;
mod portal;
mod shortcut_actions;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod x11_shortcuts;

use clipboard_cache::*;
use clipboard_paste::*;
use delivery::*;
use desktop_session::*;
use files::*;
use portal::*;
use shortcut_actions::*;
#[cfg(target_os = "linux")]
use tray::*;
#[cfg(target_os = "linux")]
use x11_shortcuts::*;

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
    /// Open the box that says what you type
    Say,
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
    /// Paste the text from the input, for the VR keyboard where a desktop cannot type it
    #[command(hide = true)]
    PasteText,
    #[command(hide = true)]
    ClipboardCacheDaemon,
    #[command(hide = true)]
    ClipboardCacheStatus,
    Cancel,
    UnloadModel,
    Shutdown,
    Status,
    Launch,
    ConfigureShortcuts,
    /// Ask the desktop which keys the shortcuts have now
    RefreshShortcuts,
    CycleDelivery,
    ToggleCleanup,
    /// Turn live subtitles on or off
    Subtitles {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    /// Turn live talking on or off: another voice says what you say
    LiveTalk {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    /// Keep the subtitles in place ("on"), or let them be moved ("off")
    SubtitlesLock {
        #[arg(value_enum, default_value = "toggle")]
        state: Switch,
    },
    PrintShortcutCommands,
    /// What a key does that the desktop runs a command for
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    Shortcut {
        id: String,
    },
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
        // Without anything after it, this opens the window.
        LinuxCommand::Administration(smalltalkai::admin::Command::Settings {
            operation: None,
            stdio: false,
            ..
        }) => settings(),
        LinuxCommand::Administration(command) => smalltalkai::admin::dispatch(command),
        LinuxCommand::Media { command } => smalltalkai::cli::run_media(command),
        LinuxCommand::Daemon { config } => daemon(config),
        LinuxCommand::Toggle {
            timeout,
            shift_insert,
        } => toggle(timeout, shift_insert)
            .inspect_err(|error| tell_failure("toggle", "notice.recordingFailed", error)),
        LinuxCommand::Stop {
            timeout,
            shift_insert,
        } => stop(timeout, shift_insert)
            .inspect_err(|error| tell_failure("stop", "notice.recordingFailed", error)),
        LinuxCommand::Repeat => retry_delivery()
            .inspect_err(|error| tell_failure("repeat", "notice.retryFailed", error)),
        LinuxCommand::ShowShortcuts => show_shortcuts(),
        LinuxCommand::ReadSelection => {
            smalltalkai::reader::action("read_selection", "").map(|_| ())
        }
        LinuxCommand::ReadRegion => smalltalkai::reader::action("read_region", "").map(|_| ()),
        LinuxCommand::Say => say_box(),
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
        LinuxCommand::PasteText => paste_input(),
        LinuxCommand::ClipboardCacheDaemon => clipboard_cache_daemon(),
        LinuxCommand::ClipboardCacheStatus => clipboard_cache_status(),
        LinuxCommand::Cancel => cancel(true),
        LinuxCommand::UnloadModel => unload_model(),
        LinuxCommand::Shutdown => shutdown(),
        LinuxCommand::Status => status(),
        LinuxCommand::Launch => launch(),
        LinuxCommand::ConfigureShortcuts => configure_shortcuts(),
        LinuxCommand::RefreshShortcuts => refresh_shortcuts(),
        #[cfg(target_os = "linux")]
        LinuxCommand::Shortcut { id } => run_shortcut(&id),
        LinuxCommand::CycleDelivery => toggle_linux_delivery_mode(),
        LinuxCommand::ToggleCleanup => toggle_linux_cleanup(),
        LinuxCommand::Subtitles { state } => subtitles(state),
        LinuxCommand::LiveTalk { state } => live_talk(state),
        LinuxCommand::SubtitlesLock { state } => lock_subtitles(state),
        LinuxCommand::PrintShortcutCommands => print_shortcut_commands(),
        LinuxCommand::InstallUserService => install_user_service(),
    }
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
    keep_own_microphone();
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
        if gnome_keys::running() {
            if let Err(error) = gnome_keys::unbind() {
                eprintln!("[{APP}] taking the shortcut keys back: {error:#}");
            }
        }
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
fn live_talk(state: Switch) -> Result<()> {
    let on = state.wanted();
    service_request(ShellCommand::LiveTalk { on }, QUICK).map(drop)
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
    println!("Type to talk:     {} say", exe.display());
    println!("Read along:       {} read-along", exe.display());
    println!("Copy screen text: {} copy-region", exe.display());
    println!("Switch delivery:  {} cycle-delivery", exe.display());
    println!("Toggle AI cleanup: {} toggle-cleanup", exe.display());
    println!("Subtitles:        {} subtitles", exe.display());
    println!("Live talking:     {} live-talk", exe.display());
    println!("Lock subtitles:   {} subtitles-lock", exe.display());
    println!("Unload model:     {} unload-model", exe.display());
    println!("Start program:    systemctl --user start smalltalkai-linux.service");
    println!("Close program:    {} shutdown", exe.display());
    Ok(())
}

fn settings() -> Result<()> {
    open_window(&[])
}

/// The typing box. A second start brings the open one to the front.
fn say_box() -> Result<()> {
    open_window(&["--say"])
}

fn open_window(options: &[&str]) -> Result<()> {
    ensure_dirs()?;
    let executable = find_exe("smalltalkai-settings")?;
    let mut command = ProcessCommand::new(executable);
    command.args(options).arg("--state-file").arg(state_file());
    let mut child = command.spawn().context("starting SmallTalkAI Settings")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The microphone that the app makes is there while a setting asks for it, so a call can choose it
/// before anything is said.
#[cfg(target_os = "linux")]
fn keep_own_microphone() {
    std::thread::spawn(|| {
        let mut files = wait::FileWatch::new(&[&AppConfig::config_path()]);
        let mut there = false;
        loop {
            let wanted = AppConfig::load().is_ok_and(|config| config.reading.wants_microphone());
            if wanted != there {
                match reader_core::pulse::own_microphone(wanted) {
                    Ok(()) => there = wanted,
                    Err(error) => eprintln!("[{APP}] own microphone: {error:#}"),
                }
            }
            files.wait(&[], None);
        }
    });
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

#[cfg(test)]
mod tests;
