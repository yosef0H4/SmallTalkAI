//! The Subtitles page: turning them on, what they listen to, and how they look.
use crate::kit::*;
use crate::models;
use crate::pages::{dial, flow, pick, section};
use crate::platform::{phone, shown};
use crate::state::App;
use crate::still::{col, el, row};
use crate::words::t;
use rune::{Color, El};
use serde_json::{json, Value};
use smalltalkai::config::SubtitleStyle;
use smalltalkai::subtitles::RECOMMENDED;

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
    flow(
        s,
        [
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .shrink_by(0.0)
                .child(icon("subs", 32.0))
                .child(note(t(what)).grow(1.0).w(0.0)),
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
            section(s, "win.subs_lock", "", lock(s)),
            section(s, "win.subs_listen", "speaker", listen(s, &source)),
            section(s, "win.subs_model", "chip", model(s, &file)),
        ],
    )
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
    ]
}
/// Which model writes them. Choosing one is on the Models page, like for everything else.
fn model(s: &App, file: &str) -> Vec<El> {
    let (name, place) = models::subtitles_summary(s);
    let mut parts = vec![
        note(name),
        faint(place),
        bar([button(
            s,
            "subs-models",
            &t("win.subs_choose"),
            "",
            true,
            |s, _| s.go(4, Some(3)),
        )]),
    ];
    parts.extend(models::get_row(s, file));
    parts
}

const STYLES: [(&str, &str); 4] = [
    ("outline", "win.subs_style_outline"),
    ("shadow", "win.subs_style_shadow"),
    ("yellow", "win.subs_style_yellow"),
    ("box", "win.subs_style_box"),
];
fn style(s: &App) -> SubtitleStyle {
    serde_json::from_value(s.get("subtitles.style").clone()).unwrap_or_default()
}
/// One line of subtitles in the chosen style.
fn styled(words: &str, style: SubtitleStyle, text: f32, size: (f32, f32)) -> El {
    let font = rune::TextStyle::new(text, 400.0).family(rune::Family::Sans);
    let copy = |x: f32, y: f32, color: Color| {
        row()
            .absolute(x, y)
            .size(size.0, size.1)
            .items_center()
            .child(line(words.to_owned(), color).font(font))
    };
    let thick = (text / 10.0).max(0.6);
    let edge: &[(f32, f32)] = match style {
        SubtitleStyle::Outline | SubtitleStyle::Yellow => &[
            (-1.0, 0.0),
            (1.0, 0.0),
            (0.0, -1.0),
            (0.0, 1.0),
            (-0.7, -0.7),
            (0.7, -0.7),
            (-0.7, 0.7),
            (0.7, 0.7),
        ],
        SubtitleStyle::Shadow => &[(0.6, 0.6), (1.0, 1.0)],
        SubtitleStyle::Box => &[],
    };
    let mut parts = el().size(size.0, size.1);
    for (x, y) in edge {
        parts = parts.child(copy(x * thick, y * thick, hx(0)));
    }
    parts.child(copy(0.0, 0.0, hx(style.inks()[0])))
}
/// The words at a readable size, over something light and something dark.
fn sample(s: &App) -> El {
    let style = style(s);
    let words = t("win.subs_sample");
    let words = words.lines().next().unwrap_or_default().to_owned();
    let size = (if phone() { 330.0 } else { 380.0 }, 48.0);
    let mut picture = el()
        .size(size.0, size.1)
        .clip_x()
        .clip_y()
        .fill(hx(0x3B7AB8))
        .child(
            el().absolute(0.0, 0.0)
                .size(size.0 / 2.0, size.1)
                .fill(hx(0xE8EEF2)),
        );
    if style == SubtitleStyle::Box {
        picture = picture.child(
            el().absolute(8.0, 8.0)
                .size(size.0 - 16.0, size.1 - 16.0)
                .fill(hx(0x17161F))
                .opacity(s.num("subtitles.background") as f32 / 100.0),
        );
    }
    let inside = (size.0 - 32.0, size.1);
    picture.child(
        el().absolute(16.0, 0.0)
            .size(inside.0, inside.1)
            .child(styled(&words, style, 18.0, inside)),
    )
}

pub fn look(s: &App) -> El {
    flow(
        s,
        [
            preview(s),
            section(
                s,
                "win.look",
                "",
                [
                    pick(s, "subtitles.style", "win.subs_style", &STYLES, true),
                    sample(s),
                    dial(
                        s,
                        "subtitles.text_size",
                        "win.subs_size",
                        range(8.0, 72.0, 1.0),
                        "win.points",
                        true,
                    ),
                    dial(
                        s,
                        "subtitles.lines",
                        "win.subs_lines",
                        range(1.0, 8.0, 1.0),
                        "",
                        true,
                    ),
                    dial(
                        s,
                        "subtitles.background",
                        "win.subs_background",
                        range(0.0, 100.0, 5.0),
                        "%",
                        style(s) == SubtitleStyle::Box,
                    ),
                ],
            ),
            section(
                s,
                "win.subs_place",
                "",
                [
                    dial(
                        s,
                        "subtitles.x",
                        "win.subs_x",
                        range(0.0, 100.0, 1.0),
                        "%",
                        true,
                    ),
                    dial(
                        s,
                        "subtitles.y",
                        "win.subs_y",
                        range(0.0, 100.0, 1.0),
                        "%",
                        true,
                    ),
                    dial(
                        s,
                        "subtitles.width",
                        "win.subs_width",
                        range(10.0, 100.0, 1.0),
                        "%",
                        true,
                    ),
                ],
            ),
        ],
    )
}
/// A small screen with the subtitles where they will be.
fn preview(s: &App) -> El {
    let th = theme();
    let number = |path: &str| {
        let live = s
            .drag
            .as_ref()
            .filter(|drag| drag.0 == path)
            .map(|drag| drag.1);
        live.unwrap_or_else(|| s.num(path)) as f32
    };
    // A 1080p screen at the usual scale, or a part of a phone held upright.
    let (width, height, screen, scale) = if phone() {
        (240.0, 200.0, 480.0, 240.0 / 412.0)
    } else {
        (320.0, 180.0, 180.0, 320.0 / 1920.0 * 96.0 / 72.0)
    };
    let text = (number("subtitles.text_size") * scale).max(3.0);
    let lines = number("subtitles.lines").round().max(1.0) as usize;
    let line_height = text * 1.25;
    let box_width = width * number("subtitles.width") / 100.0;
    let box_height = line_height * lines as f32 + text * 0.5;
    let left =
        (width * number("subtitles.x") / 100.0 - box_width / 2.0).clamp(0.0, width - box_width);
    let top = (screen * number("subtitles.y") / 100.0 - box_height)
        .clamp(0.0, (screen - box_height).max(0.0));
    // The lower part, or higher up when that is where the subtitles are.
    let top = top - (top - text).clamp(0.0, screen - height);
    let words = t("win.subs_sample");
    let style = style(s);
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
        .fill(hx(0x17161F))
        .opacity(if style == SubtitleStyle::Box {
            number("subtitles.background") / 100.0
        } else {
            0.0
        });
    for index in 0..lines {
        let part = words.lines().nth(index % 2).unwrap_or_default().to_owned();
        body = body.child(styled(
            &part,
            style,
            text,
            (box_width - text * 1.2, line_height),
        ));
    }
    let picture = el()
        .absolute(2.0, 2.0)
        .size(width, height)
        .clip_x()
        .clip_y()
        .fill(hx(0x3B7AB8))
        .child(
            el().absolute(0.0, height * 0.62)
                .size(width, height * 0.38)
                .fill(hx(0x22508A)),
        )
        .child(shade)
        .child(body);
    row().w_full().justify_center().shrink_by(0.0).child(
        el().size(width + 4.0, height + 4.0)
            .child(bevel(Edge::Sunken, th.field))
            .child(picture),
    )
}
