//! Every page, tab and dialog except the model lists.
use crate::key_icons::KEY_ICONS;
use crate::kit::*;
#[cfg(not(target_os = "android"))]
use crate::media;
use crate::models;
use crate::platform::{phone, shown};
#[cfg(not(target_os = "android"))]
use crate::state::Opening;
use crate::state::{Act, App, Dialog};
use crate::still::{col, el, row};
use crate::subtitles;
use crate::vr;
use crate::words::matches;
use crate::words::{self, t, with};
use rune::{El, Shape, Tx};
use serde_json::{json, Value};
use smalltalkai::transcript::Format;
use std::sync::atomic::Ordering;

mod areas;
mod dialogs;
mod general;
mod keyboard;
mod live;
mod reading;
mod shortcuts;
mod system;
mod talk;
mod voice;

pub use areas::{reset_keys, search, Found};
pub use dialogs::dialog;
pub use general::{sample_transcript, speak};

pub(crate) use areas::area_key;
use areas::AREAS;
#[cfg(test)]
use dialogs::*;
use general::*;
pub(crate) use keyboard::*;
use live::*;
use reading::*;
pub(crate) use shortcuts::*;
use system::*;
use talk::*;
use voice::*;

type Draw = fn(&App) -> El;
pub struct Page {
    pub name: &'static str,
    pub art: &'static str,
    pub hint: &'static str,
    /// Name, contents, and the groups in it.
    pub tabs: &'static [(&'static str, Draw, &'static [&'static str])],
}
pub const PAGES: [Page; 6] = [
    Page {
        name: "win.general",
        art: "general",
        hint: "win.general_hint",
        tabs: &[
            ("win.text_and_files", text_page, &["win.text_and_files"]),
            (
                "win.shortcuts",
                shortcuts_page,
                &["win.shortcuts", "win.how"],
            ),
            (
                "win.keyboard",
                keyboard_page,
                &[
                    "win.typing",
                    "win.typing_look",
                    "win.top_bar",
                    "win.voice_only",
                    "win.more_typing",
                    "win.more_keys",
                    "win.typing_learn",
                    "win.keyboard_languages",
                ],
            ),
            ("win.floating", floating_page, &["win.floating"]),
            (
                "win.look",
                look_page,
                &["win.theme", "win.language", "win.starting"],
            ),
            (
                "win.vr",
                vr::page,
                &[
                    "win.vr_start",
                    "win.vr_keyboard",
                    "win.vr_bar",
                    "win.vr_subtitles",
                ],
            ),
        ],
    },
    Page {
        name: "win.voice_to_text",
        art: "mic",
        hint: "win.voice_to_text_hint",
        tabs: &[
            (
                "win.dictation",
                dictation_page,
                &[
                    "win.talking",
                    "win.microphone",
                    "win.delivery",
                    "win.typing_speed",
                    "win.paste_rules",
                    "win.text",
                    "win.cleanup",
                    "win.picture",
                ],
            ),
            (
                "win.subtitles",
                subtitles::page,
                &[
                    "win.subtitles",
                    "win.subs_lock",
                    "win.subs_listen",
                    "win.look",
                    "win.subs_place",
                ],
            ),
        ],
    },
    Page {
        name: "win.text_to_voice",
        art: "speaker",
        hint: "win.text_to_voice_hint",
        tabs: &[
            (
                "win.read_aloud",
                read_page,
                &[
                    "win.playback",
                    "win.how_it_speaks",
                    "win.skip_words",
                    "win.selected_text",
                ],
            ),
            (
                "win.say",
                talk_page,
                &[
                    "win.say",
                    "win.say_sound",
                    "win.sentences",
                    "win.say_how",
                    "win.say_ways",
                    "win.say_guide",
                ],
            ),
            (
                "win.live_talk",
                live_page,
                &[
                    "win.live_talk",
                    "win.live_sound",
                    "win.live_how",
                    "win.own_words",
                    "win.own_look",
                    "win.own_place",
                ],
            ),
        ],
    },
    Page {
        name: "win.screen_to_text",
        art: "screen",
        hint: "win.screen_to_text_hint",
        tabs: &[(
            "win.screen_to_text",
            screen_page,
            &[
                "win.from_screen",
                "win.from_file",
                "win.along",
                "win.turning",
                "win.timing",
            ],
        )],
    },
    Page {
        name: "win.models",
        art: "chip",
        hint: "win.models_hint",
        tabs: &[
            (
                "win.voice_to_text",
                models::voice_to_text,
                &["win.voice_to_text"],
            ),
            (
                "win.text_to_voice",
                models::text_to_voice,
                &["win.text_to_voice"],
            ),
            (
                "win.screen_to_text",
                models::screen_to_text,
                &["win.screen_to_text"],
            ),
        ],
    },
    Page {
        name: "win.system",
        art: "computer",
        hint: "win.system_hint",
        tabs: &[(
            "win.system",
            system_page,
            &[
                "win.stuck",
                "win.idle",
                "win.long",
                "win.api",
                "win.log",
                "win.trouble",
                "win.file",
            ],
        )],
    },
];

/// The page and tab called `name`.
fn place_of(name: &str) -> (usize, usize) {
    let tab = |page: &Page| page.tabs.iter().position(|tab| tab.0 == name);
    let mut pages = PAGES.iter().enumerate();
    pages
        .find_map(|(number, page)| Some((number, tab(page)?)))
        .expect("a tab of this window")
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
        if self.on_tab("win.subtitles") {
            self.refresh_subtitles();
        } else if self.on_tab("win.live_talk") {
            self.refresh_live_talk();
        } else if self.on_tab("win.say") {
            self.refresh_sentences();
        }
    }
    /// Opens the tab called `name`.
    pub fn visit(&mut self, name: &str) {
        let (page, tab) = place_of(name);
        self.go(page, Some(tab));
    }
    pub fn on_tab(&self, name: &str) -> bool {
        PAGES[self.page].tabs[self.tabs[self.page]].0 == name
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
/// A group with its own "Reset", unless this platform does without it.
pub fn section(s: &App, id: &str, art: &str, body: impl IntoIterator<Item = El>) -> El {
    if !shown(id) {
        return nothing();
    }
    let area = AREAS.iter().find(|area| area.id == id);
    // The chosen shortcut is a setting of its own.
    let shortcut = SHORTCUTS
        .iter()
        .filter(|shortcut| id == "win.chosen_action" && shortcut.path == s.selected("keys"))
        .map(|shortcut| shortcut.path);
    let keys = area.map_or(&[][..], |area| area.keys).iter().copied();
    let keys = keys.chain(shortcuts_in(id)).chain(shortcut).collect();
    area_box(s, id, &t(id), art, keys, body)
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
    titled(title, art, reset, body).key(area_key(id))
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
