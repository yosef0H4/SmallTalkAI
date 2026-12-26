//! Shortcut keys on Hyprland (and Omarchy, which runs on it). Its portal only names the app's
//! shortcuts: a key reaches one after someone binds it. This binds the keys from Settings at run
//! time, never touches the user's files, and never takes a key that is already in use.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

/// Marks our own bindings, so ones left by a crash are found and replaced.
const MARK: &str = "SmallTalkAI: ";
const SHIFT: u32 = 1;
const CTRL: u32 = 4;
const ALT: u32 = 8;
const SUPER: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    modifiers: u32,
    key: String,
}
impl Chord {
    pub fn parse(text: &str) -> Option<Self> {
        let (mut modifiers, mut key) = (0, None);
        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "shift" => modifiers |= SHIFT,
                "ctrl" | "control" => modifiers |= CTRL,
                "alt" => modifiers |= ALT,
                "meta" | "super" | "win" => modifiers |= SUPER,
                "" | "none" | "capslock" => return None,
                name if key.is_some() || !name.chars().all(|ch| ch.is_ascii_alphanumeric()) => {
                    return None
                }
                name => key = Some(xkb_name(name)),
            }
        }
        Some(Self {
            modifiers,
            key: key?,
        })
    }
    fn names(&self) -> Vec<&str> {
        [
            (SUPER, "SUPER"),
            (CTRL, "CTRL"),
            (ALT, "ALT"),
            (SHIFT, "SHIFT"),
        ]
        .into_iter()
        .filter(|(bit, _)| self.modifiers & bit != 0)
        .map(|(_, name)| name)
        .collect()
    }
    /// As people read it, for example `Super+Alt+X`.
    pub fn label(&self) -> String {
        let mut parts: Vec<_> = self.names().into_iter().map(capitalized).collect();
        parts.push(capitalized(&self.key));
        parts.join("+")
    }
}
fn capitalized(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let first = name.chars().next().map(|ch| ch.to_ascii_uppercase());
    first.into_iter().chain(name.chars().skip(1)).collect()
}
/// The names Settings accepts, as the names that XKB and Hyprland use.
fn xkb_name(name: &str) -> String {
    match name {
        "enter" => "Return",
        "esc" => "Escape",
        "pageup" | "pgup" => "Prior",
        "pagedown" | "pgdown" | "pgdn" => "Next",
        other => return other.to_ascii_uppercase(),
    }
    .to_owned()
}

#[derive(Clone, Debug, Deserialize)]
struct Bind {
    modmask: u32,
    key: String,
    keycode: u32,
    #[serde(default)]
    description: String,
    #[serde(default)]
    submap: String,
}
impl Bind {
    fn uses(&self, chord: &Chord) -> bool {
        // The number row is often bound by key code, so that it works on every layout.
        let digit = chord
            .key
            .parse::<u32>()
            .ok()
            .filter(|_| chord.key.len() == 1);
        let code = digit.map(|digit| if digit == 0 { 19 } else { digit + 9 });
        self.submap.is_empty()
            && self.modmask == chord.modifiers
            && (self.key.eq_ignore_ascii_case(&chord.key)
                || (self.keycode != 0 && code == Some(self.keycode)))
    }
}

/// The wanted keys, or the same ones with Alt, Ctrl or Shift added when they are taken.
fn free_chord(wanted: &Chord, taken: impl Fn(&Chord) -> bool) -> Option<Chord> {
    [0, ALT, CTRL, SHIFT, CTRL | ALT]
        .into_iter()
        .map(|extra| Chord {
            modifiers: wanted.modifiers | extra,
            key: wanted.key.clone(),
        })
        .find(|chord| !taken(chord))
}

/// Hyprland is configured with Lua since 0.55 and with its own language before that.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Lua,
    Classic,
}

pub struct Shortcuts {
    language: Language,
    app: String,
    wanted: Vec<(String, String, Chord)>,
    bound: Vec<Chord>,
}
impl Shortcuts {
    /// `wanted` holds the shortcut id, its name for people, and the keys from Settings.
    pub fn bind(app: &str, wanted: Vec<(String, String, Chord)>) -> Result<Self> {
        let language = if request("eval return")?.trim() == "ok" {
            Language::Lua
        } else {
            Language::Classic
        };
        let mut shortcuts = Self {
            language,
            app: app.to_owned(),
            wanted,
            bound: Vec::new(),
        };
        shortcuts.apply()?;
        Ok(shortcuts)
    }
    /// Binds everything again and returns the keys that each shortcut really got. A reload of the
    /// Hyprland configuration drops all keys that were bound at run time.
    pub fn apply(&mut self) -> Result<Vec<(String, String)>> {
        let mut binds = binds()?;
        for chord in std::mem::take(&mut self.bound) {
            if binds
                .iter()
                .any(|bind| bind.uses(&chord) && bind.description.starts_with(MARK))
            {
                self.unbind(&chord)?;
            }
        }
        binds.retain(|bind| !bind.description.starts_with(MARK));
        let mut assigned = Vec::new();
        for (id, name, wanted) in self.wanted.clone() {
            let Some(chord) = free_chord(&wanted, |chord| {
                self.bound.contains(chord) || binds.iter().any(|bind| bind.uses(chord))
            }) else {
                tracing::warn!(shortcut = id, "every variant of these keys is in use");
                continue;
            };
            let answer = request(&bind_command(self.language, &self.app, &id, &name, &chord))?;
            ensure!(
                answer.trim() == "ok",
                "Hyprland did not accept the keys for {id}: {}",
                answer.trim()
            );
            assigned.push((id, chord.label()));
            self.bound.push(chord);
        }
        Ok(assigned)
    }
    fn unbind(&self, chord: &Chord) -> Result<()> {
        request(&unbind_command(self.language, chord)).map(drop)
    }
}
impl Drop for Shortcuts {
    fn drop(&mut self) {
        for chord in &self.bound {
            let _ = self.unbind(chord);
        }
    }
}
fn bind_command(language: Language, app: &str, id: &str, name: &str, chord: &Chord) -> String {
    // The name is translated text. Keep it from ending the string it is written in.
    let name: String = name
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '"' | '\\' | ','))
        .collect();
    match language {
        Language::Lua => format!(
            "eval hl.bind(\"{}\", hl.dsp.global(\"{app}:{id}\"), {{ description = \"{MARK}{name}\" }})",
            keys(chord)
        ),
        Language::Classic => format!(
            "keyword bindd {},{},{MARK}{name},global,{app}:{id}",
            chord.names().join(" "),
            chord.key
        ),
    }
}
fn unbind_command(language: Language, chord: &Chord) -> String {
    match language {
        Language::Lua => format!("eval hl.unbind(\"{}\")", keys(chord)),
        Language::Classic => format!("keyword unbind {},{}", chord.names().join(" "), chord.key),
    }
}
fn keys(chord: &Chord) -> String {
    let mut parts = chord.names();
    parts.push(&chord.key);
    parts.join(" + ")
}

fn binds() -> Result<Vec<Bind>> {
    serde_json::from_str(&request("j/binds")?).context("reading Hyprland's shortcut keys")
}
fn socket(name: &str) -> Option<PathBuf> {
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(
        PathBuf::from(runtime)
            .join("hypr")
            .join(instance)
            .join(name),
    )
}
pub fn running() -> bool {
    socket(".socket.sock").is_some_and(|path| path.exists())
}
fn request(command: &str) -> Result<String> {
    let path = socket(".socket.sock").context("Hyprland is not running")?;
    let mut stream = UnixStream::connect(path).context("connecting to Hyprland")?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(command.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

/// Hyprland's news, read without blocking. It becomes readable when something happened.
pub struct Events {
    pub stream: UnixStream,
    pending: Vec<u8>,
}
impl Events {
    pub fn connect() -> Result<Self> {
        let path = socket(".socket2.sock").context("Hyprland is not running")?;
        let stream = UnixStream::connect(path).context("listening to Hyprland")?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            pending: Vec::new(),
        })
    }
    /// Whether the configuration was loaded again since the last call.
    pub fn reloaded(&mut self) -> Result<bool> {
        let mut chunk = [0; 4096];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => anyhow::bail!("Hyprland closed its event connection"),
                Ok(count) => self.pending.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(take_reload(&mut self.pending))
    }
}
/// Uses up the complete lines and keeps a line that is still arriving.
fn take_reload(pending: &mut Vec<u8>) -> bool {
    let Some(end) = pending.iter().rposition(|byte| *byte == b'\n') else {
        return false;
    };
    let lines: Vec<u8> = pending.drain(..=end).collect();
    lines
        .split(|byte| *byte == b'\n')
        .any(|line| line.starts_with(b"configreloaded>>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind(modmask: u32, key: &str, keycode: u32) -> Bind {
        Bind {
            modmask,
            key: key.into(),
            keycode,
            description: String::new(),
            submap: String::new(),
        }
    }

    #[test]
    fn a_taken_key_moves_to_a_free_variant_and_is_never_shared() {
        // Omarchy: Super+X cuts, and Super+Shift+X opens a web app.
        let binds = [bind(SUPER, "X", 0), bind(SUPER | SHIFT, "X", 0)];
        let taken = |chord: &Chord| binds.iter().any(|bind| bind.uses(chord));
        let pick = |keys: &str| {
            free_chord(&Chord::parse(keys).unwrap(), taken)
                .unwrap()
                .label()
        };
        assert_eq!(pick("Meta+Z"), "Super+Z");
        assert_eq!(pick("Meta+X"), "Super+Alt+X");
        assert!(free_chord(&Chord::parse("Meta+Z").unwrap(), |_| true).is_none());
    }

    #[test]
    fn number_keys_bound_by_code_count_as_taken() {
        let one = Chord::parse("Meta+1").unwrap();
        assert!(bind(SUPER, "", 10).uses(&one));
        assert!(!bind(SUPER, "", 11).uses(&one));
        assert!(bind(SUPER, "", 19).uses(&Chord::parse("Meta+0").unwrap()));
        // Keys inside a submap only work while that submap is open.
        let mut submap = bind(SUPER, "1", 0);
        submap.submap = "resize".into();
        assert!(!submap.uses(&one));
    }

    #[test]
    fn unusable_keys_are_refused() {
        for keys in [
            "None",
            "",
            "CapsLock+S",
            "Meta+",
            "Meta",
            "Meta+a+b",
            "Meta+\"",
        ] {
            assert_eq!(Chord::parse(keys), None, "{keys}");
        }
    }

    #[test]
    fn commands_match_both_configuration_languages() {
        let chord = Chord::parse("Ctrl+Alt+PageDown").unwrap();
        assert_eq!(
            bind_command(Language::Lua, "app", "record", "Say \"hi\", now\\", &chord),
            "eval hl.bind(\"CTRL + ALT + Next\", hl.dsp.global(\"app:record\"), { description = \"SmallTalkAI: Say hi now\" })"
        );
        assert_eq!(
            bind_command(Language::Classic, "app", "record", "Record", &chord),
            "keyword bindd CTRL ALT,Next,SmallTalkAI: Record,global,app:record"
        );
        assert_eq!(
            unbind_command(Language::Classic, &chord),
            "keyword unbind CTRL ALT,Next"
        );
    }

    #[test]
    fn a_reload_split_over_two_reads_is_noticed_once() {
        let mut pending = b"activewindow>>foot,x\nconfigrel".to_vec();
        assert!(!take_reload(&mut pending));
        pending.extend_from_slice(b"oaded>>\nwork");
        assert!(take_reload(&mut pending));
        assert_eq!(pending, b"work");
        assert!(!take_reload(&mut pending));
    }
}
