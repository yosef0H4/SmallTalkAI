//! Shortcut keys on GNOME versions whose portal has no shortcuts (before 48, so Ubuntu 24.04).
//! GNOME can run a command for a key. This adds such keys while the app runs, only touches its own
//! entries, and never takes a key that is already in use.
use super::chord::{free_chord, Chord};
use anyhow::{ensure, Context, Result};
use std::{path::Path, process::Command};

const SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const LIST: &str = "custom-keybindings";
const FOLDER: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/";
/// Starts the names of our own entries, so ones left by a crash are found and replaced.
const MARK: &str = "smalltalkai-";
/// Where GNOME and its usual extensions keep their keys.
const USED: [&str; 7] = [
    SCHEMA,
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.shell.keybindings",
    "org.gnome.shell.extensions.dash-to-dock",
    "org.gnome.shell.extensions.tiling-assistant",
];

fn gsettings(arguments: &[&str]) -> Result<String> {
    let output = Command::new("gsettings")
        .args(arguments)
        .output()
        .context("starting gsettings")?;
    ensure!(
        output.status.success(),
        "gsettings {}: {}",
        arguments.first().unwrap_or(&""),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn running() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|name| {
        name.split(':')
            .any(|part| part.eq_ignore_ascii_case("gnome"))
    }) && gsettings(&["get", SCHEMA, LIST]).is_ok()
}

/// What is between single quotes in a value as `gsettings` prints it.
fn strings(value: &str) -> impl Iterator<Item = &str> {
    value.split('\'').skip(1).step_by(2)
}
fn entries() -> Result<Vec<String>> {
    let list = gsettings(&["get", SCHEMA, LIST])?;
    Ok(strings(&list).map(str::to_owned).collect())
}
fn is_ours(entry: &str) -> bool {
    entry
        .strip_prefix(FOLDER)
        .is_some_and(|name| name.starts_with(MARK))
}
fn save(entries: &[String]) -> Result<()> {
    // An empty list needs its type.
    let list = if entries.is_empty() {
        "@as []".to_owned()
    } else {
        format!("['{}']", entries.join("', '"))
    };
    gsettings(&["set", SCHEMA, LIST, &list]).map(drop)
}
fn schema_of(entry: &str) -> String {
    format!("{SCHEMA}.custom-keybinding:{entry}")
}

/// `gsettings` takes text that begins with a quote for one of its own, so it always gets them.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}
fn set(schema: &str, key: &str, text: &str) -> Result<()> {
    gsettings(&["set", schema, key, &quoted(text)]).map(drop)
}

/// `<Super><Alt>x`, as GNOME writes keys.
fn accelerator(chord: &Chord) -> String {
    let mut text = String::new();
    for name in chord.names() {
        text += match name {
            "SUPER" => "<Super>",
            "CTRL" => "<Control>",
            "ALT" => "<Alt>",
            _ => "<Shift>",
        };
    }
    text + &match chord.key() {
        "SPACE" => "space".to_owned(),
        "BACKSPACE" => "BackSpace".to_owned(),
        key if key.len() == 1 => key.to_ascii_lowercase(),
        key => {
            let (first, rest) = key.split_at(1);
            first.to_owned() + &rest.to_ascii_lowercase()
        }
    }
}
fn read_accelerator(text: &str) -> Option<Chord> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((name, after)) = rest.strip_prefix('<').and_then(|rest| rest.split_once('>')) {
        parts.push(match name.to_ascii_lowercase().as_str() {
            "primary" => "ctrl".to_owned(),
            "mod4" => "super".to_owned(),
            "mod1" => "alt".to_owned(),
            other => other.to_owned(),
        });
        rest = after;
    }
    parts.push(rest.to_owned());
    Chord::parse(&parts.join("+"))
}

/// GNOME's portal describes keys as `Press <Super>z`. This is how people read them.
pub fn readable(description: &str) -> String {
    let keys = description
        .find('<')
        .and_then(|start| description[start..].split_whitespace().next());
    keys.and_then(read_accelerator)
        .map_or_else(|| description.to_owned(), |chord| chord.label())
}

fn used(entries: &[String]) -> Vec<Chord> {
    let mut texts: Vec<String> = USED
        .iter()
        // An extension that is not installed has no keys.
        .filter_map(|schema| gsettings(&["list-recursively", schema]).ok())
        .collect();
    texts.extend(
        entries
            .iter()
            .filter_map(|entry| gsettings(&["get", &schema_of(entry), "binding"]).ok()),
    );
    texts
        .iter()
        .flat_map(|text| strings(text))
        .filter_map(read_accelerator)
        .collect()
}

/// `wanted` holds the shortcut id, its name for people, and the keys from Settings. Returns the
/// keys that each one really got.
pub fn bind(program: &Path, wanted: Vec<(String, String, Chord)>) -> Result<Vec<(String, String)>> {
    let mut entries = entries()?;
    entries.retain(|entry| !is_ours(entry));
    let used = used(&entries);
    let mut bound: Vec<Chord> = Vec::new();
    let mut assigned = Vec::new();
    for (id, name, wanted) in wanted {
        let Some(chord) = free_chord(&wanted, |chord| {
            bound.contains(chord) || used.contains(chord)
        }) else {
            tracing::warn!(shortcut = id, "every variant of these keys is in use");
            continue;
        };
        let entry = format!("{FOLDER}{MARK}{id}/");
        let schema = schema_of(&entry);
        let command = format!("'{}' shortcut {id}", program.display());
        set(&schema, "name", &format!("SmallTalkAI: {name}"))?;
        set(&schema, "command", &command)?;
        set(&schema, "binding", &accelerator(&chord))?;
        entries.push(entry);
        assigned.push((id, chord.label()));
        bound.push(chord);
    }
    save(&entries)?;
    Ok(assigned)
}

/// Takes our keys away again.
pub fn unbind() -> Result<()> {
    let (ours, others): (Vec<_>, Vec<_>) = entries()?.into_iter().partition(|one| is_ours(one));
    if ours.is_empty() {
        return Ok(());
    }
    save(&others)?;
    for entry in ours {
        gsettings(&["reset-recursively", &schema_of(&entry)])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_survive_going_to_gnome_and_back() {
        for (keys, gnome) in [
            ("Meta+Alt+Space", "<Super><Alt>space"),
            ("Meta+X", "<Super>x"),
            ("Ctrl+Shift+F5", "<Control><Shift>F5"),
            ("Ctrl+Alt+PageDown", "<Control><Alt>Next"),
            ("Alt+Esc", "<Alt>Escape"),
            ("Meta+Backspace", "<Super>BackSpace"),
        ] {
            let chord = Chord::parse(keys).unwrap();
            assert_eq!(accelerator(&chord), gnome);
            assert_eq!(read_accelerator(gnome), Some(chord), "{gnome}");
        }
    }

    #[test]
    fn keys_that_gnome_uses_are_found_in_what_it_prints() {
        let printed = "org.gnome.shell.keybindings toggle-overview ['<Super>s', '<Primary><Mod4>o']\norg.gnome.shell.keybindings screenshot @as []\n";
        let found: Vec<_> = strings(printed).filter_map(read_accelerator).collect();
        assert_eq!(
            found,
            [Chord::parse("Meta+S"), Chord::parse("Ctrl+Meta+O")].map(Option::unwrap)
        );
    }

    #[test]
    fn descriptions_from_the_portal_read_like_keys() {
        assert_eq!(readable("Press <Super>z"), "Super+Z");
        assert_eq!(readable("Press <Control><Alt>Return"), "Ctrl+Alt+Return");
        // KDE's are fine as they are, and unknown ones stay.
        assert_eq!(readable("Meta+Z"), "Meta+Z");
        assert_eq!(readable("Press <Super>Print <x"), "Super+Print");
        assert_eq!(readable(""), "");
    }

    #[test]
    fn commands_and_sentences_with_quotes_reach_gnome_whole() {
        assert_eq!(
            quoted("'/usr/bin/app' record"),
            r"'\'/usr/bin/app\' record'"
        );
        assert_eq!(quoted(r"I'm here \o/"), r"'I\'m here \\o/'");
    }

    #[test]
    fn only_our_own_entries_are_ours() {
        assert!(is_ours(&format!("{FOLDER}smalltalkai-record/")));
        assert!(!is_ours(&format!("{FOLDER}custom0/")));
        assert!(!is_ours("/elsewhere/smalltalkai-record/"));
    }
}
