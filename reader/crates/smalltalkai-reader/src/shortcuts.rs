//! Keyboard shortcuts, sleep and low memory, for each system.
use super::*;

pub(crate) fn start_desktop_integrations(app: App) {
    let told = app.clone();
    model_events::when_changed(move || told.show_hud());
    #[cfg(target_os = "linux")]
    {
        if let Err(error) = futures_lite::future::block_on(portal_identity::register()) {
            tracing::warn!(%error, "portal application identity is unavailable; this desktop may display SmallTalkAI as an unidentified application");
        }
        let memory_app = app.clone();
        std::thread::spawn(move || {
            if let Err(error) = futures_lite::future::block_on(memory_pressure_listener(memory_app))
            {
                tracing::debug!(%error, "desktop low-memory signal is unavailable");
            }
        });
        let suspend_app = app.clone();
        std::thread::spawn(move || {
            if let Err(error) = futures_lite::future::block_on(suspend_listener(suspend_app)) {
                tracing::debug!(%error, "system suspend signal is unavailable");
            }
        });
        if std::env::var_os("SMALLTALKAI_EMBEDDED_READER").is_none()
            && std::env::var_os("WAYLAND_DISPLAY").is_some()
        {
            let portal = app.clone();
            std::thread::spawn(move || {
                let mut delay = 2u64;
                loop {
                    let result = futures_lite::future::block_on(portal_shortcuts(portal.clone()));
                    tracing::warn!(
                        ?result,
                        "global shortcut portal ended; retrying with backoff"
                    );
                    std::thread::sleep(Duration::from_secs(delay));
                    delay = (delay * 2).min(60);
                }
            });
        }
        let tray_app = app.clone();
        if std::env::var_os("SMALLTALKAI_EMBEDDED_READER").is_none() {
            std::thread::spawn(move || start_tray(tray_app));
        }
        if std::env::var_os("SMALLTALKAI_EMBEDDED_READER").is_none()
            && std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var_os("DISPLAY").is_some()
        {
            let hotkeys = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = x11_hotkeys(hotkeys) {
                    tracing::error!(%error,"X11 global shortcuts stopped");
                }
            });
        }
    }
    #[cfg(windows)]
    {
        let tray_app = app.clone();
        if std::env::var_os("SMALLTALKAI_EMBEDDED_READER").is_none() {
            std::thread::spawn(move || windows_tray(tray_app));
        }
        let hotkeys = app.clone();
        if std::env::var_os("SMALLTALKAI_EMBEDDED_READER").is_none() {
            std::thread::spawn(move || {
                if let Err(error) = windows_hotkeys(hotkeys) {
                    tracing::error!(%error,"Windows global shortcuts stopped");
                }
            });
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn memory_pressure_listener(app: App) -> Result<()> {
    use futures_lite::StreamExt;

    let monitor = ashpd::desktop::memory_monitor::MemoryMonitor::new().await?;
    let mut warnings = monitor.receive_low_memory_warning().await?;
    while let Some(level) = warnings.next().await {
        let generation = app.inner.generation.current();
        let Some(incarnation) = app.inner.tts.try_incarnation() else {
            continue;
        };
        let retired = app.inner.tts.retire_if(Some(&incarnation), || {
            app.inner.generation.accepts(generation)
                && audio_is_idle(&app.inner.audio)
                && app
                    .inner
                    .session
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    .is_none_or(|session| session.generation == generation)
        });
        if matches!(retired, Ok(true)) {
            write_device_report(
                &format!("Stopped · system memory pressure ({level})"),
                false,
            );
        } else if let Err(error) = retired {
            tracing::warn!(%error,"memory-pressure worker cleanup failed");
        }
    }
    bail!("desktop low-memory signal stream ended")
}

#[cfg(target_os = "linux")]
pub(crate) async fn suspend_listener(app: App) -> Result<()> {
    use futures_lite::StreamExt;

    let connection = zbus::Connection::system().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?;
    let mut signals = proxy.receive_signal("PrepareForSleep").await?;
    while let Some(signal) = signals.next().await {
        let sleeping = signal.body().deserialize::<bool>()?;
        handle_power_transition(app.clone(), sleeping);
    }
    bail!("system suspend signal stream ended")
}

pub(crate) fn handle_power_transition(app: App, sleeping: bool) {
    if sleeping {
        if let Err(error) = app.action_stop() {
            tracing::warn!(%error,"could not stop reading before system suspend");
        }
        if let Err(error) = app.stop_server_workers() {
            tracing::warn!(%error,"could not stop API workers before system suspend");
        }
    } else if app
        .inner
        .store
        .load()
        .is_ok_and(|config| config.server.enabled)
    {
        if let Err(error) = app.start_server() {
            tracing::warn!(%error,"could not restart the API server after system resume");
        }
    }
}

pub(crate) fn dispatch_shortcut(app: App, id: String) {
    let action = match id.as_str() {
        "abort" => app.action_stop().map(|_| ()),
        "read-selection" => read_selection_hotkey(&app),
        "read-region" => read_region_hotkey(&app),
        "read-along" => app.action("read-along").map(|_| ()),
        "read-along-next" => app.action("read-along-next").map(|_| ()),
        "copy-region" => app.action("copy-region").map(|_| ()),
        "listen-clipboard" => app.action_toggle_clipboard_listening().map(|_| ()),
        _ => Ok(()),
    };
    if let Err(error) = action {
        tracing::warn!(%error,shortcut=%id,"shortcut action failed")
    }
}

pub(crate) fn shortcut_parts(binding: &str) -> Option<(Vec<&str>, &str)> {
    let mut parts = binding.split('+').map(str::trim);
    let mut modifiers = Vec::new();
    let key = loop {
        let part = parts.next()?;
        if parts.clone().next().is_none() {
            break part;
        }
        modifiers.push(part)
    };
    Some((modifiers, key))
}

#[cfg(target_os = "linux")]
pub(crate) fn xdg_trigger(binding: &str) -> Option<String> {
    let (modifiers, key) = shortcut_parts(binding)?;
    let mut trigger = String::new();
    for modifier in modifiers {
        trigger.push_str(match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "<Control>",
            "alt" => "<Alt>",
            "shift" => "<Shift>",
            "meta" | "super" | "win" => "<Super>",
            _ => return None,
        });
    }
    let key = match key.to_ascii_lowercase().as_str() {
        "escape" => "Escape".to_owned(),
        "left" => "Left".to_owned(),
        "right" => "Right".to_owned(),
        "up" => "Up".to_owned(),
        "down" => "Down".to_owned(),
        "space" => "space".to_owned(),
        "return" | "enter" => "Return".to_owned(),
        "tab" => "Tab".to_owned(),
        "backspace" => "BackSpace".to_owned(),
        value if value.len() == 1 => value.to_owned(),
        value if value.starts_with('f') && value[1..].parse::<u8>().is_ok() => {
            value.to_ascii_uppercase()
        }
        _ => return None,
    };
    trigger.push_str(&key);
    Some(trigger)
}

#[cfg(target_os = "linux")]
pub(crate) fn x11_hotkeys(app: App) -> Result<()> {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ConnectionExt, GrabMode, KeyPressEvent, ModMask},
    };
    let config = app.inner.store.load()?;
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    let setup = c.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(first).saturating_add(1);
    let mapping = c.get_keyboard_mapping(first, count)?.reply()?;
    let per_key = mapping.keysyms_per_keycode as usize;
    let bindings = [
        ("read-selection", config.shortcuts.read_selection),
        ("read-region", config.shortcuts.read_region),
        ("read-along", config.shortcuts.read_along),
        ("copy-region", config.shortcuts.copy_region),
        ("listen-clipboard", config.shortcuts.listen_clipboard),
    ];
    let mut lookup = HashMap::new();
    for (id, binding) in bindings {
        let Some((modifiers, key)) = shortcut_parts(&binding) else {
            continue;
        };
        let Some(symbol) = x11_keysym(key) else {
            tracing::warn!(%binding,"unsupported X11 shortcut key");
            continue;
        };
        let Some(index) = mapping
            .keysyms
            .chunks(per_key)
            .position(|row| row.contains(&symbol))
        else {
            tracing::warn!(%binding,"shortcut key is not present in the X11 keymap");
            continue;
        };
        let code = first.saturating_add(index as u8);
        let mut mask = 0u16;
        for modifier in modifiers {
            mask |= match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ModMask::CONTROL.bits(),
                "alt" => ModMask::M1.bits(),
                "shift" => ModMask::SHIFT.bits(),
                "meta" | "super" | "win" => ModMask::M4.bits(),
                _ => 0,
            };
        }
        for locks in [
            0,
            ModMask::LOCK.bits(),
            ModMask::M2.bits(),
            ModMask::LOCK.bits() | ModMask::M2.bits(),
        ] {
            let _ = c
                .grab_key(
                    false,
                    root,
                    (mask | locks).into(),
                    code,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .check();
        }
        lookup.insert((code, mask), id.to_owned());
    }
    c.flush()?;
    tracing::info!(count = lookup.len(), "registered X11 global shortcuts");
    loop {
        let event = c.wait_for_event()?;
        if let x11rb::protocol::Event::KeyPress(KeyPressEvent { detail, state, .. }) = event {
            let modifiers = state.bits() & !(ModMask::LOCK.bits() | ModMask::M2.bits());
            if let Some(id) = lookup.get(&(detail, modifiers)) {
                let app = app.clone();
                let id = id.clone();
                std::thread::spawn(move || dispatch_shortcut(app, id));
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn x11_keysym(key: &str) -> Option<u32> {
    match key.to_ascii_lowercase().as_str() {
        "escape" => Some(0xff1b),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "return" | "enter" => Some(0xff0d),
        "tab" => Some(0xff09),
        "backspace" => Some(0xff08),
        "space" => Some(0x20),
        value if value.len() == 1 => Some(value.as_bytes()[0].to_ascii_lowercase() as u32),
        value if value.starts_with('f') => value[1..]
            .parse::<u32>()
            .ok()
            .filter(|number| (1..=24).contains(number))
            .map(|number| 0xffbd + number),
        _ => None,
    }
}

#[cfg(windows)]
pub(crate) fn windows_hotkeys(app: App) -> Result<()> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, MSG, WM_HOTKEY,
    };
    let config = app.inner.store.load()?;
    let bindings = [
        ("read-selection", config.shortcuts.read_selection),
        ("read-region", config.shortcuts.read_region),
        ("read-along", config.shortcuts.read_along),
        ("copy-region", config.shortcuts.copy_region),
        ("listen-clipboard", config.shortcuts.listen_clipboard),
    ];
    let mut actions = HashMap::new();
    for (index, (id, binding)) in bindings.into_iter().enumerate() {
        let Some((modifiers, key)) = shortcut_parts(&binding) else {
            continue;
        };
        let mut flags = 0;
        for modifier in modifiers {
            flags |= match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => MOD_CONTROL,
                "alt" => MOD_ALT,
                "shift" => MOD_SHIFT,
                "meta" | "super" | "win" => MOD_WIN,
                _ => 0,
            };
        }
        let Some(vk) = windows_virtual_key(key) else {
            tracing::warn!(%binding,"unsupported Windows shortcut key");
            continue;
        };
        if unsafe { RegisterHotKey(std::ptr::null_mut(), index as i32 + 1, flags, vk) } == 0 {
            tracing::warn!(%binding,"Windows shortcut registration failed; key may already be in use");
            continue;
        }
        actions.insert(index as i32 + 1, id.to_owned());
    }
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        if message.message == WM_HOTKEY {
            if let Some(id) = actions.get(&(message.wParam as i32)) {
                dispatch_shortcut(app.clone(), id.clone())
            }
        } else {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    app.handle(LocalRequest::Shutdown)?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn windows_virtual_key(key: &str) -> Option<u32> {
    match key.to_ascii_lowercase().as_str() {
        "escape" => Some(0x1b),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "return" | "enter" => Some(0x0d),
        "tab" => Some(0x09),
        "space" => Some(0x20),
        value if value.len() == 1 => Some(value.as_bytes()[0].to_ascii_uppercase() as u32),
        value if value.starts_with('f') => value[1..]
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=24).contains(n))
            .map(|n| 0x70 + n - 1),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn portal_shortcuts(app: App) -> Result<()> {
    use ashpd::desktop::global_shortcuts::{
        Activated, BindShortcutsOptions, Deactivated, GlobalShortcuts, NewShortcut,
    };
    use ashpd::desktop::CreateSessionOptions;
    use futures_lite::StreamExt;
    portal_identity::ensure_host_desktop_entry()?;
    let portal = GlobalShortcuts::new().await?;
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await?;
    let config = app.inner.store.load()?;
    let configured = [
        (
            "read-selection",
            "Read selected text",
            config.shortcuts.read_selection,
        ),
        (
            "read-region",
            "Read screen region",
            config.shortcuts.read_region,
        ),
        (
            "read-along",
            "Start read-along",
            config.shortcuts.read_along,
        ),
        (
            "copy-region",
            "Copy screen text",
            config.shortcuts.copy_region,
        ),
        (
            "listen-clipboard",
            "Toggle clipboard listening",
            config.shortcuts.listen_clipboard,
        ),
    ];
    let shortcuts = configured
        .iter()
        .map(|(id, description, binding)| {
            let shortcut = NewShortcut::new(*id, *description);
            if let Some(trigger) = xdg_trigger(binding) {
                shortcut.preferred_trigger(Some(trigger.as_str()))
            } else {
                shortcut
            }
        })
        .collect::<Vec<_>>();
    let request = portal
        .bind_shortcuts(&session, &shortcuts, None, BindShortcutsOptions::default())
        .await?;
    let _bound = request.response()?;
    let mut activated = portal.receive_activated().await?;
    let mut deactivated = portal.receive_deactivated().await?;
    enum PortalEvent {
        Activated(Option<Activated>),
        Deactivated(Option<Deactivated>),
    }
    let mut pending_selection = None;
    loop {
        let event = futures_lite::future::race(
            async { PortalEvent::Activated(activated.next().await) },
            async { PortalEvent::Deactivated(deactivated.next().await) },
        )
        .await;
        match event {
            PortalEvent::Activated(Some(event)) => {
                let id = event.shortcut_id().to_owned();
                if id == "read-selection" {
                    pending_selection = Some(app.begin_read_intent_with_pending(true)?);
                    app.show_hud();
                } else {
                    let app = app.clone();
                    std::thread::spawn(move || dispatch_shortcut(app, id));
                }
            }
            PortalEvent::Deactivated(Some(event)) if event.shortcut_id() == "read-selection" => {
                if let Some(generation) = pending_selection.take() {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        if app.inner.generation.accepts(generation) {
                            if let Err(error) = read_selection_hotkey_at(&app, generation) {
                                tracing::warn!(%error, "selection copy failed");
                            }
                        }
                    });
                }
            }
            PortalEvent::Activated(None) | PortalEvent::Deactivated(None) => {
                bail!("global shortcut portal signal stream ended")
            }
            PortalEvent::Deactivated(Some(_)) => {}
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_selection_hotkey(app: &App) -> Result<()> {
    let generation = app.begin_read_intent_with_pending(true)?;
    app.show_hud();
    read_selection_hotkey_at(app, generation)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_selection_hotkey_at(app: &App, generation: u64) -> Result<()> {
    let repeat_revision = app.begin_repeat_action("selection");
    app.show_read_phase(generation, "acquiring_selection");
    let _region = app
        .inner
        .region_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _clipboard_suppression = app.suppress_clipboard_watcher();
    let result = (|| {
        let config = app.inner.store.load()?;
        let text = read_selection_linux(app, generation, &config)?;
        anyhow::ensure!(
            app.inner.generation.accepts(generation),
            "selection read was canceled"
        );
        app.start_text_at("selection".into(), text.clone(), generation)?;
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Text {
                source: "selection".into(),
                text: text.clone(),
                options: Default::default(),
            },
        );
        Ok(())
    })();
    if let Err(error) = &result {
        app.report_intent_failure(generation, "Selection read failed", error, false);
    }
    result
}

#[cfg(windows)]
pub(crate) fn read_selection_hotkey(app: &App) -> Result<()> {
    let generation = app.begin_read_intent_with_pending(true)?;
    app.show_hud();
    read_selection_hotkey_at(app, generation)
}

#[cfg(windows)]
pub(crate) fn read_selection_hotkey_at(app: &App, generation: u64) -> Result<()> {
    let repeat_revision = app.begin_repeat_action("selection");
    app.show_read_phase(generation, "acquiring_selection");
    let _region = app
        .inner
        .region_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _clipboard_suppression = app.suppress_clipboard_watcher();
    let result = (|| {
        let config = app.inner.store.load()?;
        let text = windows_copy_selection(app, generation, &config)?;
        anyhow::ensure!(
            app.inner.generation.accepts(generation),
            "selection read was canceled"
        );
        app.start_text_at("selection".into(), text.clone(), generation)?;
        app.complete_repeat_action(
            repeat_revision,
            repeat::RepeatPayload::Text {
                source: "selection".into(),
                text,
                options: Default::default(),
            },
        );
        Ok(())
    })();
    if let Err(error) = &result {
        app.report_intent_failure(generation, "Selection read failed", error, false);
    }
    result
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_selection_hotkey(_app: &App) -> Result<()> {
    bail!("selection reading is not available on this platform")
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_selection_hotkey_at(_app: &App, _generation: u64) -> Result<()> {
    bail!("selection reading is not available on this platform")
}
