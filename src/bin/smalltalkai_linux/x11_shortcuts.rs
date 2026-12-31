//! Shortcuts on X11.
use super::*;

#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub(crate) struct X11Shortcut {
    pub(crate) id: String,
    pub(crate) keycode: u8,
    pub(crate) modifiers: u16,
    pub(crate) label: String,
}

#[cfg(target_os = "linux")]
pub(crate) fn enable_x11_detectable_autorepeat(
    connection: &impl x11rb::connection::Connection,
) -> Result<()> {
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

/// The keys of the quick sentences.
#[cfg(target_os = "linux")]
pub(crate) fn phrase_keys(config: &AppConfig) -> impl Iterator<Item = (String, String)> {
    let all = smalltalkai::shortcuts::phrases(config).into_iter();
    all.map(|(id, _, chord)| (id, chord))
        .filter(|(_, chord)| chord != smalltalkai::shortcuts::KEPT_BY_DESKTOP)
}

#[cfg(target_os = "linux")]
pub(crate) fn x11_shortcuts_loop() -> Result<()> {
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
        .map(|(id, chord)| (id.to_owned(), chord.to_owned()))
        .chain(phrase_keys(&config))
        .filter(|(_, chord)| !hotkey_is_none(chord))
        .map(|(id, chord)| parse_x11_shortcut(&connection, &id, &chord))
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
            .map(|item| (item.id.clone(), item.label.clone()))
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
                && AppConfig::load().is_ok_and(|next| keys_differ(&next, &config))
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
                        && portal_activation_allowed(&shortcut.id)
                    {
                        pressed.insert(event.detail, shortcut.id.clone());
                        dispatch_shortcut_activation(shortcut.id.clone());
                    }
                }
            }
            Event::KeyRelease(event) => {
                // The user may release a modifier before the trigger key.
                if let Some(id) = pressed.remove(&event.detail) {
                    dispatch_shortcut_deactivation(id);
                }
            }
            _ => {}
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn modifiers_match(expected: u16, actual: u16) -> bool {
    use x11rb::protocol::xproto::ModMask;
    let ignored = u16::from(ModMask::LOCK | ModMask::M2);
    actual & !ignored == expected
}

#[cfg(target_os = "linux")]
pub(crate) fn parse_x11_shortcut<C: x11rb::connection::Connection>(
    connection: &C,
    id: &str,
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
        id: id.to_owned(),
        keycode,
        modifiers,
        label: chord.to_owned(),
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn x11_keysym(key: &str) -> Option<u32> {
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
