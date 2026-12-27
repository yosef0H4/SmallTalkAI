//! The Subtitles page: turning them on, what they listen to, and how they look.
use crate::kit::*;
use crate::models;
use crate::pages::{dial, flow, keys_row, pick, section};
use crate::platform::{phone, shown};
use crate::state::App;
use crate::still::{col, el, row};
use crate::words::t;
use rune::{Color, El};
use serde_json::{json, Value};
use smalltalkai::config::{Rgb, SubtitleEdge, SubtitlesConfig};
use smalltalkai::subtitles::RECOMMENDED;

macro_rules! own_paths {
    ($($key:literal)*) => {
        [$((concat!("subtitles.", $key), concat!("live_talk.subtitles.", $key))),*]
    };
}
/// Where the user's own words keep the same settings.
const OWN: [(&str, &str); 12] = own_paths![
    "text_size" "lines" "transparency" "text_color" "edge" "edge_color" "edge_size" "box_color"
    "box_opacity" "x" "y" "width"
];
fn own_path(path: &str) -> &'static str {
    let found = OWN.iter().find(|one| one.0 == path);
    found.expect("a setting of the subtitles").1
}

impl App {
    /// Asks whether subtitles are on, and which apps have sound.
    pub fn refresh_subtitles(&mut self) {
        self.run("subtitles", json!({}), |s, answer, _| {
            // Without the service there is nothing to turn on, which the button then says.
            s.subtitles_are(answer.map_or(json!("off"), |answer| answer["state"].clone()));
        });
        if self.str("subtitles.source") == "app" {
            self.run("sound-apps", json!({}), |s, answer, _| {
                if let Ok(answer) = answer {
                    s.subtitles["apps"] = answer["apps"].clone();
                }
            });
        }
    }
    pub fn refresh_live_talk(&mut self) {
        self.run("live_talk", json!({}), |s, answer, _| {
            s.subtitles["live_talk"] = answer.map_or(json!("off"), |one| one["state"].clone());
        });
    }
    fn subtitles_are(&mut self, state: Value) {
        self.subtitles["state"] = state;
    }
}
fn change(s: &mut App, key: &'static str, body: Value) {
    s.act(key, "subtitles", body, |s, answer, _| {
        s.subtitles_are(answer["state"].clone())
    });
}

pub fn page(s: &App) -> El {
    let state = s.subtitles["state"].as_str().unwrap_or("off");
    let on = state != "off";
    let file = s
        .get("subtitles.model")
        .as_str()
        .unwrap_or(RECOMMENDED)
        .to_owned();
    let ready = models::is_installed(s, &file);
    let source = s.str("subtitles.source").to_owned();
    let what = if !ready {
        "win.subs_need_model"
    } else if on {
        "win.subs_on"
    } else {
        "win.subs_help"
    };
    let parts = [
        section(
            s,
            "win.subtitles",
            "subs",
            [
                note(t(what)),
                bar([button(
                    s,
                    "subtitles",
                    &t(if on {
                        "win.subs_stop"
                    } else {
                        "win.subs_start"
                    }),
                    if on { "stop16" } else { "play16" },
                    (ready || on) && !s.is("subtitles"),
                    move |s, _| change(s, "subtitles", json!({"on":!on})),
                )]),
                keys_row(s, "win.shortcut", "general.subtitles_hotkey"),
            ],
        ),
        section(s, "win.subs_lock", "lock", lock(s)),
        section(s, "win.subs_listen", "speaker", listen(s, &source)),
        models::link(s, "subs"),
    ];
    flow(s, parts.into_iter().chain(look_of(s, false)))
}
fn listen(s: &App, source: &str) -> Vec<El> {
    let ways = [
        (
            "computer",
            if phone() {
                "win.subs_phone"
            } else {
                "win.subs_computer"
            },
        ),
        ("app", "win.subs_app"),
        ("microphone", "win.microphone"),
    ];
    let mut parts = vec![pick(s, "subtitles.source", "win.subs_source", &ways, true)];
    if source == "app" && shown("win.subs_which_app") {
        let saved = s.str("subtitles.app").to_owned();
        let mut apps: Vec<String> = s.subtitles["apps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if !saved.is_empty() && !apps.contains(&saved) {
            apps.insert(0, saved.clone());
        }
        parts.push(faint(t("win.subs_app_help")));
        parts.push(bar([
            row().grow(1.0).min_w(0.0).child(combo(
                s,
                "subtitles.app",
                &t("win.subs_which_app"),
                &json!(saved),
                apps.into_iter()
                    .map(|app| choice(app.clone(), app))
                    .collect(),
                true,
                |s, value, _| s.set("subtitles.app", value),
            )),
            button(
                s,
                "sound-apps",
                &t("win.subs_look_again"),
                "",
                true,
                |s, _| s.refresh_subtitles(),
            ),
        ]));
    }
    parts
}
/// The subtitles have a lock of their own, but once locked, nothing on the screen unlocks them.
fn lock(s: &App) -> Vec<El> {
    let locked = s.flag("subtitles.locked");
    vec![
        note(t(if locked {
            "win.subs_locked"
        } else if phone() {
            "win.subs_free_phone"
        } else {
            "win.subs_free"
        })),
        bar([button(
            s,
            "subs-lock",
            &t(if locked {
                "win.subs_unlock"
            } else {
                "win.subs_lock_now"
            }),
            "",
            true,
            move |s, _| s.set("subtitles.locked", json!(!locked)),
        )]),
        keys_row(s, "win.shortcut", "general.subtitles_lock_hotkey"),
    ]
}

const EDGES: [(&str, &str); 3] = [
    ("outline", "win.subs_edge_outline"),
    ("shadow", "win.subs_edge_shadow"),
    ("none", "win.subs_edge_none"),
];
/// The subtitles as they are set now, also while a slider is being dragged.
fn current(s: &App, own: bool) -> SubtitlesConfig {
    let base = if own {
        "live_talk.subtitles"
    } else {
        "subtitles"
    };
    let mut value = s.get(base).clone();
    if let Some((path, now)) = &s.drag {
        let key = path
            .strip_prefix(base)
            .and_then(|key| key.strip_prefix('.'));
        if let Some(key) = key {
            value[key] = number(*now);
        }
    }
    serde_json::from_value(value).unwrap_or_default()
}
/// One line of subtitles as it is set to look.
fn styled(words: &str, look: &SubtitlesConfig, text: f32, size: (f32, f32)) -> El {
    let font = rune::TextStyle::new(text, 400.0).family(rune::Family::Sans);
    let copy = |x: f32, y: f32, color: Color| {
        row()
            .absolute(x, y)
            .size(size.0, size.1)
            .items_center()
            .child(line(words.to_owned(), color).font(font))
    };
    let thick = text * look.edge_size as f32 / 100.0;
    let edge = hx(look.edge_color.0);
    let mut parts = el().size(size.0, size.1);
    if look.edge == SubtitleEdge::Outline {
        for step in 0..16 {
            let (y, x) = (step as f32 / 16.0 * std::f32::consts::TAU).sin_cos();
            parts = parts.child(copy(x * thick, y * thick, edge));
        }
    } else if look.edge == SubtitleEdge::Shadow {
        for far in [0.5, 1.0, 1.5] {
            parts = parts.child(copy(far * thick, far * thick, edge.alpha(0.55)));
        }
    }
    parts.child(copy(0.0, 0.0, hx(look.text_color.0)))
}
/// Colored areas side by side: left, top, width, height and color. Laid over finished subtitles
/// they fade them as a whole. `opacity` on the subtitles would fade every layer by itself, and
/// the outline would show through the words.
fn scenery(areas: [(f32, f32, f32, f32, u32); 2], opacity: f32) -> El {
    el().absolute(0.0, 0.0).opacity(opacity).children(areas.map(
        |(left, top, width, height, color)| {
            el().absolute(left, top).size(width, height).fill(hx(color))
        },
    ))
}
/// The words at a readable size, over something light and something dark.
fn sample(s: &App, own: bool) -> El {
    let look = current(s, own);
    let words = t("win.subs_sample");
    let words = words.lines().next().unwrap_or_default().to_owned();
    let size = (if phone() { 300.0 } else { 380.0 }, 48.0);
    let inside = (size.0 - 32.0, size.1);
    let half = size.0 / 2.0;
    let behind = [
        (0.0, 0.0, half, size.1, 0xE8EEF2),
        (half, 0.0, half, size.1, 0x3B7AB8),
    ];
    el().size(size.0, size.1)
        .clip_x()
        .clip_y()
        .child(scenery(behind, 1.0))
        .child(
            el().absolute(8.0, 8.0)
                .size(size.0 - 16.0, size.1 - 16.0)
                .fill(hx(look.box_color.0))
                .opacity(look.box_opacity as f32 / 100.0),
        )
        .child(
            el().absolute(16.0, 0.0)
                .size(inside.0, inside.1)
                .child(styled(
                    &words,
                    &look,
                    if phone() { 15.0 } else { 18.0 },
                    inside,
                )),
        )
        .child(scenery(behind, look.transparency as f32 / 100.0))
}

/// The colours to press. Any other one can be typed.
const COLORS: [u32; 10] = [
    0xFFFFFF, 0xC0C0C0, 0x17161F, 0x000000, 0xFFE14D, 0xFF8A3D, 0xF04A4A, 0x4CC764, 0x5CC8F2,
    0x2F5FD0,
];
fn color(s: &App, path: &'static str, name: &str, on: bool) -> El {
    let name = t(name);
    let now = s.str(path).to_owned();
    let side = if phone() { 34.0 } else { 20.0 };
    let squares = COLORS.map(|color| {
        let value = Rgb(color).to_string();
        let chosen = value == now;
        let mut square = el()
            .key(format!("{path}:{value}"))
            .size(side, side)
            .shrink_by(0.0)
            .child(bevel(
                if chosen { Edge::Pressed } else { Edge::Sunken },
                hx(color),
            ))
            .role("radio")
            .a11y_selected(chosen)
            .label(format!("{name} {value}"));
        if chosen {
            // Black or white, whichever can be seen on the color.
            let light = (color >> 16 & 255) + 2 * (color >> 8 & 255) + (color & 255) > 510;
            square = square.child(
                el().absolute(side / 2.0 - 3.0, side / 2.0 - 3.0)
                    .size(6.0, 6.0)
                    .fill(hx(if light { 0 } else { 0xFFFFFF })),
            );
        }
        if !on {
            return square.opacity(0.4).disabled(true);
        }
        square
            .focusable(true)
            .focus_ring(1.0, 1.0, theme().off)
            .on_press(move |s: &mut App| s.set(path, json!(value)))
    });
    let typed =
        row()
            .w(82.0)
            .shrink_by(0.0)
            .child(field(
                s,
                path,
                &name,
                &now,
                on,
                move |s, value, _| match Rgb::parse(&value) {
                    Some(color) => s.set(path, json!(color)),
                    None => {
                        s.edits.get_mut().remove(path);
                        s.fail(t("win.color_wrong"));
                    }
                },
            ));
    labeled(
        &name,
        on,
        row()
            .grow(1.0)
            .gap(4.0)
            .flex_wrap()
            .items_center()
            .children(squares)
            .child(typed),
    )
}

/// How words on the screen look and where they are: those of others, or the user's own.
pub(crate) fn look_of(s: &App, own: bool) -> [El; 3] {
    let at = |path: &'static str| if own { own_path(path) } else { path };
    let (look, place) = if own {
        ("win.own_look", "win.own_place")
    } else {
        ("win.look", "win.subs_place")
    };
    let edge = s.str(at("subtitles.edge"));
    let edged = edge != "none";
    let edge_color = if edge == "shadow" {
        "win.subs_shadow_color"
    } else {
        "win.subs_outline_color"
    };
    [
        preview(s, own),
        section(
            s,
            look,
            "palette",
            [
                sample(s, own),
                dial(
                    s,
                    at("subtitles.text_size"),
                    "win.subs_size",
                    range(8.0, 72.0, 1.0),
                    "win.points",
                    true,
                ),
                dial(
                    s,
                    at("subtitles.lines"),
                    "win.subs_lines",
                    range(1.0, 8.0, 1.0),
                    "",
                    true,
                ),
                dial(
                    s,
                    at("subtitles.transparency"),
                    "win.subs_transparency",
                    range(0.0, 90.0, 5.0),
                    "%",
                    true,
                ),
                color(s, at("subtitles.text_color"), "win.subs_text_color", true),
                labeled(
                    &t("win.subs_edge"),
                    true,
                    pick(s, at("subtitles.edge"), "win.subs_edge", &EDGES, true),
                ),
                color(s, at("subtitles.edge_color"), edge_color, edged),
                dial(
                    s,
                    at("subtitles.edge_size"),
                    "win.subs_edge_size",
                    range(2.0, 30.0, 1.0),
                    "%",
                    edged,
                ),
                dial(
                    s,
                    at("subtitles.box_opacity"),
                    "win.subs_box",
                    range(0.0, 100.0, 5.0),
                    "%",
                    true,
                ),
                color(
                    s,
                    at("subtitles.box_color"),
                    "win.subs_box_color",
                    s.num(at("subtitles.box_opacity")) > 0.0,
                ),
            ],
        ),
        section(
            s,
            place,
            "place",
            [
                dial(
                    s,
                    at("subtitles.x"),
                    "win.subs_x",
                    range(0.0, 100.0, 1.0),
                    "%",
                    true,
                ),
                dial(
                    s,
                    at("subtitles.y"),
                    "win.subs_y",
                    range(0.0, 100.0, 1.0),
                    "%",
                    true,
                ),
                dial(
                    s,
                    at("subtitles.width"),
                    "win.subs_width",
                    range(10.0, 100.0, 1.0),
                    "%",
                    true,
                ),
            ],
        ),
    ]
}
/// A small screen with the subtitles where they will be.
fn preview(s: &App, own: bool) -> El {
    let th = theme();
    let look = current(s, own);
    // A 1080p screen at the usual scale, or a part of a phone held upright.
    let (width, height, screen, scale) = if phone() {
        (240.0, 200.0, 480.0, 240.0 / 412.0)
    } else {
        (320.0, 180.0, 180.0, 320.0 / 1920.0 * 96.0 / 72.0)
    };
    let text = (look.text_size as f32 * scale).max(3.0);
    let lines = look.lines.max(1) as usize;
    let line_height = text * 1.25;
    let box_width = width * look.width / 100.0;
    let box_height = line_height * lines as f32 + text * 0.5;
    let left = (width * look.x / 100.0 - box_width / 2.0).clamp(0.0, width - box_width);
    let top = (screen * look.y / 100.0 - box_height).clamp(0.0, (screen - box_height).max(0.0));
    // The lower part, or higher up when that is where the subtitles are.
    let top = top - (top - text).clamp(0.0, screen - height);
    let words = t("win.subs_sample");
    let mut body = col()
        .absolute(left, top)
        .size(box_width, box_height)
        .px(text * 0.6)
        .py(text * 0.25)
        .clip_x()
        .clip_y();
    let shade = el()
        .absolute(left, top)
        .size(box_width, box_height)
        .fill(hx(look.box_color.0))
        .opacity(look.box_opacity as f32 / 100.0);
    for index in 0..lines {
        let part = words.lines().nth(index % 2).unwrap_or_default().to_owned();
        body = body.child(styled(
            &part,
            &look,
            text,
            (box_width - text * 1.2, line_height),
        ));
    }
    let ground = (height * 0.62).round();
    let behind = [
        (0.0, 0.0, width, ground, 0x3B7AB8),
        (0.0, ground, width, height - ground, 0x22508A),
    ];
    let picture = el()
        .absolute(2.0, 2.0)
        .size(width, height)
        .clip_x()
        .clip_y()
        .child(scenery(behind, 1.0))
        .child(shade)
        .child(body)
        .child(scenery(behind, look.transparency as f32 / 100.0));
    row().w_full().justify_center().shrink_by(0.0).child(
        el().key("subtitles-picture")
            .size(width + 4.0, height + 4.0)
            .child(bevel(Edge::Sunken, th.field))
            .child(picture),
    )
}
