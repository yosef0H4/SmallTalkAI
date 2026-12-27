//! A shortcut's keys, for the desktops where the app asks for them itself.

pub(super) const SHIFT: u32 = 1;
pub(super) const CTRL: u32 = 4;
pub(super) const ALT: u32 = 8;
pub(super) const SUPER: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub(super) modifiers: u32,
    pub(super) key: String,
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
    pub(super) fn key(&self) -> &str {
        &self.key
    }
    pub(super) fn names(&self) -> Vec<&str> {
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
        "enter" | "return" => "Return",
        "esc" | "escape" => "Escape",
        "pageup" | "pgup" | "prior" => "Prior",
        "pagedown" | "pgdown" | "pgdn" | "next" => "Next",
        other => return other.to_ascii_uppercase(),
    }
    .to_owned()
}

/// The wanted keys, or the same ones with Alt, Ctrl or Shift added when they are taken.
pub(super) fn free_chord(wanted: &Chord, taken: impl Fn(&Chord) -> bool) -> Option<Chord> {
    [0, ALT, CTRL, SHIFT, CTRL | ALT]
        .into_iter()
        .map(|extra| Chord {
            modifiers: wanted.modifiers | extra,
            key: wanted.key.clone(),
        })
        .find(|chord| !taken(chord))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
