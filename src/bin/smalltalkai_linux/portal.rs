//! Shortcuts through the desktop portal.
use super::*;

pub(crate) fn show_shortcuts() -> Result<()> {
    service_request(ShellCommand::ShowShortcuts, QUICK)?;
    Ok(())
}

pub(crate) fn configure_shortcuts() -> Result<()> {
    let config = AppConfig::load()?;
    // The desktop may have no shortcuts in its portal, and then another way is in use.
    let active = fs::read_to_string(hotkey_backend_state_file())
        .ok()
        .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
        .filter(|state| state["status"] == "active")
        .and_then(|state| state["active"].as_str().map(str::to_owned));
    let uses_portal = config.general.linux_hotkey_backend == LinuxHotkeyBackend::Portal
        && active.is_none_or(|active| active == "portal");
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
pub(crate) enum PortalEvent {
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
pub(crate) fn portal_trigger(chord: &str) -> Option<String> {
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

/// Id, name and keys of every action, and of the quick sentences that have keys.
#[cfg(target_os = "linux")]
fn wanted_shortcuts(config: &AppConfig) -> Vec<(String, String, Option<String>)> {
    let locale = saved_ui_locale();
    let label = |action: &smalltalkai::shortcuts::Shortcut| {
        smalltalkai::localization::translate(locale, action.label, &[])
    };
    let chord = |id: &str| {
        smalltalkai::shortcuts::configured(config, Some(&config.reading.shortcuts))
            .find(|(configured, chord)| *configured == id && !hotkey_is_none(chord))
            .map(|(_, chord)| chord.to_owned())
    };
    let phrases = smalltalkai::shortcuts::phrases(config).into_iter();
    let phrases = phrases.map(|(id, phrase, chord)| (id, phrase, Some(chord)));
    smalltalkai::shortcuts::ACTIONS
        .iter()
        .map(|action| (action.id.to_owned(), label(action), chord(action.id)))
        .chain(phrases.filter(|(_, _, chord)| !chord.as_deref().is_none_or(hotkey_is_none)))
        .collect()
}

/// The ones whose keys the app can ask a desktop for by itself.
#[cfg(target_os = "linux")]
fn own_keys(wanted: Vec<(String, String, Option<String>)>) -> Vec<(String, String, Chord)> {
    wanted
        .into_iter()
        .filter_map(|(id, label, chord)| Some((id, label, Chord::parse(&chord?)?)))
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn keys_differ(next: &AppConfig, now: &AppConfig) -> bool {
    next.general != now.general
        || next.reading.shortcuts != now.reading.shortcuts
        || phrase_keys(next).ne(phrase_keys(now))
}

/// Keys on a GNOME whose portal has none. GNOME runs the `shortcut` command for them.
#[cfg(target_os = "linux")]
pub(crate) fn gnome_shortcuts_loop() -> Result<()> {
    let mut settings = wait::FileWatch::new(&[&AppConfig::config_path()]);
    let config = AppConfig::load()?;
    let program = std::env::current_exe().context("finding the app")?;
    write_shortcut_state(gnome_keys::bind(
        &program,
        own_keys(wanted_shortcuts(&config)),
    )?)?;
    write_hotkey_backend_state(
        config.general.linux_hotkey_backend,
        LinuxHotkeyBackend::Desktop,
        "active",
        None,
    )?;
    loop {
        // A half-written file says nothing yet. The next write wakes this again.
        if settings.wait(&[], None)
            && AppConfig::load().is_ok_and(|next| keys_differ(&next, &config))
        {
            return Ok(());
        }
    }
}

/// Whether the desktop's portal lacks what was asked for. The library names that itself only when
/// it reads the version; when the first read of the properties fails, as on GNOME 46, the plain
/// D-Bus answer comes through instead.
#[cfg(target_os = "linux")]
pub(crate) fn interface_missing(error: &ashpd::Error) -> bool {
    matches!(error, ashpd::Error::PortalNotFound(_))
        || error.to_string().contains("No such interface")
}

#[cfg(target_os = "linux")]
pub(crate) async fn portal_shortcuts_loop() -> Result<()> {
    use ashpd::desktop::global_shortcuts::{
        BindShortcutsOptions, ConfigureShortcutsOptions, GlobalShortcuts, NewShortcut,
    };
    use ashpd::desktop::CreateSessionOptions;
    use ashpd::zbus;
    use futures_lite::FutureExt;
    use futures_util::{FutureExt as FuturesUtilFutureExt, StreamExt};

    match ashpd::register_host_app(PORTAL_APP_ID.parse()?).await {
        // Portals before 1.19 have no register and look at the service's name instead.
        Ok(()) => {}
        Err(error) if interface_missing(&error) => {}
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
    let config = AppConfig::load()?;
    let wanted = wanted_shortcuts(&config);
    let shortcuts: Vec<_> = wanted
        .iter()
        .map(|(id, label, chord)| {
            // The desktop still decides, but without a suggestion every action starts unassigned.
            let suggested = chord.as_deref().and_then(portal_trigger);
            NewShortcut::new(id, label.clone()).preferred_trigger(suggested.as_deref())
        })
        .collect();
    let request = portal
        .bind_shortcuts(&session, &shortcuts, None, BindShortcutsOptions::default())
        .await?;
    let bound = request.response()?;
    let mut hyprland = if hyprland::running() {
        let wanted = own_keys(wanted);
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
        let news_of_own_keys = async {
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
            .or(news_of_own_keys)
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
                if AppConfig::load().is_ok_and(|next| keys_differ(&next, &config)) {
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
