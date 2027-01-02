//! What each shortcut does.
use super::*;

#[cfg(target_os = "linux")]
pub(crate) fn start_linux_hotkeys() -> Result<()> {
    let requested = AppConfig::load()?.general.linux_hotkey_backend;
    write_hotkey_backend_state(requested, requested, "starting", None)?;
    std::thread::spawn(move || hotkey_supervisor(requested));
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn hotkey_supervisor(requested: LinuxHotkeyBackend) {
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
            LinuxHotkeyBackend::Portal => {
                match futures_lite::future::block_on(portal_shortcuts_loop()) {
                    Err(error) if portal_has_no_shortcuts(&error) && !wayland => {
                        x11_shortcuts_loop()
                    }
                    Err(error) if portal_has_no_shortcuts(&error) && gnome_keys::running() => {
                        gnome_shortcuts_loop()
                    }
                    result => result,
                }
            }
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
fn portal_has_no_shortcuts(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<ashpd::Error>()
        .is_some_and(interface_missing)
}

#[cfg(target_os = "linux")]
pub(crate) fn hotkey_backend_label(backend: LinuxHotkeyBackend) -> &'static str {
    match backend {
        LinuxHotkeyBackend::Portal => "portal",
        LinuxHotkeyBackend::X11 => "X11",
        LinuxHotkeyBackend::Desktop => "desktop-managed",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn write_hotkey_backend_state(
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
        // Whether the desktop keeps the keys. Elsewhere the app binds the ones from Settings.
        "desktop_keys": status == "needs_setup"
            || active == LinuxHotkeyBackend::Portal && !hyprland::running(),
    });
    fs::write(
        hotkey_backend_state_file(),
        serde_json::to_string_pretty(&value)? + "\n",
    )?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn portal_activation_allowed(id: &str) -> bool {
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
pub(crate) fn dispatch_shortcut_activation(id: String) {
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
                tell_failure("retry shortcut", "notice.retryFailed", &error);
            }
        });
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = handle_portal_activation(&id) {
            tell_failure(
                &format!("shortcut {id}"),
                failed_action(&id, &error),
                &error,
            );
        }
    });
}

/// What to say when this shortcut or tray item did nothing.
#[cfg(target_os = "linux")]
pub(crate) fn failed_action(id: &str, error: &anyhow::Error) -> &'static str {
    match id {
        "record" => "notice.recordingFailed",
        "retry" => "notice.retryFailed",
        "delivery" | "cleanup" => "notice.deliveryFailed",
        id if id.starts_with("read") || id.starts_with("phrase_") => {
            reader_core::trouble::of_reading(&format!("{error:#}")).unwrap_or("notice.cancelled")
        }
        "copy-region" | "copy_region" | "listen-clipboard" => {
            reader_core::trouble::of_reading(&format!("{error:#}")).unwrap_or("notice.cancelled")
        }
        _ => "notice.actionFailed",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn dispatch_shortcut_deactivation(id: String) {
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
            tell_failure("shortcut release", "notice.recordingFailed", &error);
        }
    });
}

/// A desktop that runs commands for keys tells nothing about letting go of them.
#[cfg(target_os = "linux")]
pub(crate) fn run_shortcut(id: &str) -> Result<()> {
    let result = match id {
        "record" => toggle_recording(RecordingSource::Hotkey, 90.0, false),
        "retry" => retry_delivery(),
        id => handle_portal_activation(id),
    };
    // Nobody sees what a command started by a key writes.
    result.inspect_err(|error| tell_failure(id, failed_action(id, error), error))
}

#[cfg(target_os = "linux")]
pub(crate) fn handle_portal_activation(id: &str) -> Result<()> {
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
        "live-talk" => live_talk(Switch::Toggle),
        "subtitles-lock" => lock_subtitles(Switch::Toggle),
        "shortcuts" => show_shortcuts(),
        "read-selection" => smalltalkai::reader::action("read_selection", "").map(|_| ()),
        "read-region" => smalltalkai::reader::action("read_region", "").map(|_| ()),
        "say" => say_box(),
        "read-along" => smalltalkai::reader::action("read_along", "").map(|_| ()),
        "copy-region" => smalltalkai::reader::action("copy_region", "").map(|_| ()),
        "listen-clipboard" => smalltalkai::reader::action("listen_clipboard", "").map(|_| ()),
        phrase if phrase.starts_with("phrase_") => {
            smalltalkai::reader::action(phrase, "").map(|_| ())
        }
        _ => Ok(()),
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
pub(crate) struct RecordReleaseState {
    pub(crate) pressed: bool,
    pub(crate) released_at: Option<Instant>,
}

#[cfg(target_os = "linux")]
pub(crate) fn record_release_gate() -> &'static (Mutex<RecordReleaseState>, std::sync::Condvar) {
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
pub(crate) fn wait_record_release(is_current: &impl Fn() -> bool) -> Result<()> {
    let gate = record_release_gate();
    if gate.0.lock().unwrap().pressed {
        shell_notice("notice.recordRelease", false);
    }
    wait_record_release_on(gate, is_current)
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_record_release_on(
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
pub(crate) struct RetryShortcutGate {
    pub(crate) pending: Option<std::sync::mpsc::Sender<()>>,
}

#[cfg(target_os = "linux")]
impl RetryShortcutGate {
    pub(crate) fn arm(&mut self) -> Option<std::sync::mpsc::Receiver<()>> {
        if self.pending.is_some() {
            return None;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.pending = Some(sender);
        Some(receiver)
    }

    pub(crate) fn release(&mut self) {
        if let Some(sender) = self.pending.take() {
            let _ = sender.send(());
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn retry_shortcut_gate() -> &'static Mutex<RetryShortcutGate> {
    static GATE: std::sync::OnceLock<Mutex<RetryShortcutGate>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| Mutex::new(RetryShortcutGate::default()))
}

#[cfg(target_os = "linux")]
pub(crate) fn handle_portal_deactivation(id: &str) -> Result<()> {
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
pub(crate) fn toggle_linux_delivery_mode() -> Result<()> {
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
pub(crate) fn toggle_linux_cleanup() -> Result<()> {
    let enabled = AppConfig::update(|config| {
        config.cleanup.enabled = !config.cleanup.enabled;
        Ok(config.cleanup.enabled)
    })?;
    service_request(ShellCommand::ReloadConfig, QUICK)?;
    shell_notice(
        if enabled {
            "notice.cleanupOn"
        } else {
            "notice.cleanupOff"
        },
        false,
    );
    println!(
        "[{APP}] AI cleanup {}",
        if enabled { "enabled" } else { "disabled" }
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn toggle_linux_cleanup() -> Result<()> {
    bail!("AI cleanup shortcut toggling is only available on Linux")
}

#[cfg(target_os = "linux")]
pub(crate) fn hotkey_is_none(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "none" | "off" | "disabled"
    )
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn toggle_linux_delivery_mode() -> Result<()> {
    bail!("delivery cycling is only available on Linux")
}

#[cfg(target_os = "linux")]
pub(crate) fn write_shortcut_state(shortcuts: Vec<(String, String)>) -> Result<()> {
    let value = shortcuts
        .into_iter()
        .map(|(id, keys)| (id, gnome_keys::readable(&keys)))
        .collect::<BTreeMap<_, _>>();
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
