//! What kind of desktop this is, and starting with it.
use super::*;

/// Keeps the login service in step with "Start with my computer" in Settings.
#[cfg(target_os = "linux")]
pub(crate) fn start_login_observer(config_path: PathBuf) {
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
pub(crate) fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_for_graphical_environment(timeout: Duration) {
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
pub(crate) fn refresh_graphical_environment() {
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
                | "XAUTHORITY"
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

pub(crate) struct RuntimeMarkerGuard;

impl Drop for RuntimeMarkerGuard {
    fn drop(&mut self) {
        cleanup_runtime_markers();
    }
}

pub(crate) fn cleanup_runtime_markers() {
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

pub(crate) fn install_user_service() -> Result<()> {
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

pub(crate) fn install_desktop_entries(exe: &Path) -> Result<()> {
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

pub(crate) fn ensure_service() -> Result<()> {
    service_request(ShellCommand::Ping, Duration::from_secs(3))
        .context("capture service is not reachable. Start it with `smalltalkai-linux daemon`")?;
    Ok(())
}
