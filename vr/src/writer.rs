//! Brings what is typed to its place: the program in front, or the chat of VRChat.
use crate::board::{Modifier, Named, Press};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

/// VRChat shows no more than this in one message.
const LONGEST: usize = 144;
/// VRChat drops messages that come too fast, and people need time to read.
const PAUSE: Duration = Duration::from_millis(3500);
const TYPING_ENDS: Duration = Duration::from_secs(8);

/// A message of the OSC protocol, which VRChat listens to.
fn osc(address: &str, text: Option<&str>, flags: &[bool]) -> Vec<u8> {
    fn put(message: &mut Vec<u8>, text: &str) {
        message.extend(text.as_bytes());
        // Ends with one to four zeros, so the length is a multiple of four.
        message.resize(message.len() / 4 * 4 + 4, 0);
    }
    let mut message = Vec::new();
    put(&mut message, address);
    let mut kinds = String::from(",");
    kinds.extend(text.map(|_| 's'));
    kinds.extend(flags.iter().map(|on| if *on { 'T' } else { 'F' }));
    put(&mut message, &kinds);
    if let Some(text) = text {
        put(&mut message, text);
    }
    message
}

/// Cuts a long text between words.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces = vec![String::new()];
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        while !word.is_empty() {
            let last = pieces.last_mut().expect("there is always one");
            let used = last.chars().count();
            let gap = usize::from(used > 0);
            if used + gap + word.len() <= LONGEST {
                last.extend(std::iter::repeat_n(' ', gap).chain(word.drain(..)));
            } else if used == 0 {
                last.extend(word.drain(..LONGEST));
            } else {
                pieces.push(String::new());
            }
        }
    }
    pieces.retain(|piece| !piece.is_empty());
    pieces
}

/// One thing that Undo takes back.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Letters one after the other are one step, and so are single deletes.
    Letters,
    Deletes,
    /// The first half of putting something else there.
    Replaces,
    /// Something said, swiped or pasted.
    Whole,
}
const STEPS: usize = 50;
pub struct Chat {
    socket: Option<UdpSocket>,
    address: String,
    text: String,
    /// The text before each step.
    before: Vec<String>,
    step: Option<Step>,
    waiting: std::collections::VecDeque<String>,
    sent: Option<Instant>,
    typing: Option<Instant>,
}
const PASTED: usize = 1000;
impl Chat {
    pub fn new() -> Self {
        Self::to("127.0.0.1:9000")
    }
    fn to(address: &str) -> Self {
        Self {
            socket: UdpSocket::bind("127.0.0.1:0").ok(),
            address: address.into(),
            text: String::new(),
            before: Vec::new(),
            step: None,
            waiting: Default::default(),
            sent: None,
            typing: None,
        }
    }
    fn tell(&self, message: &[u8]) {
        if let Some(socket) = &self.socket {
            let _ = socket.send_to(message, &self.address);
        }
    }
    /// Shows the others that a message is coming.
    fn typing(&mut self, on: bool) {
        if on != self.typing.is_some() {
            self.tell(&osc("/chatbox/typing", None, &[on]));
        }
        self.typing = on.then(Instant::now);
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    fn begins(&mut self, step: Step) {
        let goes_on = match self.step {
            Some(Step::Replaces) => step == Step::Whole || step == Step::Letters,
            last => step != Step::Whole && step != Step::Replaces && last == Some(step),
        };
        self.step = Some(step);
        if !goes_on {
            if self.before.len() == STEPS {
                self.before.remove(0);
            }
            self.before.push(self.text.clone());
        }
    }
    pub fn undo(&mut self) {
        if let Some(before) = self.before.pop() {
            self.text = before;
            self.step = None;
            self.typing(!self.text.is_empty());
        }
    }
    pub fn write(&mut self, text: &str) {
        let one = text.chars().nth(1).is_none();
        self.begins(if one { Step::Letters } else { Step::Whole });
        self.text.push_str(text);
        self.typing(true);
    }
    pub fn back(&mut self, count: usize) {
        self.begins(if count == 1 {
            Step::Deletes
        } else {
            Step::Replaces
        });
        for _ in 0..count {
            self.text.pop();
        }
        self.typing(!self.text.is_empty());
    }
    /// Takes back the last word.
    pub fn back_word(&mut self) {
        self.begins(Step::Whole);
        let kept = self.text.trim_end();
        let start = kept.rfind(char::is_whitespace);
        let kept = start.map_or(0, |at| {
            at + kept[at..].chars().next().map_or(0, char::len_utf8)
        });
        self.text.truncate(kept);
        self.typing(!self.text.is_empty());
    }
    pub fn paste(&mut self) {
        #[cfg(windows)]
        match smalltalkai::reader::clipboard_text() {
            // A long text would keep the chat busy for minutes.
            Ok(text) => self.write(&text.chars().take(PASTED).collect::<String>()),
            Err(error) => tracing::info!(%error, "nothing to paste"),
        }
    }
    pub fn send(&mut self) {
        self.waiting.extend(pieces(&self.text));
        self.clear();
        self.tick();
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.before.clear();
        self.step = None;
        self.typing(false);
    }
    pub fn tick(&mut self) {
        if self
            .typing
            .is_some_and(|since| since.elapsed() > TYPING_ENDS)
        {
            self.typing(false);
        }
        if self.sent.is_none_or(|sent| sent.elapsed() >= PAUSE) {
            if let Some(piece) = self.waiting.pop_front() {
                // The second is "send now", the third "make the sound".
                self.tell(&osc("/chatbox/input", Some(&piece), &[true, true]));
                self.sent = Some(Instant::now());
            }
        }
    }
}

#[cfg(not(windows))]
use no_keys as keys;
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
/// Whether a key means something to the computer even while the text goes to the chat.
pub fn beyond_text(key: &Press, with: &[Modifier]) -> bool {
    let text = matches!(
        key,
        Press::Char(_)
            | Press::Named(
                Named::Left
                    | Named::Up
                    | Named::Down
                    | Named::Right
                    | Named::Delete
                    | Named::Insert
                    | Named::Home
                    | Named::End
                    | Named::PageUp
                    | Named::PageDown
                    | Named::Tab
                    | Named::Backspace
                    | Named::Enter
                    | Named::Space
            )
    );
    !text || with.contains(&Modifier::Alt) || with.contains(&Modifier::Win)
}
/// Whether a program has a chat that is not reached by typing into its window. Any other game or
/// program just gets the text, like from a real keyboard.
pub fn has_chat(program: &str) -> bool {
    program.eq_ignore_ascii_case("VRChat")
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

/// Typing into other programs is only built for Windows so far. The chat works everywhere.
#[cfg(not(windows))]
mod no_keys {
    use super::*;
    pub fn front() -> Option<(isize, String)> {
        None
    }
    pub fn text(_: &str) {}
    pub fn press(_: &Press, _: &[Modifier]) {}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_are_cut_between_words() {
        let text = "one two three ".repeat(40);
        let cut = pieces(&text);
        assert!(cut.len() > 1 && cut.iter().all(|piece| piece.chars().count() <= LONGEST));
        assert_eq!(cut.join(" "), text.trim());
        let word = "س".repeat(300);
        assert_eq!(pieces(&word).concat(), word);
        assert!(pieces("  ").is_empty());
    }

    #[test]
    fn what_was_heard_wrong_is_taken_back_at_once() {
        let mut chat = Chat::to("127.0.0.1:9");
        chat.write("hi ");
        chat.write("I sink so ");
        chat.undo();
        assert_eq!(chat.text(), "hi ");
        "you"
            .chars()
            .for_each(|letter| chat.write(&letter.to_string()));
        (0..2).for_each(|_| chat.back(1));
        chat.undo();
        assert_eq!(chat.text(), "hi you");
        // A suggestion takes the place of the word.
        chat.back(3);
        chat.write("your ");
        chat.undo();
        assert_eq!(chat.text(), "hi you");
        chat.undo();
        chat.undo();
        chat.undo();
        assert_eq!(chat.text(), "");
        chat.write("sent");
        chat.send();
        chat.undo();
        assert_eq!(chat.text(), "", "what was sent stays sent");
    }

    #[test]
    fn vrchat_gets_the_message_when_it_is_sent() {
        let game = UdpSocket::bind("127.0.0.1:0").unwrap();
        game.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut chat = Chat::to(&game.local_addr().unwrap().to_string());
        let next = || {
            let mut bytes = [0; 512];
            let count = game.recv(&mut bytes).unwrap();
            bytes[..count].to_vec()
        };
        chat.write("hellp");
        assert_eq!(next(), b"/chatbox/typing\0,T\0\0");
        chat.back(1);
        chat.write("o");
        chat.send();
        assert_eq!(next(), b"/chatbox/typing\0,F\0\0");
        assert_eq!(next(), b"/chatbox/input\0\0,sTT\0\0\0\0hello\0\0\0");
        assert_eq!(chat.text(), "");
    }
}
