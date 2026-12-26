//! Keyboard and pointer on X11 desktops (Xfce, Cinnamon, MATE, i3, Plasma X11), through XTEST.
use anyhow::{ensure, Context, Result};
use std::time::Duration;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        xkb::{ConnectionExt as _, ID},
        xproto::{
            ConnectionExt as _, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT,
            KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
        },
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const NO_SYMBOL: u32 = 0;
const SHIFT: u32 = 42;
/// Kernel key numbers are eight below the X11 ones.
const X11_OFFSET: u32 = 8;
/// Apps read a changed keyboard map on their own time, and nothing says when they have.
const MAP_SETTLE: Duration = Duration::from_millis(80);

pub(crate) struct X11Input {
    connection: RustConnection,
    root: u32,
    first: u8,
    width: usize,
    /// The user's own map, as it was before any character was added to unused keys.
    symbols: Vec<u32>,
    added: Added,
}

/// Characters put on unused keys. They stay there, so text in the same language changes the
/// keyboard map once: every change makes every app read the map again.
struct Added {
    spare: Vec<u8>,
    /// The ones used longest ago come first.
    keys: Vec<(char, u8)>,
}
impl Added {
    fn code(&self, ch: char) -> Option<u8> {
        self.keys
            .iter()
            .find(|(own, _)| *own == ch)
            .map(|(_, code)| *code)
    }
    /// Gives every character a key, and returns the keys that change, in order, with whether one
    /// of them had another character before. There may not be more characters than spare keys.
    fn assign(&mut self, characters: &[char]) -> (Vec<(u8, char)>, bool) {
        let (kept, old): (Vec<_>, Vec<_>) = std::mem::take(&mut self.keys)
            .into_iter()
            .partition(|(ch, _)| characters.contains(ch));
        let taken = |code| kept.iter().chain(&old).any(|(_, own)| *own == code);
        let unused: Vec<_> = self
            .spare
            .iter()
            .copied()
            .filter(|code| !taken(*code))
            .collect();
        let mut unused = unused.into_iter();
        let mut replaced = old.into_iter();
        let mut changes = Vec::new();
        let mut reused = false;
        for ch in characters {
            if kept.iter().any(|(own, _)| own == ch) {
                continue;
            }
            let code = unused.next().or_else(|| {
                reused = true;
                replaced.next().map(|(_, code)| code)
            });
            changes.extend(code.map(|code| (code, *ch)));
        }
        self.keys = replaced
            .chain(kept)
            .chain(changes.iter().map(|(code, ch)| (*ch, *code)))
            .collect();
        changes.sort_unstable();
        (changes, reused)
    }
}
/// Keys next to each other can change in one request, which apps hear about once.
fn runs(changes: &[(u8, char)]) -> impl Iterator<Item = &[(u8, char)]> {
    changes.chunk_by(|a, b| a.0 + 1 == b.0)
}

impl X11Input {
    /// `None` on Wayland, where X11 keys reach only the X11 apps.
    pub(crate) fn connect() -> Result<Option<Self>> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_none() {
            return Ok(None);
        }
        let (connection, screen) = x11rb::connect(None).context("connecting to the X11 desktop")?;
        ensure!(
            connection
                .extension_information(x11rb::protocol::xtest::X11_EXTENSION_NAME)?
                .is_some(),
            "this X11 server does not accept keys from apps (no XTEST)"
        );
        connection.xkb_use_extension(1, 0)?.reply()?;
        let (first, last) = (
            connection.setup().min_keycode,
            connection.setup().max_keycode,
        );
        let root = connection.setup().roots[screen].root;
        let map = connection
            .get_keyboard_mapping(first, last - first + 1)?
            .reply()?;
        let width = usize::from(map.keysyms_per_keycode);
        let spare = map
            .keysyms
            .chunks(width)
            .enumerate()
            .filter(|(_, symbols)| symbols.iter().all(|symbol| *symbol == NO_SYMBOL))
            .map(|(offset, _)| first + offset as u8)
            .collect();
        Ok(Some(Self {
            connection,
            root,
            first,
            width,
            symbols: map.keysyms,
            added: Added {
                spare,
                keys: Vec::new(),
            },
        }))
    }
    pub(crate) fn pump(&mut self) -> Result<()> {
        while self.connection.poll_for_event()?.is_some() {}
        Ok(())
    }
    /// The key and Shift state that already give `symbol` in the first layout.
    fn existing(&self, symbol: u32) -> Option<(u8, bool)> {
        [false, true].into_iter().find_map(|shift| {
            self.symbols
                .chunks(self.width)
                .position(|symbols| symbols.get(usize::from(shift)) == Some(&symbol))
                .map(|offset| (self.first + offset as u8, shift))
        })
    }
    fn first_layout_active(&self) -> Result<bool> {
        let state = self
            .connection
            .xkb_get_state(ID::USE_CORE_KBD.into())?
            .reply()?;
        Ok(u8::from(state.group) == 0
            && !state
                .locked_mods
                .contains(x11rb::protocol::xproto::ModMask::LOCK))
    }
    fn stroke(&self, ch: char, first_layout: bool) -> Option<(u8, bool)> {
        let own = first_layout.then(|| self.existing(keysym(ch))).flatten();
        own.or_else(|| self.added.code(ch).map(|code| (code, false)))
    }
    pub(crate) fn prepare_text(&mut self, text: &str) -> Result<usize> {
        ensure!(
            !self.added.spare.is_empty(),
            "this keyboard map has no unused key for other characters"
        );
        let first_layout = self.first_layout_active()?;
        let mut needed = Vec::new();
        let mut covered = text.len();
        for (offset, ch) in text.char_indices() {
            if ch.is_control()
                || needed.contains(&ch)
                || (first_layout && self.existing(keysym(ch)).is_some())
            {
                continue;
            }
            if needed.len() == self.added.spare.len() {
                covered = offset;
                break;
            }
            needed.push(ch);
        }
        let (changes, reused) = self.added.assign(&needed);
        if changes.is_empty() {
            return Ok(covered);
        }
        // The previous characters may still be on their way to a slow app.
        if reused {
            std::thread::sleep(MAP_SETTLE);
        }
        for run in runs(&changes) {
            let symbols: Vec<_> = run
                .iter()
                .flat_map(|(_, ch)| std::iter::repeat_n(keysym(*ch), self.width))
                .collect();
            self.connection.change_keyboard_mapping(
                run.len() as u8,
                run[0].0,
                self.width as u8,
                &symbols,
            )?;
        }
        self.connection.sync()?;
        std::thread::sleep(MAP_SETTLE);
        Ok(covered)
    }
    fn send(&self, kind: u8, detail: u8) -> Result<()> {
        self.connection
            .xtest_fake_input(kind, detail, 0, self.root, 0, 0, 0)?
            .check()?;
        Ok(())
    }
    pub(crate) fn character(&mut self, ch: char) -> Result<()> {
        let (code, shift) = self
            .stroke(ch, self.first_layout_active()?)
            .context("this character is not on the prepared keyboard")?;
        let shift_code = (SHIFT + X11_OFFSET) as u8;
        if shift {
            self.send(KEY_PRESS_EVENT, shift_code)?;
        }
        let pressed = self
            .send(KEY_PRESS_EVENT, code)
            .and_then(|()| self.send(KEY_RELEASE_EVENT, code));
        if shift {
            self.send(KEY_RELEASE_EVENT, shift_code)?;
        }
        pressed
    }
    pub(crate) fn key(&mut self, code: u32, down: bool) -> Result<()> {
        // A shortcut names a letter, which other layouts keep on another key.
        let code = letter(code)
            .and_then(|ch| self.existing(keysym(ch)))
            .map_or((code + X11_OFFSET) as u8, |(code, _)| code);
        self.send(
            if down {
                KEY_PRESS_EVENT
            } else {
                KEY_RELEASE_EVENT
            },
            code,
        )
    }
    pub(crate) fn click(&mut self, x: i32, y: i32) -> Result<()> {
        self.connection
            .xtest_fake_input(
                MOTION_NOTIFY_EVENT,
                0,
                0,
                self.root,
                x.try_into()?,
                y.try_into()?,
                0,
            )?
            .check()?;
        self.send(BUTTON_PRESS_EVENT, 1)?;
        std::thread::sleep(Duration::from_millis(20));
        self.send(BUTTON_RELEASE_EVENT, 1)
    }
}
impl Drop for X11Input {
    fn drop(&mut self) {
        if self.added.keys.is_empty() {
            return;
        }
        std::thread::sleep(MAP_SETTLE);
        let mut keys: Vec<_> = self
            .added
            .keys
            .iter()
            .map(|(ch, code)| (*code, *ch))
            .collect();
        keys.sort_unstable();
        for run in runs(&keys) {
            let _ = self.connection.change_keyboard_mapping(
                run.len() as u8,
                run[0].0,
                self.width as u8,
                &vec![NO_SYMBOL; run.len() * self.width],
            );
        }
        let _ = self.connection.sync();
    }
}
/// Latin-1 characters are their own X11 symbol; all others are marked as Unicode.
fn keysym(ch: char) -> u32 {
    match u32::from(ch) {
        code @ (0x20..=0x7e | 0xa0..=0xff) => code,
        code => 0x0100_0000 | code,
    }
}
fn letter(code: u32) -> Option<char> {
    ["qwertyuiop", "asdfghjkl", "zxcvbnm"]
        .into_iter()
        .zip([16, 30, 44])
        .find_map(|(row, start)| row.chars().nth(code.checked_sub(start)? as usize))
}

#[cfg(test)]
mod tests {
    #[test]
    fn characters_keep_their_keys_until_the_keys_run_out() {
        let mut added = super::Added {
            spare: vec![10, 11, 12, 20],
            keys: Vec::new(),
        };
        let (changes, reused) = added.assign(&['a', 'b', 'c']);
        assert_eq!(changes, [(10, 'a'), (11, 'b'), (12, 'c')]);
        assert!(!reused);
        assert_eq!(super::runs(&changes).count(), 1);
        assert_eq!(added.assign(&['c', 'a']), (vec![], false));
        // One key is free, then the character used longest ago gives up its key.
        let (changes, reused) = added.assign(&['a', 'd', 'e']);
        assert_eq!(changes, [(11, 'e'), (20, 'd')]);
        assert!(reused);
        assert_eq!(super::runs(&changes).count(), 2);
        assert_eq!(added.code('b'), None);
        assert_eq!((added.code('a'), added.code('c')), (Some(10), Some(12)));
        let codes: std::collections::BTreeSet<_> =
            added.keys.iter().map(|(_, code)| code).collect();
        assert_eq!(codes.len(), added.keys.len());
    }
    #[test]
    fn characters_and_shortcut_letters_have_the_right_symbols() {
        assert_eq!(super::keysym('a'), 0x61);
        assert_eq!(super::keysym('é'), 0xe9);
        assert_eq!(super::keysym('م'), 0x0100_0645);
        assert_eq!(super::keysym('🙂'), 0x0101_f642);
        for (code, ch) in [(47, 'v'), (46, 'c'), (30, 'a'), (16, 'q'), (50, 'm')] {
            assert_eq!(super::letter(code), Some(ch));
        }
        for code in [28, 29, 42, 57, 110] {
            assert_eq!(super::letter(code), None);
        }
    }
}
