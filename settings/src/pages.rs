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
use crate::words::matches;
use crate::words::{self, t, with};
use rune::{El, Shape, Tx};
use serde_json::{json, Value};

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

// General

fn text_page(s: &App) -> El {
    let ready = !s.text.trim().is_empty();
    let recording = s
        .recording
        .as_ref()
        .is_some_and(|recording| recording.for_text);
    let busy = s.is("open");
    let mut top = bar([
        button(s, "open", &t("win.open_file"), "folder16", !busy, open),
        button(
            s,
            "record",
            &t(if recording { "win.stop" } else { "win.record" }),
            if recording { "stop16" } else { "rec16" },
            !s.is("record"),
            |s, _| s.record(true),
        ),
    ]);
    top = match &s.recording {
        Some(now) if now.for_text => top.child(wave(&now.wave)),
        _ if busy || s.is("record") => top.child(line(t("win.getting_text"), theme().ink)),
        _ => top.child(toggle(s, "general.read_on_open", "win.read_on_open", true).ml(8.0)),
    };
    let text = area(s, "text", &t("win.text"), &s.text, true, |s, text, _| {
        s.text = text
    })
    .grow(1.0);
    let (first, second) = if narrow() { (text, top) } else { (top, text) };
    fill(
        s,
        440.0,
        [
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .shrink_by(0.0)
                .child(icon("general", 32.0))
                .child(note(t("reader.hint")).grow(1.0).w(0.0)),
            first,
            second,
            bar([
                button(
                    s,
                    "speak",
                    &t("win.read_aloud"),
                    "sound16",
                    ready && !s.is("speak"),
                    |s, _| speak(s),
                ),
                button(s, "stop", &t("win.stop"), "stop16", true, |s, _| {
                    s.act(
                        "stop",
                        "reader-action",
                        json!({"action":"stop"}),
                        |_, _, _| {},
                    )
                }),
                button(
                    s,
                    "save-audio",
                    &t("win.save_audio"),
                    "disk16",
                    ready && !s.is("save-audio"),
                    |s, _| {
                        s.say(t("reader.making_audio"));
                        save(s, "save-audio", "reader-save-audio")
                    },
                ),
                button(
                    s,
                    "save-text",
                    &t("win.save_text"),
                    "disk16",
                    ready && !s.is("save-text"),
                    |s, _| save(s, "save-text", "reader-save-text"),
                ),
                button(s, "copy", &t("win.copy_text"), "copy16", ready, |s, tx| {
                    tx.copy(s.text.clone());
                    s.say(t("reader.copied"));
                }),
                button(s, "share-text", &t("win.share"), "", ready, |s, _| {
                    let body = json!({"action":"share_text","name":s.text_name,"text":s.text});
                    s.act("share-text", "platform-action", body, |_, _, _| {});
                })
                .hidden(!shown("win.share")),
                gap(),
                button(
                    s,
                    "clear",
                    &t("win.clear"),
                    "",
                    !s.text.is_empty(),
                    |s, _| {
                        s.write(String::new());
                        s.text_name.clear();
                    },
                ),
            ]),
        ],
    )
}
pub fn speak(s: &mut App) {
    let body = json!({"action":"read_text","text":s.text});
    s.act("speak", "reader-action", body, |_, _, _| {});
}
fn save(s: &mut App, key: &'static str, operation: &'static str) {
    let body = json!({"name":s.text_name,"text":s.text});
    s.act(key, operation, body, |s, answer, _| {
        s.say(with(
            "reader.saved",
            &[("path", answer["path"].as_str().unwrap_or_default())],
        ));
    });
}
/// Android has its own list of files, and turns the chosen one into text itself.
#[cfg(target_os = "android")]
fn open(s: &mut App, _: &mut Tx) {
    s.act(
        "pick",
        "platform-action",
        json!({"action":"open_file"}),
        |_, _, _| {},
    );
}
#[cfg(not(target_os = "android"))]
fn open(_: &mut App, tx: &mut Tx) {
    let ends = |list: &[&str]| list.iter().map(|end| (*end).to_owned()).collect::<Vec<_>>();
    let all = [media::TEXT, media::IMAGES, media::AUDIO].concat();
    let options = rune::FileDialogOptions {
        title: t("win.open_file"),
        filters: vec![(t("win.any_file"), ends(&all))],
        add_to_recent: false,
        ..Default::default()
    };
    tx.open_file(options, |s: &mut App, answer, _: &mut Tx| {
        if let Ok(Some(path)) = answer {
            load(s, &path);
        }
    });
}
#[cfg(not(target_os = "android"))]
fn load(s: &mut App, path: &std::path::Path) {
    let name = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    s.busy.insert("open");
    s.say("");
    let (backend, post, path) = (s.backend.clone(), s.post.clone(), path.to_owned());
    std::thread::spawn(move || {
        let text = media::read(&backend, &path).map_err(|error| format!("{error:#}"));
        post.send(move |s, _| s.opened(name, text, None));
    });
}

/// Windows records a shortcut as it is pressed. Elsewhere it is typed.
fn can_record_keys() -> bool {
    crate::platform::name() == "windows"
}

/// Name, where the shortcut is saved, and the heading it is under.
pub const SHORTCUTS: &[(&str, &str, &str)] = &[
    (
        "win.key_show",
        "general.show_shortcuts_hotkey",
        "win.everywhere",
    ),
    ("win.key_cancel", "general.cancel_hotkey", ""),
    ("win.key_retry", "general.retry_delivery_hotkey", ""),
    ("win.key_record", "general.record_hotkey", "win.dictation"),
    ("win.key_delivery", "general.toggle_delivery_hotkey", ""),
    ("win.key_cleanup", "general.toggle_cleanup_hotkey", ""),
    (
        "win.key_selection",
        "reading.shortcuts.read_selection",
        "win.reading",
    ),
    ("win.key_copies", "reading.shortcuts.listen_clipboard", ""),
    ("win.along", "reading.shortcuts.read_along", ""),
    ("win.read_screen", "reading.shortcuts.read_region", ""),
    ("win.copy_screen", "reading.shortcuts.copy_region", ""),
    (
        "win.key_subtitles",
        "general.subtitles_hotkey",
        "win.subtitles",
    ),
    (
        "win.key_subtitles_lock",
        "general.subtitles_lock_hotkey",
        "",
    ),
];
fn keys_shown(keys: &str) -> String {
    if keys.eq_ignore_ascii_case("none") || keys.is_empty() {
        return t("win.none");
    }
    keys.replace("CapsLock", "Caps Lock").replace('+', " + ")
}
fn shortcuts_page(s: &App) -> El {
    let mut rows = Vec::new();
    for (name, path, heading) in SHORTCUTS {
        if !heading.is_empty() {
            rows.push(entry("", vec![t(heading)]));
        }
        rows.push(entry(*path, vec![t(name), keys_shown(s.str(path))]));
    }
    let chosen = SHORTCUTS
        .iter()
        .find(|shortcut| shortcut.1 == s.selected("keys"));
    let (name, keys) = chosen.map_or_else(
        || (t("win.choose_action"), String::new()),
        |(name, path, _)| (t(name), s.str(path).to_owned()),
    );
    let set = !keys.is_empty() && !keys.eq_ignore_ascii_case("none");
    let hold_only = s
        .str("general.show_shortcuts_hotkey")
        .eq_ignore_ascii_case("capslock");
    let how = [
        caption("win.shortcut_system"),
        pick(
            s,
            "general.linux_hotkey_backend",
            "win.shortcut_system",
            &[
                ("portal", "win.portal"),
                ("x11", "win.x11"),
                ("desktop", "win.desktop_commands"),
            ],
            true,
        ),
        command(
            s,
            "setup-keys",
            "win.setup_shortcuts",
            "",
            true,
            "platform-action",
            "configure_shortcuts",
        ),
        caption("win.recording_mode"),
        pick(
            s,
            "general.recording_mode",
            "win.recording_mode",
            &[("hold", "win.hold_record"), ("toggle", "win.press_record")],
            true,
        ),
        caption("win.show_mode"),
        pick(
            s,
            "general.show_shortcuts_mode",
            "win.show_mode",
            &[("hold", "win.hold_show"), ("toggle", "win.press_show")],
            !hold_only,
        ),
    ];
    fill(
        s,
        if narrow() { 660.0 } else { 440.0 },
        [
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .shrink_by(0.0)
                .child(icon("keys", 32.0))
                .child(
                    col()
                        .grow(1.0)
                        .gap(4.0)
                        .child(toggle(s, "general.enabled", "win.use_shortcuts", true))
                        .child(toggle(
                            s,
                            "general.shortcut_reminders",
                            "win.reminders",
                            true,
                        )),
                )
                .child(command(
                    s,
                    "show-keys",
                    "win.show_shortcuts",
                    "",
                    true,
                    "platform-action",
                    "show_shortcuts",
                )),
            if narrow() { col() } else { row() }
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(14.0)
                .items_stretch()
                .child({
                    let list = table(
                        s,
                        "keys",
                        vec![
                            column(t("win.action"), 0.0),
                            column(t("win.shortcut"), 190.0),
                        ],
                        rows,
                        "",
                        change_shortcut,
                    );
                    if narrow() {
                        list
                    } else {
                        list.w(0.0)
                    }
                })
                .child(
                    if narrow() {
                        col().w_full()
                    } else {
                        col().w(270.0)
                    }
                    .shrink_by(0.0)
                    .gap(10.0)
                    .child(section(
                        s,
                        "win.chosen_action",
                        "",
                        [
                            bold(name, theme().ink),
                            line(
                                if keys.is_empty() {
                                    String::new()
                                } else {
                                    keys_shown(&keys)
                                },
                                theme().ink,
                            )
                            .h(18.0),
                            bar([
                                button(
                                    s,
                                    "keys-change",
                                    &t("win.change"),
                                    "",
                                    chosen.is_some(),
                                    change_shortcut,
                                ),
                                button(s, "keys-remove", &t("win.remove"), "", set, |s, _| {
                                    let path = s.selected("keys").to_owned();
                                    s.set(&path, json!("None"));
                                }),
                            ]),
                        ],
                    ))
                    .child(section(s, "win.how", "", how)),
                ),
        ],
    )
}
fn change_shortcut(s: &mut App, tx: &mut Tx) {
    let path = s.selected("keys").to_owned();
    if path.is_empty() {
        return;
    }
    let waiting = can_record_keys();
    let typed = s.str(&path).to_owned();
    s.edit("shortcut").replace_text(&typed);
    s.show(
        Dialog::Shortcut {
            path: path.clone(),
            waiting,
            problem: String::new(),
        },
        tx,
    );
    if waiting {
        listen_for_shortcut(s, path);
    }
}
fn listen_for_shortcut(s: &mut App, path: String) {
    let caps =
        path == "general.show_shortcuts_hotkey" && s.str("general.show_shortcuts_mode") == "hold";
    s.run(
        "hotkey-capture",
        json!({ "allow_caps_lock": caps }),
        move |s, answer, tx| {
            // The dialog may have been closed, or opened for another shortcut.
            if !matches!(&s.dialog, Some(Dialog::Shortcut { path: open, .. }) if *open == path) {
                return;
            }
            let problem = match answer {
                Ok(answer) if answer["cancelled"] == true => return s.close_dialog(tx),
                Ok(answer) => {
                    match (answer["hotkey"].as_str(), answer["unmodified_key"].as_str()) {
                        (Some(keys), _) => match assign_shortcut(s, &path, keys) {
                            Ok(()) => return s.close_dialog(tx),
                            Err(problem) => problem,
                        },
                        (_, Some(key)) => with("ui.shortcut_modifier_required", &[("key", key)]),
                        _ => answer["error"].as_str().unwrap_or_default().to_owned(),
                    }
                }
                Err(error) => error,
            };
            s.dialog = Some(Dialog::Shortcut {
                path,
                waiting: false,
                problem,
            });
        },
    );
}
fn assign_shortcut(s: &mut App, path: &str, keys: &str) -> Result<(), String> {
    let keys = if keys.trim().is_empty() {
        "None"
    } else {
        keys.trim()
    };
    let taken =
        |other: &&(&str, &str, &str)| other.1 != path && s.str(other.1).eq_ignore_ascii_case(keys);
    if !keys.eq_ignore_ascii_case("none") {
        if let Some((name, ..)) = SHORTCUTS.iter().find(taken) {
            return Err(with("win.shortcut_taken", &[("name", &t(name))]));
        }
    }
    s.set(path, json!(keys));
    Ok(())
}

// Only Android has a keyboard and a reader that floats over other apps.

/// Something Android has to allow first: what is missing, and the button that asks for it.
fn step(
    s: &App,
    id: &'static str,
    ready: bool,
    words: [&str; 2],
    buttons: [&str; 2],
    actions: [&'static str; 2],
) -> El {
    let (words, name, action) = if ready {
        (words[0], buttons[0], actions[0])
    } else {
        (words[1], buttons[1], actions[1])
    };
    let art = if ready { "shield" } else { "info" };
    let mut line = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(art, 16.0))
        .child(note(t(words)).grow(1.0).w(0.0));
    if !name.is_empty() {
        line = line.child(command(s, id, name, "", true, "platform-action", action));
    }
    line
}
/// What most people look for, and the rest only when they ask for it.
fn keyboard_page(s: &App) -> El {
    let phone = &s.state["phone"];
    let ready = |name: &str| phone[name] == true;
    let more = s.selected("more") == "open";
    let mut parts = Vec::new();
    if !(ready("microphone") && ready("keyboard")) {
        parts.push(section(
            s,
            "win.start",
            "info",
            [
                step(
                    s,
                    "ask-mic",
                    ready("microphone"),
                    ["win.mic_ready", "win.mic_missing"],
                    ["", "win.allow"],
                    ["", "ask_microphone"],
                ),
                step(
                    s,
                    "ask-keyboard",
                    ready("keyboard"),
                    ["win.keyboard_ready", "win.keyboard_missing"],
                    ["win.switch_keyboard", "win.turn_on"],
                    ["choose_keyboard", "enable_keyboard"],
                ),
            ],
        ));
    }
    parts.extend([
        section(s, "win.top_bar", "", top_bar(s)),
        section(
            s,
            "win.typing",
            "",
            [
                toggle(s, "android.suggestions", "win.suggestions", true),
                toggle(s, "android.autocorrect", "win.autocorrect", true),
                toggle(s, "android.glide", "win.glide", true),
                toggle(
                    s,
                    "android.clipboard_history",
                    "win.clipboard_history",
                    true,
                ),
                toggle(s, "android.haptics", "win.haptics", true),
            ],
        ),
        section(s, "win.typing_look", "", typing_keys(s)),
        section(
            s,
            "win.voice_only",
            "",
            [
                note(t("win.voice_only_help")),
                toggle(s, "android.auto_start", "win.auto_start", true),
                toggle(s, "android.auto_return", "win.auto_return", true),
            ],
        ),
        bar([button(
            s,
            "keyboard-more",
            &t(if more {
                "win.keyboard_less"
            } else {
                "win.keyboard_more"
            }),
            "",
            true,
            move |s: &mut App, _| s.select("more", if more { "" } else { "open" }),
        )]),
    ]);
    if more {
        parts.extend(more_keyboard(s));
    }
    parts.push(section(
        s,
        "win.keyboard_credit",
        "info",
        [
            note(t("win.keyboard_credit_text")),
            bar([command(
                s,
                "keyboard-credit",
                "win.keyboard_credit_open",
                "",
                true,
                "platform-action",
                "keyboard_credit",
            )]),
        ],
    ));
    flow(s, parts)
}
fn more_keyboard(s: &App) -> [El; 4] {
    let suggests = *s.get("android.suggestions") == json!(true);
    [
        section(
            s,
            "win.more_typing",
            "",
            [
                toggle(s, "android.next_words", "win.next_words", suggests),
                toggle(
                    s,
                    "android.space_after_word",
                    "win.space_after_word",
                    suggests,
                ),
                toggle(s, "android.auto_caps", "win.auto_caps", true),
                toggle(s, "android.double_space", "win.double_space", true),
            ],
        ),
        section(
            s,
            "win.more_keys",
            "",
            [
                named(
                    "win.hold_delay",
                    true,
                    pick(
                        s,
                        "android.hold_delay",
                        "win.hold_delay",
                        &[
                            ("short", "win.hold_short"),
                            ("normal", "win.hold_normal"),
                            ("long", "win.hold_long"),
                        ],
                        true,
                    ),
                ),
                toggle(s, "android.ctrl_key", "win.ctrl_key", true),
                toggle(s, "android.emoji_key", "win.emoji_key", true),
                toggle(s, "android.arrow_keys", "win.arrow_keys", true),
                toggle(s, "android.tools_row", "win.tools_row", true),
                toggle(s, "android.slide_words", "win.slide_words", true),
                toggle(s, "android.key_symbols", "win.key_symbols", true),
                toggle(s, "android.key_popups", "win.key_popups", true),
                toggle(s, "android.key_sound", "win.key_sound", true),
                toggle(s, "android.eastern_digits", "win.eastern_digits", true),
            ],
        ),
        section(
            s,
            "win.typing_learn",
            "",
            [
                toggle(s, "android.learn_words", "win.learn_words", true),
                faint(t("win.learn_hint")),
                bar([command(
                    s,
                    "forget-learned",
                    "win.forget_learned",
                    "",
                    true,
                    "platform-action",
                    "forget_learned",
                )]),
            ],
        ),
        section(
            s,
            "win.keyboard_languages",
            "",
            [models::keyboard_languages(s)],
        ),
    ]
}
/// What can stand in the row above the letters.
const TOP_BUTTONS: &[(&str, &str)] = &[
    ("talk", "win.bar_talk"),
    ("repeat", "win.bar_repeat"),
    ("emoji", "win.bar_emoji"),
    ("clipboard", "win.bar_clipboard"),
    ("language", "win.bar_language"),
    ("hand_left", "win.bar_hand_left"),
    ("hand_right", "win.bar_hand_right"),
    ("settings", "win.bar_settings"),
    ("undo", "win.bar_undo"),
    ("redo", "win.bar_redo"),
    ("select_all", "win.bar_select_all"),
    ("cut", "win.bar_cut"),
    ("copy", "win.bar_copy"),
    ("paste", "win.bar_paste"),
    ("escape", "win.bar_escape"),
    ("tab", "win.bar_tab"),
    ("ctrl", "win.bar_ctrl"),
    ("alt", "win.bar_alt"),
    ("shift", "win.bar_shift"),
    ("left", "win.bar_left"),
    ("right", "win.bar_right"),
    ("up", "win.bar_up"),
    ("down", "win.bar_down"),
    ("home", "win.bar_home"),
    ("end", "win.bar_end"),
];
/// The list with `name` there or not, or one place further on.
fn put_button(mut list: Vec<String>, name: &str, on: bool) -> Vec<String> {
    list.retain(|item| item != name);
    if on {
        list.push(name.to_owned());
    }
    list
}
fn move_button(mut list: Vec<String>, name: &str, later: bool) -> Vec<String> {
    if let Some(at) = list.iter().position(|item| item == name) {
        let to = if later { at + 1 } else { at.wrapping_sub(1) };
        if to < list.len() {
            list.swap(at, to);
        }
    }
    list
}
/// What is written on a button without a picture.
fn cap_words(name: &str) -> String {
    match name {
        "talk" => t("win.bar_talk"),
        "language" => "ع".into(),
        "escape" => "Esc".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        // Tab, Ctrl, Alt, Shift, Home and End.
        other => other[..1].to_uppercase() + &other[1..],
    }
}
/// The row as it is on the keyboard, to press what should move or go, and below it what can be added.
fn top_bar(s: &App) -> Vec<El> {
    const PATH: &str = "android.top_bar";
    const LIST: &str = "top-bar";
    let now: Vec<String> = s
        .get(PATH)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect();
    let chosen = TOP_BUTTONS
        .iter()
        .find(|button| button.0 == s.selected(LIST) && now.iter().any(|name| name == button.0));
    let cap = |&(name, words): &(&'static str, &'static str), on: bool| {
        let kept = now.clone();
        let there = now.iter().any(|item| item == name);
        keycap(
            s,
            &format!("top-bar:{name}"),
            (&cap_words(name), &t(words)),
            KEY_ICONS.iter().find(|icon| icon.name == name),
            (name == "talk", on),
            move |s: &mut App, _| {
                if !there {
                    s.set(PATH, json!(put_button(kept.clone(), name, true)));
                }
                s.select(LIST, if on { "" } else { name });
            },
        )
    };
    // The keyboard goes from left to right in every language.
    let keys = |caps: Vec<El>| {
        row()
            .w_full()
            .dir(rune::Direction::Ltr)
            .flex_wrap()
            .gap(4.0)
            .children(caps)
    };
    let shown = now
        .iter()
        .filter_map(|name| TOP_BUTTONS.iter().find(|button| button.0 == name))
        .map(|button| cap(button, chosen == Some(button)))
        .collect();
    let others: Vec<El> = TOP_BUTTONS
        .iter()
        .filter(|button| !now.iter().any(|name| name == button.0))
        .map(|button| cap(button, false))
        .collect();
    let mut out = vec![col()
        .w_full()
        .padding(7.0)
        .child(bevel(Edge::Sunken, theme().field))
        .child(keys(shown))];
    if let Some(&(name, words)) = chosen {
        let step = |id: &str, label: &str, art: &str, later: bool| {
            let kept = now.clone();
            let next = move_button(now.clone(), name, later);
            keycap(
                s,
                id,
                (art, &format!("{}: {}", t(label), t(words))),
                None,
                (false, false),
                move |s: &mut App, _| {
                    if next != kept {
                        s.set(PATH, json!(next));
                    }
                },
            )
        };
        let kept = now.clone();
        out.push(note(t(words)));
        out.push(
            row()
                .w_full()
                .dir(rune::Direction::Ltr)
                .gap(6.0)
                .items_center()
                .child(step("top-bar-earlier", "win.move_earlier", "◀", false))
                .child(step("top-bar-later", "win.move_later", "▶", true))
                .child(button(
                    s,
                    "top-bar-remove",
                    &t("win.bar_take_off"),
                    "",
                    true,
                    move |s: &mut App, _| {
                        s.set(PATH, json!(put_button(kept.clone(), name, false)));
                        s.select(LIST, "");
                    },
                )),
        );
    } else {
        out.push(faint(t("win.top_bar_hint")));
    }
    if !others.is_empty() {
        out.push(caption("win.bar_add"));
        out.push(keys(others));
    }
    out
}
fn typing_keys(s: &App) -> Vec<El> {
    let choose = |path: &'static str, name: &str, list: &[(&str, &str)]| {
        named(name, true, pick(s, path, name, list, true))
    };
    vec![
        choose(
            "android.typing_language",
            "win.typing_language",
            &[
                ("auto", "win.typing_auto"),
                ("both", "win.typing_both"),
                ("en", "win.typing_en"),
                ("ar", "win.typing_ar"),
            ],
        ),
        choose(
            "android.hand",
            "win.hand",
            &[
                ("full", "win.hand_full"),
                ("left", "win.hand_left"),
                ("right", "win.hand_right"),
            ],
        ),
        choose(
            "android.key_height",
            "win.key_height",
            &[
                ("low", "win.height_low"),
                ("normal", "win.height_normal"),
                ("tall", "win.height_tall"),
            ],
        ),
        toggle(s, "android.number_row", "win.number_row", true),
    ]
}
fn floating_page(s: &App) -> El {
    let phone = &s.state["phone"];
    let allowed = phone["floating_allowed"] == true;
    let on_screen = phone["floating_shown"] == true;
    let show = [
        "win.floating_on",
        if on_screen { "win.hide" } else { "win.show" },
    ];
    flow(
        s,
        [
            section(
                s,
                "win.floating",
                "screen",
                [
                    note(t("win.floating_help")),
                    step(
                        s,
                        "floating",
                        allowed,
                        [show[0], "win.floating_missing"],
                        [show[1], "win.allow"],
                        ["toggle_floating", "allow_floating"],
                    ),
                    faint(t("win.floating_restricted")).hidden(allowed),
                    bar([command(
                        s,
                        "app-info",
                        "win.app_info",
                        "",
                        true,
                        "platform-action",
                        "app_info",
                    )])
                    .hidden(allowed),
                    toggle(s, "android.float_copies", "win.float_copies", allowed),
                    named(
                        "win.float_shots",
                        allowed,
                        pick(
                            s,
                            "android.float_shots",
                            "win.float_shots",
                            &[
                                ("off", "win.off"),
                                ("read", "win.shots_read"),
                                ("copy", "win.shots_copy"),
                            ],
                            allowed,
                        ),
                    ),
                ],
            ),
            half(
                ["win.voices", "win.image_model"],
                models::link(s, "tts"),
                models::link(s, "ocr"),
            ),
        ],
    )
}

fn look_page(s: &App) -> El {
    let theme_now = s.str("general.ui_theme").to_owned();
    let themes = [
        ("auto", "win.same_as_system"),
        ("light", "win.light"),
        ("dark", "win.dark"),
        ("oled", "win.oled"),
    ];
    let picker = |(value, name): (&'static str, &str)| {
        radio(
            s,
            &format!("theme:{value}"),
            &t(name),
            theme_now == value,
            move |s, _| s.set("general.ui_theme", json!(value)),
        )
    };
    // The four of them are wider than some phones.
    let pickers = if narrow() {
        let pair = |at: usize| {
            col()
                .gap(6.0)
                .children([picker(themes[at]), picker(themes[at + 1])])
        };
        row().w_full().gap(32.0).child(pair(0)).child(pair(2))
    } else {
        row()
            .w_full()
            .justify_center()
            .gap(24.0)
            .children(themes.map(picker))
    };
    let keyboard = [
        caption("win.language"),
        combo(
            s,
            "general.ui_language",
            &t("win.language"),
            s.get("general.ui_language"),
            vec![
                choice("auto", t("win.same_as_system")),
                choice("en", "English"),
                choice("ar", "العربية"),
            ],
            true,
            |s, value, _| s.set("general.ui_language", value),
        ),
        caption("win.caps_tap"),
        pick(
            s,
            "general.capslock_behavior",
            "win.caps_tap",
            &[
                ("preserve_tap", "win.caps_normal"),
                ("always_off", "win.caps_off"),
            ],
            true,
        ),
        if shown("win.caps_tap") {
            faint(t("win.caps_hint"))
        } else {
            nothing()
        },
    ];
    flow(
        s,
        [
            section(
                s,
                "win.theme",
                "",
                [
                    row()
                        .w_full()
                        .justify_center()
                        .child(monitor())
                        .hidden(phone()),
                    pickers,
                ],
            ),
            half(
                ["win.language_keyboard", "win.starting"],
                section(s, "win.language_keyboard", "keys", keyboard),
                section(
                    s,
                    "win.starting",
                    "computer",
                    [toggle(
                        s,
                        "general.start_at_login",
                        "win.start_at_login",
                        true,
                    )],
                ),
            ),
        ],
    )
}
/// The monitor from Display Properties, showing the theme in use.
fn monitor() -> El {
    let th = theme();
    let screen = |x: f32, y: f32, w: f32, h: f32| el().absolute(x, y).size(w, h);
    let words = |x: f32, y: f32, text: &str, color| {
        screen(x, y, 100.0, 14.0).child(
            line(text, color).font(rune::TextStyle::new(10.0, 400.0).family(rune::Family::Sans)),
        )
    };
    el().size(250.0, 206.0)
        .dir(rune::Direction::Ltr)
        .child(screen(0.0, 0.0, 250.0, 176.0).child(bevel(Edge::Raised, th.face)))
        .child(screen(14.0, 14.0, 222.0, 148.0).child(bevel(
            Edge::Sunken,
            if th.face == OLED.face {
                th.face
            } else if th.dark {
                hx(0x17161F)
            } else {
                hx(0x9DB4D0)
            },
        )))
        .child(screen(38.0, 34.0, 174.0, 106.0).child(bevel(Edge::Raised, th.face)))
        .child(screen(41.0, 37.0, 168.0, 14.0).fill(th.blue))
        .child(words(46.0, 37.0, "SmallTalkAI", WHITE))
        .child(screen(43.0, 55.0, 44.0, 80.0).child(bevel(Edge::Sunken, th.field)))
        .child(icon("mic", 16.0).absolute(57.0, 61.0))
        .child(icon("book", 16.0).absolute(57.0, 85.0))
        .child(icon("chip", 16.0).absolute(57.0, 109.0))
        .child(screen(93.0, 55.0, 112.0, 40.0).child(bevel(Edge::Sunken, th.field)))
        .child(screen(101.0, 67.0, 100.0, 16.0).child(wave("▁▂▃▅▃▂▁▂▄▆▇▅▃")))
        .child(screen(162.0, 116.0, 42.0, 18.0).child(bevel(Edge::Raised, th.face)))
        .child(screen(224.0, 166.0, 8.0, 4.0).fill(th.blue))
        .child(screen(90.0, 176.0, 70.0, 14.0).child(bevel(Edge::Raised, th.face)))
        .child(screen(60.0, 190.0, 130.0, 12.0).child(bevel(Edge::Raised, th.face)))
}

// Dictation

const MODES: [(&str, &str); 6] = [
    ("smart_paste", "delivery.smart_paste"),
    ("type", "delivery.type"),
    ("paste_ctrl_v", "delivery.paste_ctrl_v"),
    ("paste_ctrl_shift_v", "delivery.paste_ctrl_shift_v"),
    ("paste_shift_insert", "delivery.paste_shift_insert"),
    ("clipboard", "delivery.clipboard"),
];
fn dictation_page(s: &App) -> El {
    let mut devices = vec![choice("", t("win.system_default"))];
    for device in s.state["microphones"].as_array().into_iter().flatten() {
        devices.push(choice(
            device["id"].clone(),
            device["name"].as_str().unwrap_or_default(),
        ));
    }
    let level = s.recording.as_ref().filter(|recording| !recording.for_text);
    let warning = match level.map(|level| &*level.warning) {
        Some("quiet") => t("win.mic_quiet"),
        Some("clipping") => t("win.mic_loud"),
        _ => String::new(),
    };
    let meter = row()
        .h(26.0)
        .w(174.0)
        .shrink_by(0.0)
        .px(6.0)
        .items_center()
        .child(bevel(Edge::Sunken, theme().field))
        .children(level.map(|level| wave(&level.wave)));
    let test = button(
        s,
        "level",
        &t(if level.is_some() {
            "win.stop"
        } else {
            "win.test_mic"
        }),
        if level.is_some() { "stop16" } else { "mic16" },
        !s.is("record"),
        |s, _| s.record(false),
    );
    let paced = s.flag("output.paced_typing_enabled");
    let speed = if paced {
        percent(s.num("output.typing_speed_wpm"))
    } else {
        100.0
    };
    flow(
        s,
        [
            models::link(s, "stt"),
            section(
                s,
                "win.microphone",
                "mic",
                [
                    named(
                        "win.device",
                        true,
                        combo(
                            s,
                            "audio.preferred_device_id",
                            &t("win.microphone"),
                            s.get("audio.preferred_device_id"),
                            devices,
                            true,
                            |s, value, _| s.set("audio.preferred_device_id", value),
                        ),
                    ),
                    named(
                        "win.level",
                        true,
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(8.0)
                            .items_center()
                            .child(meter)
                            .child(test)
                            .child(line(warning, theme().ink)),
                    ),
                    dial(
                        s,
                        "audio.gain",
                        "win.gain",
                        range(0.0, 10.0, 0.1),
                        "win.times",
                        true,
                    ),
                    dial(
                        s,
                        "audio.stop_grace_ms",
                        "win.finish_delay",
                        range(0.0, 10000.0, 250.0),
                        "win.ms",
                        true,
                    ),
                ],
            ),
            half(
                ["win.delivery", "win.typing_speed"],
                section(
                    s,
                    "win.delivery",
                    "clip",
                    [
                        note(t("win.use_now")),
                        pick(s, "output.delivery_mode", "win.delivery", &MODES, true),
                        toggle(s, "output.preserve_clipboard", "win.keep_clipboard", true),
                        bar([button(s, "cycle", &t("win.cycle"), "", true, |s, tx| {
                            s.show(Dialog::Cycle, tx)
                        })]),
                    ],
                ),
                section(
                    s,
                    "win.typing_speed",
                    "keys",
                    [
                        slider(
                            s,
                            "typing",
                            &t("win.typing_speed"),
                            speed,
                            range(0.0, 100.0, 1.0),
                            "%",
                            true,
                            |s, value, _| {
                                s.set_all(vec![
                                    ("output.paced_typing_enabled".into(), json!(value < 100.0)),
                                    (
                                        "output.typing_speed_wpm".into(),
                                        json!(words_per_minute(value)),
                                    ),
                                ])
                            },
                        ),
                        faint(if paced {
                            with(
                                "win.wpm",
                                &[("count", &s.num("output.typing_speed_wpm").to_string())],
                            )
                        } else {
                            t("win.instant")
                        }),
                    ],
                ),
            ),
            section(
                s,
                "win.text",
                "cleanup",
                [
                    pair(
                        toggle(s, "output.trailing_space", "win.trailing_space", true),
                        toggle(s, "output.lowercase", "win.lowercase", true),
                    ),
                    pair(
                        toggle(s, "output.remove_punctuation", "win.no_punctuation", true),
                        toggle(
                            s,
                            "output.capitalize_i",
                            "win.capital_i",
                            s.flag("output.lowercase"),
                        ),
                    ),
                ],
            ),
        ],
    )
}
fn pair(left: El, right: El) -> El {
    if narrow() {
        return col().w_full().gap(8.0).child(left).child(right);
    }
    row()
        .w_full()
        .gap(12.0)
        .child(row().grow(1.0).flex_basis(0.0).min_w(0.0).child(left))
        .child(row().grow(1.0).flex_basis(0.0).min_w(0.0).child(right))
}
/// The first half of the slider covers 50 to 2000 words a minute, the rest up to 4000.
fn words_per_minute(percent: f64) -> u64 {
    if percent <= 50.0 {
        (50.0 + percent / 50.0 * 1950.0).round() as u64
    } else {
        (2000.0 + (percent - 50.0).min(49.0) / 49.0 * 2000.0).round() as u64
    }
}
fn percent(wpm: f64) -> f64 {
    if wpm <= 2000.0 {
        ((wpm - 50.0) / 1950.0 * 50.0).round().max(0.0)
    } else {
        (50.0 + (wpm - 2000.0) / 2000.0 * 49.0).round()
    }
}

fn rules(s: &App) -> Vec<Value> {
    s.get("output.smart_paste_rules")
        .as_array()
        .cloned()
        .unwrap_or_default()
}
/// The rule for `app` becomes `mode`, or goes away.
fn set_rule(s: &mut App, app: &str, mode: Option<Value>) {
    let mut all = rules(s);
    all.retain(|rule| {
        !rule["app_id"]
            .as_str()
            .unwrap_or_default()
            .eq_ignore_ascii_case(app)
    });
    if let Some(mode) = mode {
        all.push(json!({"app_id":app,"mode":mode}));
        all.sort_by_key(|rule| rule["app_id"].as_str().unwrap_or_default().to_lowercase());
    }
    s.set("output.smart_paste_rules", Value::Array(all));
}
fn paste_modes() -> Vec<Choice> {
    options(&MODES[1..])
}
fn paste_page(s: &App) -> El {
    let rules = rules(s);
    let chosen = rules
        .iter()
        .find(|rule| rule["app_id"] == s.selected("rules"));
    let rows = rules
        .iter()
        .map(|rule| {
            let app = rule["app_id"].as_str().unwrap_or_default();
            let mode = rule["mode"].as_str().unwrap_or_default();
            crate::kit::Row {
                art: "app16",
                ..entry(app, vec![app.to_owned(), t(&format!("delivery.{mode}"))])
            }
        })
        .collect();
    let mode = chosen.map_or(Value::Null, |rule| rule["mode"].clone());
    fill(
        s,
        440.0,
        [
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .shrink_by(0.0)
                .child(icon("clip", 32.0))
                .child(note(t("win.paste_help")).grow(1.0).w(0.0)),
            table(
                s,
                "rules",
                vec![
                    column(t("win.app"), 0.0),
                    column(t("win.paste_with"), 220.0),
                ],
                rows,
                &t("win.no_apps"),
                |_, _| {},
            ),
            bar([
                button(s, "rule-add", &t("win.add_app"), "", true, |s, tx| {
                    s.edit("app").replace_text("");
                    s.draft = json!({"mode":"paste_ctrl_shift_v"});
                    s.show(Dialog::AddApp, tx)
                }),
                button(
                    s,
                    "rule-remove",
                    &t("win.remove"),
                    "",
                    chosen.is_some(),
                    |s, _| {
                        let app = s.selected("rules").to_owned();
                        set_rule(s, &app, None);
                    },
                ),
                gap(),
                line(
                    t("win.paste_with"),
                    if chosen.is_some() {
                        theme().ink
                    } else {
                        theme().off
                    },
                ),
                row().w(220.0).child(combo(
                    s,
                    "rule-mode",
                    &t("win.paste_with"),
                    &mode,
                    paste_modes(),
                    chosen.is_some(),
                    |s, mode, _| {
                        let app = s.selected("rules").to_owned();
                        set_rule(s, &app, Some(mode));
                    },
                )),
            ]),
        ],
    )
}

fn cleanup_page(s: &App) -> El {
    let on = s.flag("cleanup.enabled");
    let saved = s.state["cleanup_key_saved"] == true;
    let shot = s.flag("cleanup.screenshot.enabled");
    let excluded = lines(s.get("cleanup.screenshot.excluded_apps"));
    let mut picture = vec![
        toggle(s, "cleanup.screenshot.enabled", "win.screenshot", true),
        named(
            "win.capture",
            shot,
            pick(
                s,
                "cleanup.screenshot.scope",
                "win.capture",
                &[
                    ("active_window", "win.active_window"),
                    ("full_screen", "win.full_screen"),
                ],
                shot,
            ),
        ),
    ];
    if shot {
        picture.push(note(t("win.never_capture")));
        picture.push(
            area(
                s,
                "cleanup.screenshot.excluded_apps",
                &t("win.never_capture"),
                &excluded,
                false,
                |s, text, _| s.set("cleanup.screenshot.excluded_apps", split(&text)),
            )
            .h(74.0),
        );
    }
    flow(
        s,
        [
            section(
                s,
                "win.cleanup",
                "cleanup",
                [
                    note(t("win.cleanup_help")),
                    check(
                        "cleanup.enabled",
                        &t("win.cleanup_on"),
                        on,
                        true,
                        |s, on, tx| {
                            if on && s.str("cleanup.model").trim().is_empty() {
                                s.fail(t("win.cleanup_needs_model"));
                                return tx.focus("cleanup.model", true);
                            }
                            s.set("cleanup.enabled", json!(on))
                        },
                    ),
                    named(
                        "win.address",
                        true,
                        field(
                            s,
                            "cleanup.base_url",
                            &t("win.address"),
                            s.str("cleanup.base_url"),
                            true,
                            |s, value, _| s.set("cleanup.base_url", json!(value.trim())),
                        ),
                    ),
                    named(
                        "win.api_key",
                        true,
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(6.0)
                            .child(secret(s, "cleanup-key", &t("win.api_key"), saved))
                            .child(button(
                                s,
                                "cleanup-key-save",
                                &t("win.save_key"),
                                "",
                                s.typed_secret("cleanup-key").is_some(),
                                |s, _| {
                                    let key = s.take_secret("cleanup-key");
                                    s.act(
                                        "cleanup-key",
                                        "cleanup-action",
                                        json!({"action":"save_api_key","secret":key}),
                                        |s, _, _| {
                                            s.state["cleanup_key_saved"] = json!(true);
                                        },
                                    );
                                },
                            ))
                            .child(button(
                                s,
                                "cleanup-key-remove",
                                &t("win.remove"),
                                "",
                                saved,
                                |s, _| {
                                    s.act(
                                        "cleanup-key",
                                        "cleanup-action",
                                        json!({"action":"delete_api_key"}),
                                        |s, _, _| {
                                            s.state["cleanup_key_saved"] = json!(false);
                                        },
                                    );
                                },
                            )),
                    ),
                    named(
                        "win.model",
                        true,
                        models::online_model(
                            s,
                            "cleanup",
                            "cleanup.model",
                            s.str("cleanup.model"),
                            |s, value, _| s.set("cleanup.model", json!(value.trim())),
                        ),
                    ),
                    note(t("win.instructions")),
                    area(
                        s,
                        "cleanup.prompt",
                        &t("win.instructions"),
                        s.str("cleanup.prompt"),
                        false,
                        |s, value, _| s.set("cleanup.prompt", json!(value)),
                    )
                    .h(74.0),
                ],
            ),
            section(s, "win.picture", "screen", picture),
            section(
                s,
                "win.try_it",
                "",
                [
                    row()
                        .w_full()
                        .gap(6.0)
                        .child(field(
                            s,
                            "sample",
                            &t("win.sample"),
                            &s.sample,
                            true,
                            |s, value, _| s.sample = value,
                        ))
                        .child(button(
                            s,
                            "cleanup-test",
                            &t("win.clean_up"),
                            "star16",
                            !s.is("cleanup-test"),
                            |s, _| {
                                let sample = s.typed("sample");
                                s.act(
                                    "cleanup-test",
                                    "cleanup-action",
                                    json!({"action":"test","transcript":sample}),
                                    |s, answer, _| {
                                        s.cleaned = answer["result"]["text"]
                                            .as_str()
                                            .unwrap_or_default()
                                            .to_owned();
                                    },
                                );
                            },
                        )),
                    note(if s.cleaned.is_empty() && !on {
                        t("win.cleanup_failure")
                    } else {
                        s.cleaned.clone()
                    }),
                ],
            ),
        ],
    )
}
fn lines(list: &Value) -> String {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}
fn split(text: &str) -> Value {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .into()
}

// Reading

fn read_page(s: &App) -> El {
    let mut devices = vec![choice(Value::Null, t("win.system_default"))];
    for device in s.outputs.as_array().into_iter().flatten() {
        match device {
            Value::String(name) => devices.push(choice(name.as_str(), name.as_str())),
            device => devices.push(choice(
                device["id"].clone(),
                device["name"].as_str().unwrap_or_default(),
            )),
        }
    }
    let speed = s
        .get("reading.speech.selection.single.speed_percent")
        .as_f64()
        .unwrap_or(100.0);
    flow(
        s,
        [
            section(
                s,
                "win.do_now",
                "book",
                [
                    note(t("win.read_help")),
                    bar([
                        command(
                            s,
                            "read-screen",
                            "win.read_screen",
                            "screen16",
                            true,
                            "reader-action",
                            "read_region",
                        ),
                        command(
                            s,
                            "copy-screen",
                            "win.copy_screen",
                            "copy16",
                            true,
                            "reader-action",
                            "copy_region",
                        ),
                        command(
                            s,
                            "along",
                            "win.start_along",
                            "play16",
                            true,
                            "reader-action",
                            "read_along",
                        ),
                    ]),
                    bar([
                        command(s, "pause", "win.pause", "", true, "reader-action", "pause"),
                        command(
                            s,
                            "resume",
                            "win.resume",
                            "",
                            true,
                            "reader-action",
                            "resume",
                        ),
                        command(
                            s,
                            "stop",
                            "win.stop",
                            "stop16",
                            true,
                            "reader-action",
                            "stop",
                        ),
                    ]),
                ],
            ),
            half(
                ["win.voices", "win.image_model"],
                models::link(s, "tts"),
                models::link(s, "ocr"),
            ),
            section(
                s,
                "win.playback",
                "speaker",
                [
                    named(
                        "win.output_device",
                        true,
                        combo(
                            s,
                            "reading.playback.output_device",
                            &t("win.output_device"),
                            s.get("reading.playback.output_device"),
                            devices,
                            true,
                            |s, value, _| s.set("reading.playback.output_device", value),
                        ),
                    ),
                    named(
                        "win.reading_speed",
                        true,
                        slider(
                            s,
                            "speed",
                            &t("win.reading_speed"),
                            speed,
                            range(50.0, 200.0, 5.0),
                            "%",
                            true,
                            |s, value, _| every_voice(s, "speed_percent", number(value)),
                        ),
                    ),
                ],
            ),
        ],
    )
}
/// Sets one thing for the general voice and every language's own voice.
fn every_voice(s: &mut App, key: &str, value: Value) {
    let changes = s.voice_paths(key).into_iter();
    s.set_all(changes.map(|path| (path, value.clone())).collect());
}

fn along_page(s: &App) -> El {
    let click = s.str("reading.read_along.action") == "click";
    let keys = match s.get("reading.read_along.sequence.events").as_array() {
        Some(events) => key_names(events),
        None => s.str("reading.read_along.advance_key").to_owned(),
    };
    let turning = [
        named(
            "win.turn_with",
            true,
            pick(
                s,
                "reading.read_along.action",
                "win.turn_with",
                &[("key", "win.turn_keys"), ("click", "win.turn_click")],
                true,
            ),
        ),
        named(
            "win.turn_recorded",
            !click,
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    row()
                        .h(24.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .px(7.0)
                        .items_center()
                        .child(bevel(Edge::Sunken, theme().face))
                        .child(line(keys, if click { theme().off } else { theme().ink })),
                )
                .child(button(
                    s,
                    "keys-record",
                    &t("win.record"),
                    "rec16",
                    !click,
                    |s, tx| s.show(Dialog::PageKeys { events: Vec::new() }, tx),
                )),
        ),
        toggle(
            s,
            "reading.read_along.background_advance",
            "win.background",
            true,
        ),
        toggle(s, "reading.read_along.prefetch", "win.prefetch", true),
    ];
    flow(
        s,
        [
            note(t("win.along_help")),
            section(s, "win.turning", "book", turning),
            section(
                s,
                "win.timing",
                "hourglass",
                [
                    dial(
                        s,
                        "reading.read_along.delay_ms",
                        "win.wait_after",
                        range(0.0, 10000.0, 50.0),
                        "win.ms",
                        true,
                    ),
                    dial(
                        s,
                        "reading.read_along.retry_count",
                        "win.retries",
                        range(0.0, 5.0, 1.0),
                        "",
                        true,
                    ),
                ],
            ),
        ],
    )
}
/// "ControlLeft + KeyA" as people know it: "Ctrl + A".
fn key_names(events: &[Value]) -> String {
    let mut names = Vec::new();
    for event in events.iter().filter(|event| event["down"] == true) {
        let key = event["key"].as_str().unwrap_or_default();
        let key = key
            .strip_prefix("Key")
            .or_else(|| key.strip_prefix("Digit"))
            .or_else(|| key.strip_prefix("Arrow"))
            .unwrap_or(key);
        let key = key
            .strip_suffix("Left")
            .or_else(|| key.strip_suffix("Right"))
            .filter(|key| !key.is_empty())
            .unwrap_or(key);
        names.push(if key == "Control" { "Ctrl" } else { key }.to_owned());
    }
    names.join(" + ")
}

const COPY_KEYS: [(&str, &str); 3] = [
    ("ctrl_insert", "Ctrl+Insert"),
    ("ctrl_c", "Ctrl+C"),
    ("ctrl_shift_c", "Ctrl+Shift+C"),
];
fn selection_page(s: &App) -> El {
    let overrides = s
        .get("reading.selection_copy_overrides")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let rows = overrides
        .iter()
        .map(|one| {
            let app = one["app_id"].as_str().unwrap_or_default();
            let keys = COPY_KEYS
                .iter()
                .find(|keys| one["shortcut"] == keys.0)
                .map_or_else(|| t("win.automatic"), |keys| keys.1.to_owned());
            crate::kit::Row {
                art: "app16",
                ..entry(app, vec![app.to_owned(), keys])
            }
        })
        .collect();
    let chosen = overrides
        .iter()
        .any(|one| one["app_id"] == s.selected("copies"));
    fill(
        s,
        440.0,
        [
            section(
                s,
                "win.selected_text",
                "clip",
                [
                    note(t("win.copy_help")),
                    named(
                        "win.copy_shortcut",
                        true,
                        pick(
                            s,
                            "reading.selection_copy.shortcut",
                            "win.copy_shortcut",
                            &COPY_KEYS,
                            true,
                        ),
                    ),
                    pair(
                        toggle(
                            s,
                            "reading.selection_copy.allow_clipboard_copy",
                            "win.allow_clipboard",
                            true,
                        ),
                        toggle(
                            s,
                            "reading.selection_copy.show_clipboard_notice",
                            "win.clipboard_notice",
                            s.flag("reading.selection_copy.allow_clipboard_copy"),
                        ),
                    ),
                ],
            ),
            line(t("win.other_apps"), theme().ink).shrink_by(0.0),
            table(
                s,
                "copies",
                vec![
                    column(t("win.app"), 0.0),
                    column(t("win.copy_shortcut"), 220.0),
                ],
                rows,
                &t("win.no_apps"),
                |_, _| {},
            ),
            bar([
                button(s, "copy-add", &t("win.add_app"), "", true, |s, tx| {
                    s.edit("app").replace_text("");
                    s.draft = json!({"mode":"ctrl_c"});
                    s.show(Dialog::AddOverride, tx)
                }),
                button(s, "copy-remove", &t("win.remove"), "", chosen, |s, _| {
                    let app = s.selected("copies").to_owned();
                    let mut all = s
                        .get("reading.selection_copy_overrides")
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    all.retain(|one| one["app_id"] != *app);
                    s.set("reading.selection_copy_overrides", Value::Array(all));
                }),
            ]),
        ],
    )
}

fn speech_page(s: &App) -> El {
    let voice = |key: &str, other: bool| {
        s.get(&format!("reading.speech.selection.single.{key}"))
            .as_bool()
            .unwrap_or(other)
    };
    let clean = voice("clean_text", true);
    let words = lines(s.get("reading.speech.excluded_words"));
    fill(
        s,
        440.0,
        [
            section(
                s,
                "win.how_it_speaks",
                "speaker",
                [
                    check(
                        "clean",
                        &t("win.clean_speech"),
                        clean,
                        true,
                        |s, value, _| every_voice(s, "clean_text", json!(value)),
                    ),
                    check(
                        "currency",
                        &t("win.currency"),
                        voice("currency_words", true),
                        clean,
                        |s, value, _| every_voice(s, "currency_words", json!(value)),
                    ),
                    toggle(
                        s,
                        "reading.privacy.read_private_copies",
                        "win.private_copies",
                        true,
                    ),
                ],
            ),
            section(
                s,
                "win.skip_words",
                "cleanup",
                [
                    note(t("win.skip_help")),
                    area(
                        s,
                        "skip",
                        &t("win.skip_words"),
                        &words,
                        false,
                        |s, text, _| s.set("reading.speech.excluded_words", split(&text)),
                    )
                    .grow(1.0),
                ],
            )
            .grow(1.0),
        ],
    )
}

// System

fn engine_page(s: &App) -> El {
    let on = s.flag("speech.watchdog.enabled");
    // The same limits the dictation service uses for a 10-second recording.
    let share = s.num("speech.watchdog.patience_percent") / 100.0;
    let limit = |floor: f64, per_second: f64| {
        let seconds = (floor.max(10.0 * per_second) * share).round() as u64;
        if seconds < 60 {
            with("win.seconds", &[("n", &seconds.to_string())])
        } else {
            with(
                "win.minutes",
                &[
                    ("m", &(seconds / 60).to_string()),
                    ("s", &(seconds % 60).to_string()),
                ],
            )
        }
    };
    let long = [("chunked", "win.in_pieces"), ("one_shot", "win.at_once")];
    flow(
        s,
        [
            section(
                s,
                "win.stuck",
                "shield",
                [
                    toggle(s, "speech.watchdog.enabled", "win.watchdog", true),
                    dial(
                        s,
                        "speech.watchdog.patience_percent",
                        "win.patience",
                        range(50.0, 500.0, 10.0),
                        "%",
                        on,
                    ),
                    faint(with(
                        "watchdog.example",
                        &[("gpu", &limit(45.0, 10.0)), ("cpu", &limit(120.0, 20.0))],
                    )),
                ],
            ),
            section(
                s,
                "win.idle",
                "hourglass",
                [
                    dial(
                        s,
                        "speech.idle_worker_timeout_secs",
                        "win.dictation",
                        range(1.0, 3600.0, 1.0),
                        "win.sec",
                        true,
                    ),
                    dial(
                        s,
                        "reading.playback.keep_warm_seconds",
                        "win.read_aloud",
                        range(0.0, 3600.0, 1.0),
                        "win.sec",
                        true,
                    ),
                    dial(
                        s,
                        "reading.ocr.idle_timeout_secs",
                        "win.image_text",
                        range(0.0, 3600.0, 1.0),
                        "win.sec",
                        true,
                    ),
                    bar([command(
                        s,
                        "unload",
                        "win.unload_all",
                        "",
                        true,
                        "platform-action",
                        "unload_models",
                    )]),
                ],
            ),
            section(
                s,
                "win.long",
                "log",
                [
                    named(
                        "win.dictation",
                        true,
                        pick(s, "speech.processing_mode", "win.dictation", &long, true),
                    ),
                    named(
                        "win.read_aloud",
                        true,
                        pick(
                            s,
                            "reading.speech.processing_mode",
                            "win.read_aloud",
                            &long,
                            true,
                        ),
                    ),
                ],
            ),
        ],
    )
}

fn api_page(s: &App) -> El {
    let known = s.token.clone();
    let token = row()
        .h(24.0)
        .grow(1.0)
        .min_w(0.0)
        .px(7.0)
        .items_center()
        .child(bevel(Edge::Sunken, theme().field))
        .child(line(
            known
                .clone()
                .unwrap_or_else(|| "••••••••••••••••••••••••".into()),
            theme().ink,
        ));
    let log = [
        named(
            "win.log_detail",
            true,
            pick(
                s,
                "diagnostics.log_level",
                "win.log_detail",
                &[
                    ("minimal", "win.log_minimal"),
                    ("normal", "win.log_normal"),
                    ("debug", "win.log_debug"),
                    ("extreme", "win.log_extreme"),
                ],
                true,
            ),
        ),
        toggle(
            s,
            "diagnostics.log_transcripts",
            "win.log_transcripts",
            true,
        ),
        toggle(
            s,
            "diagnostics.clipboard_buffer_notices",
            "win.buffer_notices",
            true,
        ),
    ];
    flow(
        s,
        [
            section(
                s,
                "win.api",
                "network",
                [
                    toggle(s, "reading.server.enabled", "win.server", true),
                    named(
                        "win.address",
                        true,
                        field(
                            s,
                            "reading.server.listen",
                            &t("win.address"),
                            s.str("reading.server.listen"),
                            true,
                            |s, value, _| s.set("reading.server.listen", json!(value.trim())),
                        ),
                    ),
                    toggle(s, "reading.server.allow_remote", "win.remote_access", true),
                    named(
                        "win.token",
                        true,
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(6.0)
                            .child(token)
                            .child(match known {
                                Some(token) => button(
                                    s,
                                    "token-copy",
                                    &t("win.copy"),
                                    "copy16",
                                    true,
                                    move |s, tx| {
                                        tx.copy(token.clone());
                                        s.say(t("reader.copied"));
                                    },
                                ),
                                None => button(
                                    s,
                                    "token",
                                    &t("win.show_token"),
                                    "",
                                    !s.is("token"),
                                    |s, _| {
                                        s.act(
                                            "token",
                                            "reader-server-key",
                                            Value::Null,
                                            |s, answer, _| {
                                                s.token =
                                                    answer["token"].as_str().map(str::to_owned)
                                            },
                                        );
                                    },
                                ),
                            }),
                    ),
                    bar([
                        command(
                            s,
                            "server-start",
                            "win.start_server",
                            "play16",
                            s.flag("reading.server.enabled"),
                            "reader-action",
                            "server_start",
                        ),
                        command(
                            s,
                            "server-stop",
                            "win.stop_server",
                            "stop16",
                            true,
                            "reader-action",
                            "server_stop",
                        ),
                    ]),
                ],
            ),
            section(s, "win.log", "log", log),
            section(
                s,
                "win.trouble",
                "log",
                [
                    note(t("win.trouble_help")),
                    faint(s.state["phone"]["gpu_error"].as_str().unwrap_or_default())
                        .hidden(!s.state["phone"]["gpu_error"].is_string()),
                    bar([
                        command(
                            s,
                            "copy-log",
                            "win.copy_log",
                            "copy16",
                            true,
                            "platform-action",
                            "copy_log",
                        ),
                        command(
                            s,
                            "share-log",
                            "win.share_log",
                            "",
                            true,
                            "platform-action",
                            "share_log",
                        ),
                    ]),
                ],
            ),
            section(
                s,
                "win.file",
                "computer",
                [
                    note(t("win.file_help")),
                    bar([
                        command(
                            s,
                            "open-config",
                            "win.open_settings_file",
                            "",
                            true,
                            "platform-action",
                            "open_config",
                        ),
                        command(
                            s,
                            "export",
                            "win.move_file",
                            "disk16",
                            true,
                            "platform-action",
                            "export_config",
                        ),
                        button(s, "import", &t("win.import"), "folder16", true, |s, _| {
                            s.act(
                                "import",
                                "platform-action",
                                json!({"action":"import_config"}),
                                |s, _, _| s.load(),
                            )
                        })
                        .hidden(!shown("win.move_file")),
                        command(
                            s,
                            "open-folder",
                            "win.open_folder",
                            "folder16",
                            true,
                            "platform-action",
                            "open_config_folder",
                        ),
                        gap(),
                        button(
                            s,
                            "factory-reset",
                            &t("win.factory_reset"),
                            "",
                            true,
                            |s, tx| {
                                let dialog = Dialog::Confirm {
                                    title: t("win.factory_reset"),
                                    body: t("system.factory_reset_confirm"),
                                    yes: t("win.factory_reset_yes"),
                                    act: Act::FactoryReset,
                                };
                                s.show(dialog, tx)
                            },
                        ),
                    ]),
                ],
            ),
        ],
    )
}

// Dialogs

fn cancel(s: &App) -> El {
    button(s, "dialog:cancel", &t("win.cancel"), "", true, |s, tx| {
        s.close_dialog(tx)
    })
}
pub fn dialog(s: &App) -> Option<El> {
    Some(match s.dialog.as_ref()? {
        Dialog::Welcome => models::welcome(s),
        Dialog::Assign { feature, language } => {
            models::assign_dialog(s, feature, language.as_deref())
        }
        Dialog::AddLanguage { feature } => models::add_language(s, feature),
        Dialog::Engines { feature } => models::engines(s, feature),
        Dialog::AddApp => add_app(s, "win.paste_with", paste_modes(), |s, app, mode| {
            set_rule(s, &app, Some(mode))
        }),
        Dialog::AddOverride => add_app(
            s,
            "win.copy_shortcut",
            options(&COPY_KEYS),
            |s, app, keys| {
                let mut all = s
                    .get("reading.selection_copy_overrides")
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                all.retain(|one| {
                    !one["app_id"]
                        .as_str()
                        .unwrap_or_default()
                        .eq_ignore_ascii_case(&app)
                });
                all.push(json!({"app_id":app,"shortcut":keys}));
                s.set("reading.selection_copy_overrides", Value::Array(all));
            },
        ),
        Dialog::Shortcut {
            path,
            waiting,
            problem,
        } => shortcut_dialog(s, path, *waiting, problem),
        Dialog::PageKeys { events } => page_keys(s, events),
        Dialog::Cycle => cycle(s),
        Dialog::Confirm {
            title,
            body,
            yes,
            act,
        } => {
            let act = *act;
            crate::kit::dialog(
                s,
                title,
                [row()
                    .w_full()
                    .gap(14.0)
                    .child(icon("info", 32.0))
                    .child(note(body.clone()).grow(1.0).w(0.0))],
                [
                    button(
                        s,
                        "dialog:yes",
                        yes,
                        "",
                        !s.is("confirm"),
                        move |s, _| match act {
                            Act::Exit => s.act(
                                "confirm",
                                "platform-action",
                                json!({"action":"exit_app"}),
                                |s, _, tx| {
                                    s.leave();
                                    tx.close_window();
                                },
                            ),
                            Act::FactoryReset => s.act(
                                "confirm",
                                "factory-reset",
                                json!({"confirm":true}),
                                |s, _, _| {
                                    s.load();
                                    s.refresh();
                                    s.dialog = Some(Dialog::Welcome);
                                },
                            ),
                        },
                    ),
                    cancel(s),
                ],
            )
        }
    })
}

fn add_app(s: &App, how: &str, modes: Vec<Choice>, save: fn(&mut App, String, Value)) -> El {
    let app = s.typed("app");
    let ready = !app.trim().is_empty() && app.chars().count() <= 160;
    crate::kit::dialog(
        s,
        &t("win.add_app_title"),
        [
            note(t("win.app_help")),
            named(
                "win.app",
                true,
                live_field(s, "app", &t("win.app_example"), |_, _, _| {}),
            ),
            bar([button(
                s,
                "find-app",
                &t(if s.is("find-app") {
                    "win.switch_now"
                } else {
                    "win.find_app"
                }),
                "screen16",
                !s.is("find-app"),
                |s, _| {
                    s.act(
                        "find-app",
                        "platform-action",
                        json!({"action":"focused_app"}),
                        |s, answer, _| {
                            s.edit("app")
                                .replace_text(answer["app_id"].as_str().unwrap_or_default());
                        },
                    );
                },
            )]),
            labeled(
                &t(how),
                true,
                combo(
                    s,
                    "app-mode",
                    &t(how),
                    &s.draft["mode"],
                    modes,
                    true,
                    |s, mode, _| s.draft["mode"] = mode,
                ),
            ),
        ],
        [
            button(s, "dialog:ok", &t("win.ok"), "", ready, move |s, tx| {
                let app = s.typed("app").trim().to_owned();
                let mode = s.draft["mode"].clone();
                s.select(
                    if s.dialog == Some(Dialog::AddApp) {
                        "rules"
                    } else {
                        "copies"
                    },
                    app.clone(),
                );
                save(s, app, mode);
                s.close_dialog(tx);
            }),
            cancel(s),
        ],
    )
}

fn shortcut_dialog(s: &App, path: &str, waiting: bool, problem: &str) -> El {
    let name = SHORTCUTS
        .iter()
        .find(|shortcut| shortcut.1 == path)
        .map(|shortcut| t(shortcut.0))
        .unwrap_or_default();
    let mut body = Vec::new();
    if waiting {
        body.push(
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .child(icon("keys", 32.0))
                .child(note(t("win.press_shortcut")).grow(1.0).w(0.0)),
        );
    } else if !can_record_keys() {
        body.push(note(t("win.type_shortcut")));
        body.push(
            row()
                .w_full()
                .child(live_field(s, "shortcut", "Ctrl+Alt+R", |_, _, _| {})),
        );
    }
    if !problem.is_empty() {
        body.push(note(problem));
    }
    let own = path.to_owned();
    let go = if can_record_keys() {
        button(
            s,
            "dialog:again",
            &t("win.try_again"),
            "",
            !waiting,
            move |s, _| {
                s.dialog = Some(Dialog::Shortcut {
                    path: own.clone(),
                    waiting: true,
                    problem: String::new(),
                });
                listen_for_shortcut(s, own.clone());
            },
        )
    } else {
        button(s, "dialog:ok", &t("win.ok"), "", true, move |s, tx| {
            let keys = s.typed("shortcut");
            match assign_shortcut(s, &own, &keys) {
                Ok(()) => s.close_dialog(tx),
                Err(problem) => {
                    s.dialog = Some(Dialog::Shortcut {
                        path: own.clone(),
                        waiting: false,
                        problem,
                    })
                }
            }
        })
    };
    crate::kit::dialog(s, &name, body, [go, cancel(s)])
}

/// Everything someone presses to turn the page, with its timing.
fn page_keys(s: &App, events: &[Value]) -> El {
    let held = |events: &[Value]| {
        let mut down = std::collections::BTreeSet::new();
        for event in events {
            let key = event["key"].as_str().unwrap_or_default().to_owned();
            if event["down"] == true {
                down.insert(key);
            } else {
                down.remove(&key);
            }
        }
        down
    };
    let done = !events.is_empty() && held(events).is_empty();
    let shown = if events.is_empty() {
        "…".to_owned()
    } else {
        key_names(events)
    };
    let well = row()
        .key("page-keys")
        .w_full()
        .h(48.0)
        .center()
        .child(bevel(Edge::Sunken, theme().field))
        .child(line(shown, theme().ink))
        .focusable(true)
        .autofocus()
        .label(t("win.press_page_keys"))
        .on_physical_input(move |s: &mut App, input, _: &mut Tx| {
            let rune::PhysicalInput::Key { key, pressed, repeat, .. } = input else { return false };
            let name = format!("{key:?}");
            if name == "Escape" {
                return false;
            }
            let Some(Dialog::PageKeys { events }) = &mut s.dialog else { return false };
            if *repeat || held(events).contains(&name) == *pressed || !known_key(&name) {
                return true;
            }
            let now = std::time::Instant::now();
            thread_local! { static FIRST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) }; }
            if events.is_empty() {
                FIRST.with(|first| first.set(Some(now)));
            }
            let at = FIRST.with(|first| first.get()).map_or(0, |first| now.duration_since(first).as_millis() as u64);
            // Room is kept to release whatever is still held.
            if at <= 30_000 && (events.len() < 100 || !*pressed) {
                events.push(json!({"key":name,"down":pressed,"at_ms":at}));
            }
            true
        });
    crate::kit::dialog(
        s,
        &t("win.turn_recorded"),
        [note(t("win.press_page_keys")), well],
        [
            button(s, "dialog:ok", &t("win.ok"), "", done, |s, tx| {
                if let Some(Dialog::PageKeys { events }) = &s.dialog {
                    let sequence = json!({ "events": events });
                    s.set("reading.read_along.sequence", sequence);
                }
                s.close_dialog(tx);
            }),
            button(
                s,
                "dialog:clear",
                &t("win.clear"),
                "",
                !events.is_empty(),
                |s, tx| {
                    s.dialog = Some(Dialog::PageKeys { events: Vec::new() });
                    tx.focus("page-keys", false);
                },
            ),
            cancel(s),
        ],
    )
}
fn known_key(name: &str) -> bool {
    const OTHERS: &str = " Minus Equal Backspace Tab BracketLeft BracketRight Enter ControlLeft ControlRight Semicolon Quote Backquote ShiftLeft ShiftRight Backslash Comma Period Slash AltLeft AltRight Space CapsLock NumLock ScrollLock IntlBackslash NumpadMultiply NumpadSubtract NumpadAdd NumpadDecimal NumpadEnter NumpadDivide PrintScreen Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete MetaLeft MetaRight ContextMenu ";
    let numbered = |start: &str, max: u8| {
        name.strip_prefix(start)
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| n <= max)
    };
    (name.starts_with("Key") && name.len() == 4)
        || numbered("Digit", 9)
        || numbered("Numpad", 9)
        || (numbered("F", 12) && name != "F0")
        || OTHERS.contains(&format!(" {name} "))
}

fn cycle(s: &App) -> El {
    let enabled: Vec<Value> = s
        .get("output.enabled_delivery_modes")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let boxes = MODES.iter().map(|&(mode, name)| {
        let on = enabled.contains(&json!(mode));
        // One way has to stay.
        check(
            &format!("cycle:{mode}"),
            &t(name),
            on,
            !(on && enabled.len() == 1),
            move |s, value, _| {
                let now = s
                    .get("output.enabled_delivery_modes")
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let next: Vec<&str> = MODES
                    .iter()
                    .map(|mode| mode.0)
                    .filter(|one| {
                        if *one == mode {
                            value
                        } else {
                            now.contains(&json!(one))
                        }
                    })
                    .collect();
                s.set("output.enabled_delivery_modes", json!(next));
            },
        )
    });
    let mut body = vec![note(t("win.cycle_help"))];
    body.extend(boxes);
    crate::kit::dialog(
        s,
        &t("win.cycle_title"),
        body,
        [button(s, "dialog:ok", &t("win.ok"), "", true, |s, tx| {
            s.close_dialog(tx)
        })],
    )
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
mod tests {
    use super::*;
    #[test]
    fn typing_speed_survives_the_slider() {
        for percent_now in 0..=99 {
            assert_eq!(
                percent(words_per_minute(f64::from(percent_now)) as f64),
                f64::from(percent_now)
            );
        }
    }
    /// Every button can be chosen, and the usual ones are among them.
    #[test]
    fn the_top_row_offers_every_button() {
        use smalltalkai::config::TopButton;
        for (name, _) in TOP_BUTTONS {
            serde_json::from_value::<TopButton>(json!(name)).unwrap();
        }
        for usual in TopButton::USUAL {
            let name = json!(usual);
            assert!(TOP_BUTTONS.iter().any(|button| name == button.0));
        }
    }
    #[test]
    fn buttons_are_added_removed_and_moved() {
        let list = || ["emoji", "talk", "tab"].map(str::to_owned).to_vec();
        assert_eq!(put_button(list(), "talk", false), ["emoji", "tab"]);
        assert_eq!(
            put_button(list(), "undo", true),
            ["emoji", "talk", "tab", "undo"]
        );
        assert_eq!(move_button(list(), "talk", false), ["talk", "emoji", "tab"]);
        assert_eq!(move_button(list(), "talk", true), ["emoji", "tab", "talk"]);
        assert_eq!(move_button(list(), "emoji", false), list());
        assert_eq!(move_button(list(), "tab", true), list());
    }
    #[test]
    fn search_finds_settings_in_both_languages() {
        assert!(search("key")
            .iter()
            .any(|found| (found.0, found.1) == (1, 2)));
        words::set_arabic(true);
        assert!(search("مفتاح")
            .iter()
            .any(|found| (found.0, found.1) == (1, 2)));
        assert!(!search("key").is_empty());
        words::set_arabic(false);
    }
    #[test]
    fn every_setting_a_page_names_exists() {
        let config = serde_json::to_value(smalltalkai::config::AppConfig::default()).unwrap();
        for page in &PAGES {
            let areas = AREAS.iter().flat_map(|area| area.1);
            for key in page.tabs.iter().flat_map(|tab| tab.2).chain(areas) {
                // A list that is empty by default is left out of the file.
                let known = key.starts_with("android.")
                    || key.starts_with("voice.")
                    || !crate::state::at(&config, key).is_null()
                    || [
                        "speech.single_model_filename",
                        "speech.remote_languages",
                        "reading.playback.output_device",
                        "subtitles.model",
                        "subtitles.runtime",
                        "subtitles.graphics_card",
                        "subtitles.app",
                        "reading.read_along.sequence",
                        "reading.read_along.advance_key",
                    ]
                    .contains(key);
                assert!(known, "{key}");
            }
        }
        for (_, path, _) in SHORTCUTS {
            assert!(crate::state::at(&config, path).is_string(), "{path}");
        }
    }
    #[test]
    fn recorded_keys_read_like_a_shortcut() {
        let event = |key: &str, down: bool| json!({"key":key,"down":down,"at_ms":0});
        assert_eq!(
            key_names(&[
                event("ControlLeft", true),
                event("KeyA", true),
                event("KeyA", false),
                event("ControlLeft", false)
            ]),
            "Ctrl + A"
        );
        assert_eq!(key_names(&[event("ArrowRight", true)]), "Right");
        assert!(
            known_key("Digit1")
                && known_key("F12")
                && !known_key("F13")
                && !known_key("BrowserBack")
        );
    }
}
