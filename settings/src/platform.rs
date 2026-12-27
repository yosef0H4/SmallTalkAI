//! What differs between Windows, Linux and Android. The window is the same everywhere, so this is
//! a list of what to leave out: something new shows on every platform until it is named here.
use std::sync::OnceLock;

static NAME: OnceLock<&'static str> = OnceLock::new();

/// "windows", "linux" or "android". Snapshots can ask for another one, to look at its layout.
pub fn name() -> &'static str {
    #[cfg(test)]
    if let Some(name) = LOOK_AS.with(std::cell::Cell::get) {
        return name;
    }
    NAME.get_or_init(|| match std::env::var("SMALLTALKAI_LOOK_AS").as_deref() {
        Ok("android") if headless() => "android",
        Ok("linux") if headless() => "linux",
        _ => std::env::consts::OS,
    })
}
// For tests, which look at every platform in one process.
#[cfg(test)]
thread_local! { pub static LOOK_AS: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) }; }
/// Whether there is no real window: a picture is made, or a test runs.
pub fn headless() -> bool {
    cfg!(test) || rune::is_headless()
}
pub fn phone() -> bool {
    name() == "android"
}

/// Names of tabs, groups, settings and buttons, as in the text catalog.
const WITHOUT: &[(&str, &[&str])] = &[
    (
        "windows",
        &[
            "win.keyboard",
            "win.floating",
            "win.shortcut_system",
            "win.setup_shortcuts",
            "win.buffer_notices",
            "win.move_file",
            "win.trouble",
            "win.share",
            "win.from_phone",
            "win.own_microphone",
        ],
    ),
    (
        "linux",
        &[
            "win.keyboard",
            "win.floating",
            "win.recording_mode",
            "win.show_mode",
            "win.caps_tap",
            "win.background",
            "win.move_file",
            "win.trouble",
            "win.share",
            "win.from_phone",
            "win.say_cable",
        ],
    ),
    (
        "android",
        &[
            "win.shortcuts",
            "win.talking",
            "win.vr",
            "win.starting",
            "win.caps_tap",
            "win.delivery",
            "win.typing_speed",
            "delivery.smart_paste",
            "win.picture",
            "win.reading_now",
            "win.from_screen",
            "win.say_keep_open",
            "win.say_suggest",
            "win.say_spelling",
            "win.say_sound",
            "win.live_talk",
            "win.own_microphone",
            "win.say_guide",
            "win.sentence_keys",
            "win.output_device",
            "win.along",
            "win.turning",
            "win.timing",
            "win.selected_text",
            "win.paste_rules",
            "win.subs_app",
            "win.api",
            "win.log",
            "win.open_settings_file",
            "win.open_folder",
            "win.settings_file",
            "win.cuda_get",
            "win.exit",
        ],
    ),
];
pub fn shown(id: &str) -> bool {
    !WITHOUT
        .iter()
        .any(|(platform, ids)| *platform == name() && ids.contains(&id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_name_left_out_exists() {
        for id in super::WITHOUT.iter().flat_map(|platform| platform.1) {
            assert_ne!(
                crate::words::english(id),
                *id,
                "{id} is not in the text catalog"
            );
        }
    }
}
