//! Every page, tab and dialog except the model lists.
use crate::key_icons::KEY_ICONS;
use crate::kit::*;
#[cfg(not(target_os = "android"))]
use crate::media;
use crate::models;
use crate::platform::{phone, shown};
use crate::state::{Act, App, Dialog};
use crate::still::{col, el, row};
use crate::subtitles;
use crate::vr;
use crate::words::matches;
use crate::words::{self, t, with};
use rune::{El, Shape, Tx};
use serde_json::{json, Value};

mod dialogs;
mod general;
mod keyboard;
mod reading;
mod system;
mod voice;

pub use dialogs::dialog;
pub use general::speak;

#[cfg(test)]
use dialogs::*;
use general::*;
pub(crate) use keyboard::*;
use reading::*;
use system::*;
use voice::*;

type Draw = fn(&App) -> El;
pub struct Page {
    pub name: &'static str,
    pub art: &'static str,
    pub hint: &'static str,
    /// Name, contents, and what "Reset this page" puts back.
    pub tabs: &'static [(&'static str, Draw, &'static [&'static str])],
}
pub const PAGES: [Page; 6] = [
    Page {
        name: "win.general",
        art: "general",
        hint: "win.general_hint",
        tabs: &[
            ("win.text_and_files", text_page, &["general.read_on_open"]),
            ("win.shortcuts", shortcuts_page, SHORTCUT_KEYS),
            (
                "win.keyboard",
                keyboard_page,
                &[
                    "android.auto_start",
                    "android.auto_return",
                    "android.haptics",
                    "android.languages",
                    "android.typing_language",
                    "android.hand",
                    "android.hand_width",
                    "android.key_height",
                    "android.number_row",
                    "android.top_bar",
                    "android.tools_row",
                    "android.eastern_digits",
                    "android.autocorrect",
                    "android.suggestions",
                    "android.glide",
                    "android.clipboard_history",
                    "android.key_popups",
                    "android.key_sound",
                    "android.hold_delay",
                    "android.auto_caps",
                    "android.double_space",
                    "android.next_words",
                    "android.space_after_word",
                    "android.learn_words",
                    "android.key_symbols",
                    "android.emoji_key",
                    "android.ctrl_key",
                    "android.arrow_keys",
                    "android.slide_words",
                ],
            ),
            (
                "win.floating",
                floating_page,
                &["android.float_copies", "android.float_shots"],
            ),
            (
                "win.look",
                look_page,
                &[
                    "general.ui_theme",
                    "general.ui_language",
                    "general.capslock_behavior",
                    "general.start_at_login",
                ],
            ),
            ("win.vr", vr::page, vr::KEYS),
        ],
    },
    Page {
        name: "win.voice_page",
        art: "mic",
        hint: "win.dictation_hint",
        tabs: &[
            (
                "win.dictation",
                dictation_page,
                &[
                    "audio",
                    "output.delivery_mode",
                    "output.enabled_delivery_modes",
                    "output.preserve_clipboard",
                    "output.paced_typing_enabled",
                    "output.typing_speed_wpm",
                    "output.trailing_space",
                    "output.remove_punctuation",
                    "output.lowercase",
                    "output.capitalize_i",
                ],
            ),
            (
                "delivery.smart_paste",
                paste_page,
                &["output.smart_paste_rules"],
            ),
            ("win.cleanup", cleanup_page, &["cleanup"]),
        ],
    },
    Page {
        name: "win.reading",
        art: "book",
        hint: "win.reading_hint",
        tabs: &[
            (
                "win.read",
                read_page,
                &["reading.playback.output_device", "voice.speed_percent"],
            ),
            ("win.along", along_page, &["reading.read_along"]),
            (
                "win.selection",
                selection_page,
                &["reading.selection_copy", "reading.selection_copy_overrides"],
            ),
            (
                "win.speech",
                speech_page,
                &[
                    "reading.speech.excluded_words",
                    "reading.privacy.read_private_copies",
                    "voice.clean_text",
                    "voice.currency_words",
                ],
            ),
        ],
    },
    Page {
        name: "win.subtitles",
        art: "subs",
        hint: "win.subtitles_hint",
        tabs: &[
            (
                "win.subtitles",
                subtitles::page,
                &["subtitles.locked", "subtitles.source", "subtitles.app"],
            ),
            (
                "win.look",
                subtitles::look,
                &[
                    "subtitles.text_size",
                    "subtitles.lines",
                    "subtitles.transparency",
                    "subtitles.text_color",
                    "subtitles.edge",
                    "subtitles.edge_color",
                    "subtitles.edge_size",
                    "subtitles.box_color",
                    "subtitles.box_opacity",
                    "subtitles.x",
                    "subtitles.y",
                    "subtitles.width",
                ],
            ),
        ],
    },
    Page {
        name: "win.models",
        art: "chip",
        hint: "win.models_hint",
        tabs: &[
            ("win.dictation", models::dictation, models::STT_KEYS),
            ("win.read_aloud", models::voices, models::TTS_KEYS),
            ("win.image_text", models::images, models::OCR_KEYS),
            ("win.subtitles", models::subtitles, models::SUBS_KEYS),
        ],
    },
    Page {
        name: "win.system",
        art: "computer",
        hint: "win.system_hint",
        tabs: &[
            (
                "win.memory",
                engine_page,
                &[
                    "speech.watchdog",
                    "speech.idle_worker_timeout_secs",
                    "speech.processing_mode",
                    "reading.speech.processing_mode",
                    "reading.playback.keep_warm_seconds",
                    "reading.ocr.idle_timeout_secs",
                ],
            ),
            ("win.advanced", api_page, &["reading.server", "diagnostics"]),
        ],
    },
];
const SHORTCUT_KEYS: &[&str] = &[
    "general.enabled",
    "general.shortcut_reminders",
    "general.show_shortcuts_hotkey",
    "general.cancel_hotkey",
    "general.retry_delivery_hotkey",
    "general.record_hotkey",
    "general.toggle_delivery_hotkey",
    "general.toggle_cleanup_hotkey",
    "general.subtitles_hotkey",
    "general.subtitles_lock_hotkey",
    "general.recording_mode",
    "general.show_shortcuts_mode",
    "general.linux_hotkey_backend",
    "reading.shortcuts",
];

/// What "Find a setting" looks through: page, tab, and the names shown there.
const NAMES: &[(usize, usize, &[&str])] = &[
    (
        0,
        0,
        &[
            "win.open_file",
            "win.record",
            "win.read_on_open",
            "win.save_audio",
            "win.save_text",
        ],
    ),
    (
        0,
        1,
        &[
            "win.use_shortcuts",
            "win.reminders",
            "win.recording_mode",
            "win.show_mode",
            "win.key_record",
            "win.key_show",
            "win.key_cancel",
            "win.key_retry",
            "win.key_delivery",
            "win.key_cleanup",
            "win.key_subtitles",
            "win.key_subtitles_lock",
            "win.key_selection",
            "win.key_copies",
            "win.along",
            "win.read_screen",
            "win.copy_screen",
        ],
    ),
    (
        0,
        2,
        &[
            "win.auto_start",
            "win.auto_return",
            "win.haptics",
            "win.typing",
            "win.typing_look",
            "win.top_bar",
            "win.voice_only",
            "win.typing_language",
            "win.hand",
            "win.key_height",
            "win.number_row",
            "win.tools_row",
            "win.eastern_digits",
            "win.autocorrect",
            "win.suggestions",
            "win.glide",
            "win.clipboard_history",
            "win.key_popups",
            "win.key_sound",
            "win.hold_delay",
            "win.auto_caps",
            "win.double_space",
            "win.next_words",
            "win.space_after_word",
            "win.learn_words",
            "win.key_symbols",
            "win.emoji_key",
            "win.ctrl_key",
            "win.arrow_keys",
            "win.slide_words",
            "win.forget_learned",
        ],
    ),
    (
        0,
        3,
        &["win.floating", "win.float_copies", "win.float_shots"],
    ),
    (
        0,
        4,
        &[
            "win.theme",
            "win.language",
            "win.caps_tap",
            "win.start_at_login",
        ],
    ),
    (
        0,
        5,
        &[
            "win.vr_on",
            "win.vr_wrist",
            "win.vr_keyboard",
            "win.vr_background",
            "win.vr_bar",
            "win.vr_key_sound",
            "win.vr_subtitles",
        ],
    ),
    (
        1,
        0,
        &[
            "win.microphone",
            "win.gain",
            "win.finish_delay",
            "win.delivery",
            "win.keep_clipboard",
            "win.typing_speed",
            "win.trailing_space",
            "win.no_punctuation",
            "win.lowercase",
            "win.capital_i",
        ],
    ),
    (1, 1, &["win.paste_rules"]),
    (
        1,
        2,
        &[
            "win.cleanup_on",
            "win.address",
            "win.api_key",
            "win.instructions",
            "win.screenshot",
        ],
    ),
    (
        2,
        0,
        &[
            "win.output_device",
            "win.reading_speed",
            "win.read_screen",
            "win.copy_screen",
        ],
    ),
    (
        2,
        1,
        &[
            "win.turn_with",
            "win.background",
            "win.prefetch",
            "win.wait_after",
            "win.retries",
        ],
    ),
    (
        2,
        2,
        &[
            "win.copy_shortcut",
            "win.allow_clipboard",
            "win.clipboard_notice",
            "win.other_apps",
        ],
    ),
    (
        2,
        3,
        &[
            "win.clean_speech",
            "win.currency",
            "win.private_copies",
            "win.skip_words",
        ],
    ),
    (3, 0, &["win.subtitles", "win.subs_source", "win.subs_app"]),
    (
        3,
        1,
        &[
            "win.subs_size",
            "win.subs_lines",
            "win.subs_transparency",
            "win.subs_text_color",
            "win.subs_edge",
            "win.subs_outline_color",
            "win.subs_shadow_color",
            "win.subs_edge_size",
            "win.subs_box",
            "win.subs_box_color",
            "win.subs_width",
        ],
    ),
    (
        4,
        0,
        &[
            "win.dictation_model",
            "win.fallback_language",
            "win.engines",
        ],
    ),
    (4, 1, &["win.voices", "win.engines"]),
    (4, 2, &["win.image_model", "win.engines"]),
    (4, 3, &["win.subs_model", "win.engines"]),
    (
        5,
        0,
        &[
            "win.watchdog",
            "win.patience",
            "win.idle",
            "win.unload_all",
            "win.long",
        ],
    ),
    (
        5,
        1,
        &[
            "win.server",
            "win.token",
            "win.log_detail",
            "win.log_transcripts",
            "win.file",
            "win.trouble",
            "win.factory_reset",
        ],
    ),
];
pub fn search(query: &str) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    for &(page, tab, names) in NAMES {
        for id in names {
            let place = format!("{} {}", t(PAGES[page].name), t(PAGES[page].tabs[tab].0));
            if shown(id)
                && shown(PAGES[page].tabs[tab].0)
                && matches(query, &format!("{} {} {place}", t(id), words::english(id)))
            {
                found.push((page, tab, t(id)));
            }
        }
    }
    found
}

impl App {
    pub fn go(&mut self, page: usize, tab: Option<usize>) {
        self.page = page;
        let tab = tab.unwrap_or(self.tabs[page]);
        self.tabs[page] = if shown(PAGES[page].tabs[tab].0) {
            tab
        } else {
            0
        };
        self.open = None;
        self.say("");
        if PAGES[page].name == "win.subtitles" {
            self.refresh_subtitles();
        }
    }
}

/// A page that scrolls when it does not fit.
pub fn flow(s: &App, parts: impl IntoIterator<Item = El>) -> El {
    let id = format!("sheet:{}:{}", s.page, s.tabs[s.page]);
    scroller(s, &format!("{id}:scroll"), {
        let page = col().w_full().gap(10.0).children(parts);
        // A short page starts where the thumb is.
        if narrow() {
            page.min_h_frac(1.0).justify_end()
        } else {
            page
        }
    })
}
/// A page with a list or text that takes the space that is left.
/// In a window with less room than it needs the whole page scrolls instead.
pub fn fill(s: &App, needs: f32, parts: impl IntoIterator<Item = El>) -> El {
    let page = col().w_full().gap(8.0).children(parts);
    let around = if narrow() { 206.0 } else { 120.0 };
    if room() >= needs + around {
        return page.grow(1.0).min_h(0.0);
    }
    let id = format!("sheet:{}:{}:all", s.page, s.tabs[s.page]);
    scroller(s, &id, page.h(needs).shrink_by(0.0))
}
fn gap() -> El {
    el().grow(1.0)
}
/// What each area's own "Reset" puts back. Areas without settings have no button.
const AREAS: &[(&str, &[&str])] = &[
    (
        "win.how",
        &[
            "general.recording_mode",
            "general.show_shortcuts_mode",
            "general.linux_hotkey_backend",
        ],
    ),
    (
        "win.typing",
        &[
            "android.suggestions",
            "android.autocorrect",
            "android.glide",
            "android.clipboard_history",
            "android.haptics",
        ],
    ),
    (
        "win.typing_look",
        &[
            "android.typing_language",
            "android.hand",
            "android.key_height",
            "android.number_row",
        ],
    ),
    (
        "win.more_typing",
        &[
            "android.next_words",
            "android.space_after_word",
            "android.auto_caps",
            "android.double_space",
        ],
    ),
    (
        "win.more_keys",
        &[
            "android.hold_delay",
            "android.ctrl_key",
            "android.emoji_key",
            "android.arrow_keys",
            "android.tools_row",
            "android.slide_words",
            "android.key_symbols",
            "android.key_popups",
            "android.key_sound",
            "android.eastern_digits",
        ],
    ),
    ("win.typing_learn", &["android.learn_words"]),
    ("win.top_bar", &["android.top_bar"]),
    (
        "win.voice_only",
        &["android.auto_start", "android.auto_return"],
    ),
    ("win.keyboard_languages", &["android.languages"]),
    (
        "win.floating",
        &["android.float_copies", "android.float_shots"],
    ),
    ("win.theme", &["general.ui_theme"]),
    (
        "win.language_keyboard",
        &["general.ui_language", "general.capslock_behavior"],
    ),
    ("win.starting", &["general.start_at_login"]),
    ("win.microphone", &["audio"]),
    (
        "win.delivery",
        &[
            "output.delivery_mode",
            "output.enabled_delivery_modes",
            "output.preserve_clipboard",
        ],
    ),
    (
        "win.typing_speed",
        &["output.paced_typing_enabled", "output.typing_speed_wpm"],
    ),
    (
        "win.text",
        &[
            "output.trailing_space",
            "output.remove_punctuation",
            "output.lowercase",
            "output.capitalize_i",
        ],
    ),
    (
        "win.cleanup",
        &[
            "cleanup.enabled",
            "cleanup.base_url",
            "cleanup.model",
            "cleanup.reasoning_effort",
            "cleanup.prompt",
            "cleanup.timeout_ms",
            "cleanup.max_output_tokens",
        ],
    ),
    ("win.picture", &["cleanup.screenshot"]),
    (
        "win.playback",
        &["reading.playback.output_device", "voice.speed_percent"],
    ),
    (
        "win.turning",
        &[
            "reading.read_along.action",
            "reading.read_along.sequence",
            "reading.read_along.advance_key",
            "reading.read_along.background_advance",
            "reading.read_along.prefetch",
        ],
    ),
    (
        "win.timing",
        &[
            "reading.read_along.delay_ms",
            "reading.read_along.retry_count",
        ],
    ),
    ("win.selected_text", &["reading.selection_copy"]),
    (
        "win.how_it_speaks",
        &[
            "reading.privacy.read_private_copies",
            "voice.clean_text",
            "voice.currency_words",
        ],
    ),
    ("win.skip_words", &["reading.speech.excluded_words"]),
    ("win.stuck", &["speech.watchdog"]),
    (
        "win.idle",
        &[
            "speech.idle_worker_timeout_secs",
            "reading.playback.keep_warm_seconds",
            "reading.ocr.idle_timeout_secs",
        ],
    ),
    (
        "win.long",
        &["speech.processing_mode", "reading.speech.processing_mode"],
    ),
    ("win.api", &["reading.server"]),
    ("win.log", &["diagnostics"]),
    (
        "win.vr_start",
        &[
            "vr.enabled",
            "vr.wrist",
            "vr.wrist_ease",
            "vr.wrist_pose",
            "vr.wrist_reach",
            "vr.wrist_place",
            "vr.wrist_turn",
            "vr.float_place",
            "vr.float_turn",
        ],
    ),
    (
        "win.vr_keyboard",
        &[
            "vr.typing_language",
            "vr.keyboard_size",
            "vr.keyboard_width",
            "vr.keyboard_transparency",
            "vr.keyboard_bend",
            "vr.keyboard_background",
            "vr.keyboard_place",
            "vr.keyboard_turn",
            "vr.key_sound",
        ],
    ),
    ("win.vr_bar", &["vr.keyboard_bar"]),
    (
        "win.vr_subtitles",
        &[
            "vr.subtitles",
            "vr.subtitles_size",
            "vr.subtitles_transparency",
            "vr.subtitles_distance",
            "vr.subtitles_height",
        ],
    ),
    ("win.subs_lock", &["subtitles.locked"]),
    ("win.subs_listen", &["subtitles.source", "subtitles.app"]),
    (
        "win.look",
        &[
            "subtitles.text_size",
            "subtitles.lines",
            "subtitles.transparency",
            "subtitles.text_color",
            "subtitles.edge",
            "subtitles.edge_color",
            "subtitles.edge_size",
            "subtitles.box_color",
            "subtitles.box_opacity",
        ],
    ),
    (
        "win.subs_place",
        &["subtitles.x", "subtitles.y", "subtitles.width"],
    ),
];
/// A group with its own "Reset", unless this platform does without it.
pub fn section(s: &App, id: &str, art: &str, body: impl IntoIterator<Item = El>) -> El {
    if !shown(id) {
        return nothing();
    }
    let area = AREAS.iter().find(|area| area.0 == id);
    // The chosen shortcut is a setting of its own.
    let shortcut = SHORTCUTS
        .iter()
        .filter(|shortcut| id == "win.chosen_action" && shortcut.1 == s.selected("keys"))
        .map(|shortcut| shortcut.1);
    let keys = area.map_or(&[][..], |area| area.1).iter().copied();
    area_box(s, id, &t(id), art, keys.chain(shortcut).collect(), body)
}
/// A group with a "Reset" that puts `keys` back.
pub fn area_box(
    s: &App,
    id: &str,
    title: &str,
    art: &str,
    keys: Vec<&'static str>,
    body: impl IntoIterator<Item = El>,
) -> El {
    let reset = (!keys.is_empty() || id == "win.chosen_action").then(|| {
        low_button(
            s,
            &format!("reset:{id}"),
            (&t("win.reset"), &format!("{}: {title}", t("win.reset"))),
            s.broken.is_none() && s.changed(&keys),
            move |s: &mut App, _| s.reset(&keys),
        )
    });
    titled(title, art, reset, body)
}
pub fn named(id: &str, on: bool, control: El) -> El {
    if shown(id) {
        labeled(&t(id), on, control)
    } else {
        nothing()
    }
}
/// The name above a control.
pub fn caption(id: &str) -> El {
    if shown(id) {
        note(t(id))
    } else {
        nothing()
    }
}
/// Takes no room.
pub fn nothing() -> El {
    el().hidden(true)
}
/// Two groups side by side, or below each other where there is no room.
pub fn half(names: [&str; 2], left: El, right: El) -> El {
    if narrow() || !names.iter().all(|name| shown(name)) {
        return col()
            .w_full()
            .gap(10.0)
            .shrink_by(0.0)
            .child(left)
            .child(right)
            .hidden(!names.iter().any(|name| shown(name)));
    }
    row()
        .w_full()
        .gap(12.0)
        .items_stretch()
        .shrink_by(0.0)
        .child(
            col()
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .child(left.grow(1.0)),
        )
        .child(
            col()
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .child(right.grow(1.0)),
        )
}

pub fn toggle(s: &App, path: &'static str, name: &str, on: bool) -> El {
    if !shown(name) {
        return nothing();
    }
    check(path, &t(name), s.flag(path), on, move |s, value, _| {
        s.set(path, json!(value))
    })
}
pub fn options(list: &[(&str, &str)]) -> Vec<Choice> {
    list.iter()
        .filter(|(_, name)| shown(name))
        .map(|(value, name)| choice(*value, t(name)))
        .collect()
}
pub fn pick(s: &App, path: &'static str, name: &str, list: &[(&str, &str)], on: bool) -> El {
    if !shown(name) {
        return nothing();
    }
    combo(
        s,
        path,
        &t(name),
        s.get(path),
        options(list),
        on,
        move |s, value, _| s.set(path, value),
    )
}
pub fn dial(s: &App, path: &'static str, name: &str, span: Range, unit: &str, on: bool) -> El {
    if !shown(name) {
        return nothing();
    }
    let name = t(name);
    let control = slider(
        s,
        path,
        &name,
        s.num(path),
        span,
        &t(unit),
        on,
        move |s, value, _| s.set(path, number(value)),
    );
    labeled(&name, on, control)
}
fn command(
    s: &App,
    id: &'static str,
    name: &str,
    art: &str,
    on: bool,
    operation: &'static str,
    action: &'static str,
) -> El {
    if !shown(name) {
        return nothing();
    }
    button(s, id, &t(name), art, on && !s.is(id), move |s, _| {
        s.act(id, operation, json!({ "action": action }), |_, _, _| {})
    })
}

/// Dots under a heading in the model lists.
pub fn rule() -> El {
    el().w_full().h(2.0).shrink_by(0.0).shape_with(|[w, _], _| {
        Shape::new()
            .rect([0.0, 0.0, w, 1.0], theme().sh)
            .rect([0.0, 1.0, w, 1.0], theme().hi)
    })
}

#[cfg(test)]
mod tests;
