//! The VR tab: the keyboard and the subtitles inside a headset.
use crate::kit::*;
use crate::pages::{button_bar, TYPING_LANGUAGES, VR_BUTTONS};
use crate::pages::{dial, flow, pick, section, toggle};
use crate::platform::headless;
use crate::state::App;
use crate::words::t;
use rune::El;
use std::sync::LazyLock;

/// As on the phone, but by itself it follows this computer.
const TYPING: [(&str, &str); 4] = [
    ("auto", "win.vr_typing_auto"),
    TYPING_LANGUAGES[1],
    TYPING_LANGUAGES[2],
    TYPING_LANGUAGES[3],
];
const WRISTS: [(&str, &str); 4] = [
    ("left", "win.vr_left"),
    ("right", "win.vr_right"),
    ("float", "win.vr_float"),
    ("off", "win.vr_menu_only"),
];
/// Looked up once, as this is read each time the window is drawn.
static STEAMVR: LazyLock<bool> = LazyLock::new(|| headless() || has_steamvr());
#[cfg(any(windows, target_os = "linux"))]
fn has_steamvr() -> bool {
    smalltalkai::vr::steamvr_library().is_some()
}
/// Phones do not show this page.
#[cfg(not(any(windows, target_os = "linux")))]
fn has_steamvr() -> bool {
    false
}

pub fn page(s: &App) -> El {
    let on = s.flag("vr.enabled");
    let subtitles = on && s.flag("vr.subtitles");
    let help = if *STEAMVR {
        "win.vr_help"
    } else {
        "win.vr_missing"
    };
    let size = range(50.0, 200.0, 5.0);
    let fade = range(0.0, 90.0, 5.0);
    flow(
        s,
        [
            section(
                s,
                "win.vr_start",
                "headset",
                [
                    note(t(help)),
                    toggle(s, "vr.enabled", "win.vr_on", *STEAMVR || on),
                    labeled(
                        &t("win.vr_wrist"),
                        on,
                        pick(s, "vr.wrist", "win.vr_wrist", &WRISTS, on),
                    ),
                    dial(
                        s,
                        "vr.wrist_ease",
                        "win.vr_ease",
                        range(0.0, 100.0, 10.0),
                        "%",
                        on && matches!(s.str("vr.wrist"), "left" | "right"),
                    ),
                ],
            ),
            section(
                s,
                "win.vr_keyboard",
                "keys",
                [
                    labeled(
                        &t("win.typing_language"),
                        on,
                        pick(s, "vr.typing_language", "win.typing_language", &TYPING, on),
                    ),
                    toggle(s, "vr.autocorrect", "win.autocorrect", on),
                    dial(s, "vr.keyboard_size", "win.vr_size", size, "%", on),
                    dial(
                        s,
                        "vr.keyboard_width",
                        "win.vr_width",
                        range(70.0, 150.0, 5.0),
                        "%",
                        on,
                    ),
                    dial(
                        s,
                        "vr.keyboard_bend",
                        "win.vr_bend",
                        range(0.0, 100.0, 10.0),
                        "%",
                        on,
                    ),
                    dial(
                        s,
                        "vr.keyboard_transparency",
                        "win.subs_transparency",
                        fade,
                        "%",
                        on,
                    ),
                    toggle(s, "vr.keyboard_background", "win.vr_background", on),
                    toggle(s, "vr.key_sound", "win.vr_key_sound", on),
                    faint(t("win.vr_place_help")),
                ],
            ),
            section(
                s,
                "win.vr_bar",
                "bar",
                button_bar(s, "vr.keyboard_bar", "vr-bar", VR_BUTTONS),
            ),
            section(
                s,
                "win.vr_subtitles",
                "subs",
                [
                    toggle(s, "vr.subtitles", "win.vr_subtitles_on", on),
                    dial(s, "vr.subtitles_size", "win.vr_size", size, "%", subtitles),
                    dial(
                        s,
                        "vr.subtitles_transparency",
                        "win.subs_transparency",
                        fade,
                        "%",
                        subtitles,
                    ),
                    dial(
                        s,
                        "vr.subtitles_distance",
                        "win.vr_distance",
                        range(60.0, 400.0, 10.0),
                        "win.vr_cm",
                        subtitles,
                    ),
                    dial(
                        s,
                        "vr.subtitles_height",
                        "win.vr_height",
                        range(-35.0, 35.0, 1.0),
                        "°",
                        subtitles,
                    ),
                ],
            ),
        ],
    )
}
