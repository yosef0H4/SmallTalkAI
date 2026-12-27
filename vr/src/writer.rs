//! Brings what is typed to the program in front.
use crate::board::{Modifier, Named, Press};

#[cfg(not(windows))]
use linux_keys as keys;
#[cfg(windows)]
use windows_keys as keys;

/// Where scripts/vr-test.py wants the typing, so a test never types into the user's windows.
fn test_file() -> Option<&'static std::ffi::OsString> {
    static FILE: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| std::env::var_os("SMALLTALKAI_TEST_TYPED"))
        .as_ref()
}
fn note(file: &std::ffi::OsString, what: &str) {
    use std::io::Write;
    let file = std::fs::OpenOptions::new().append(true).open(file);
    if let Err(error) = file.and_then(|mut file| writeln!(file, "{what}")) {
        tracing::error!(%error, "the test cannot read what is typed");
    }
}
/// The window in front, and its program's name.
pub fn front() -> Option<(isize, String)> {
    match test_file() {
        Some(file) => {
            let named = std::path::Path::new(file).with_extension("front");
            let name = std::fs::read_to_string(named).unwrap_or_else(|_| "Test".into());
            Some((1, name))
        }
        None => keys::front(),
    }
}
pub fn text(text: &str) {
    match test_file() {
        Some(file) => note(file, &format!("text {text:?}")),
        None => keys::text(text),
    }
}
pub fn press(key: &Press, with: &[Modifier]) {
    match test_file() {
        Some(file) => note(file, &format!("press {key:?} {with:?}")),
        None => keys::press(key, with),
    }
}

/// What went wrong with the typing since the last time, for the user to see.
pub fn problem() -> Option<String> {
    keys::problem()
}

/// Linux types with the same service as dictation at the desk: the desktop's portal, a virtual
/// keyboard, or X11.
#[cfg(not(windows))]
mod linux_keys {
    use super::*;
    use serde_json::{json, Value};
    use smalltalkai::reader::desktop_input;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::{mpsc, Mutex, OnceLock};

    static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

    pub fn problem() -> Option<String> {
        PROBLEM.lock().ok()?.take()
    }
    /// Wayland does not tell programs which window is in front.
    pub fn front() -> Option<(isize, String)> {
        None
    }
    pub fn text(text: &str) {
        send(json!({"kind":"text", "text":text, "delay_ms":0}));
    }
    pub fn press(key: &Press, with: &[Modifier]) {
        match chord(key, with) {
            Some(chord) => send(json!({"kind":"key", "key":chord})),
            None => tracing::info!(?key, "Linux has no such key to press"),
        }
    }
    /// The desktop may ask for permission or take its time, and the picture must not wait for that.
    fn send(action: Value) {
        static KEYS: OnceLock<mpsc::Sender<Value>> = OnceLock::new();
        let keys = KEYS.get_or_init(|| {
            let (keys, waiting) = mpsc::channel::<Value>();
            std::thread::spawn(move || waiting.iter().for_each(|action| bring(&action)));
            keys
        });
        let _ = keys.send(action);
    }
    fn bring(action: &Value) {
        let done = match desktop_input(action.clone(), &|| true) {
            Err(error) if error.to_string() == reader_core::local_ipc::TYPING_UNSUPPORTED => {
                paste(action["text"].as_str().unwrap_or_default())
            }
            done => done,
        };
        if let Err(error) = done {
            tracing::warn!(%error, "what was typed in VR did not arrive");
            if let Ok(mut problem) = PROBLEM.lock() {
                *problem = Some(smalltalkai::localization::tr("notice.typingStopped"));
            }
        }
    }
    /// Some desktops take keys but no text, such as Arabic or emoji.
    fn paste(text: &str) -> anyhow::Result<()> {
        let shell = std::env::current_exe()?.with_file_name("smalltalkai-linux");
        let mut child = Command::new(shell)
            .arg("paste-text")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(text.as_bytes())?;
        }
        anyhow::ensure!(child.wait()?.success(), "pasting instead of typing failed");
        Ok(())
    }
    /// The names of `portal_input::chord`.
    pub(super) fn chord(key: &Press, with: &[Modifier]) -> Option<String> {
        let last = match key {
            Press::Char(c) if c.is_ascii_alphanumeric() => c.to_ascii_lowercase().to_string(),
            Press::Char(_) => return None,
            Press::Named(named) => match named {
                Named::Escape => "esc",
                Named::Tab => "tab",
                Named::Win => "win",
                Named::Left => "left",
                Named::Up => "up",
                Named::Down => "down",
                Named::Right => "right",
                Named::Delete => "delete",
                Named::Insert => "insert",
                Named::Home => "home",
                Named::End => "end",
                Named::PageUp => "pageup",
                Named::PageDown => "pagedown",
                Named::F1 => "f1",
                Named::F2 => "f2",
                Named::F3 => "f3",
                Named::F4 => "f4",
                Named::F5 => "f5",
                Named::F6 => "f6",
                Named::F7 => "f7",
                Named::F8 => "f8",
                Named::F9 => "f9",
                Named::F10 => "f10",
                Named::F11 => "f11",
                Named::F12 => "f12",
                Named::Backspace => "backspace",
                Named::Enter => "enter",
                Named::Space => "space",
                _ => return None,
            }
            .to_owned(),
        };
        let mut parts: Vec<&str> = Vec::new();
        for modifier in with {
            let name = match modifier {
                Modifier::Ctrl => "ctrl",
                Modifier::Alt => "alt",
                Modifier::Win => "win",
                Modifier::Shift => "shift",
            };
            if !parts.contains(&name) && name != last {
                parts.push(name);
            }
        }
        parts.push(&last);
        Some(parts.join("+"))
    }
}

#[cfg(windows)]
mod windows_keys {
    use super::*;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    /// Windows does not tell which window took the keys.
    pub fn problem() -> Option<String> {
        None
    }
    pub fn front() -> Option<(isize, String)> {
        // SAFETY: the buffer is as long as told, and the process handle is closed.
        unsafe {
            let window = GetForegroundWindow();
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
            if window.is_null() || handle.is_null() {
                return None;
            }
            let mut path = [0_u16; 1024];
            let mut length = path.len() as u32;
            let good = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length);
            CloseHandle(handle);
            let path = String::from_utf16_lossy(&path[..length as usize]);
            let name = path.rsplit('\\').next().unwrap_or_default();
            let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
            (good != 0).then(|| (window as isize, name.to_owned()))
        }
    }

    fn event(code: u16, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: code,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }
    fn send(events: &[INPUT]) {
        // SAFETY: the slice is whole, and its size is that of its type.
        let sent = unsafe {
            SendInput(
                events.len() as u32,
                events.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != events.len() {
            // Windows refuses this for programs with administrator rights.
            tracing::warn!("Windows did not accept the typed keys");
        }
    }
    pub fn text(text: &str) {
        let mut events = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            let (code, scan, flags) = match unit {
                0x0A => (VK_RETURN, 0, 0),
                _ => (0, unit, KEYEVENTF_UNICODE),
            };
            events.push(event(code, scan, flags));
            events.push(event(code, scan, flags | KEYEVENTF_KEYUP));
        }
        send(&events);
    }
    /// Its code, and whether it is one of the keys that were added to the first keyboards.
    fn code(named: Named) -> Option<(u16, bool)> {
        Some(match named {
            Named::Escape => (VK_ESCAPE, false),
            Named::Tab => (VK_TAB, false),
            Named::Win => (VK_LWIN, true),
            Named::Left => (VK_LEFT, true),
            Named::Up => (VK_UP, true),
            Named::Down => (VK_DOWN, true),
            Named::Right => (VK_RIGHT, true),
            Named::Delete => (VK_DELETE, true),
            Named::Insert => (VK_INSERT, true),
            Named::Home => (VK_HOME, true),
            Named::End => (VK_END, true),
            Named::PageUp => (VK_PRIOR, true),
            Named::PageDown => (VK_NEXT, true),
            Named::F1 => (VK_F1, false),
            Named::F2 => (VK_F2, false),
            Named::F3 => (VK_F3, false),
            Named::F4 => (VK_F4, false),
            Named::F5 => (VK_F5, false),
            Named::F6 => (VK_F6, false),
            Named::F7 => (VK_F7, false),
            Named::F8 => (VK_F8, false),
            Named::F9 => (VK_F9, false),
            Named::F10 => (VK_F10, false),
            Named::F11 => (VK_F11, false),
            Named::F12 => (VK_F12, false),
            Named::PrintScreen => (VK_SNAPSHOT, true),
            Named::Menu => (VK_APPS, true),
            Named::Pause => (VK_PAUSE, false),
            Named::CapsLock => (VK_CAPITAL, false),
            Named::NumLock => (VK_NUMLOCK, true),
            Named::ScrollLock => (VK_SCROLL, false),
            Named::PlayPause => (VK_MEDIA_PLAY_PAUSE, true),
            Named::Previous => (VK_MEDIA_PREV_TRACK, true),
            Named::Next => (VK_MEDIA_NEXT_TRACK, true),
            Named::Mute => (VK_VOLUME_MUTE, true),
            Named::VolumeDown => (VK_VOLUME_DOWN, true),
            Named::VolumeUp => (VK_VOLUME_UP, true),
            Named::Backspace => (VK_BACK, false),
            Named::Enter => (VK_RETURN, false),
            Named::Space => (VK_SPACE, false),
            // The board sends these as modifiers, pages or letters.
            Named::Talk
            | Named::Repeat
            | Named::Language
            | Named::Emoji
            | Named::Ctrl
            | Named::Alt
            | Named::Shift
            | Named::SelectAll
            | Named::Undo
            | Named::Redo
            | Named::Cut
            | Named::Copy
            | Named::Paste => return None,
        })
    }
    pub fn press(key: &Press, modifiers: &[Modifier]) {
        let mut held: Vec<u16> = modifiers
            .iter()
            .map(|modifier| match modifier {
                Modifier::Ctrl => VK_CONTROL,
                Modifier::Alt => VK_MENU,
                Modifier::Win => VK_LWIN,
                Modifier::Shift => VK_SHIFT,
            })
            .collect();
        let (code, extended) = match key {
            Press::Named(named) => match code(*named) {
                Some(code) => code,
                None => return,
            },
            Press::Char(c) => {
                // SAFETY: a plain call. It tells the key and its modifiers for the layout in use.
                let found = unsafe { VkKeyScanW(*c as u32 as u16) };
                if found != -1 {
                    ((found & 0xff) as u16, false)
                } else if c.is_ascii_alphanumeric() {
                    // The same place on any layout, such as C while Arabic is in use.
                    (c.to_ascii_uppercase() as u16, false)
                } else {
                    return text(&c.to_string());
                }
            }
        };
        held.dedup();
        // SAFETY: a plain call. Games read the place of the key rather than its code.
        let scan = |code: u16| unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_VSC) as u16 };
        let extra = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
        let mut events: Vec<INPUT> = held.iter().map(|m| event(*m, scan(*m), 0)).collect();
        events.push(event(code, scan(code), extra));
        events.push(event(code, scan(code), extra | KEYEVENTF_KEYUP));
        events.extend(
            held.iter()
                .rev()
                .map(|m| event(*m, scan(*m), KEYEVENTF_KEYUP)),
        );
        send(&events);
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_the_typing_service_knows() {
        let copy = linux_keys::chord(&Press::Char('C'), &[Modifier::Ctrl]);
        assert_eq!(copy.as_deref(), Some("ctrl+c"));
        let word = [Modifier::Ctrl, Modifier::Ctrl, Modifier::Shift];
        let word = linux_keys::chord(&Press::Named(Named::Left), &word);
        assert_eq!(word.as_deref(), Some("ctrl+shift+left"));
        let menu = linux_keys::chord(&Press::Named(Named::Win), &[]);
        assert_eq!(menu.as_deref(), Some("win"));
        assert_eq!(linux_keys::chord(&Press::Named(Named::Mute), &[]), None);
    }
}
