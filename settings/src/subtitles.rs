//! The Subtitles page: turning them on, what they listen to, and how they look.
use crate::kit::*;
use crate::models;
use crate::pages::{caption, dial, flow, half, pick, section};
use crate::platform::{phone, shown};
use crate::state::App;
use crate::still::{col, el, row};
use crate::words::{language, t};
use rune::El;
use serde_json::{json, Value};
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
        let unlocked = state == "unlocked";
        self.subtitles["state"] = state;
        // The lock is on the subtitles themselves, so look now and then until it is pressed.
        if unlocked && !rune::is_headless() && self.subtitles["watched"] != true {
            self.subtitles["watched"] = json!(true);
            let post = self.post.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(700));
                post.send(|s, _| {
                    s.subtitles["watched"] = json!(false);
                    if s.subtitles["state"] == "unlocked" {
                        s.refresh_subtitles();
                    }
                });
            });
        }
    }
}
fn change(s: &mut App, key: &'static str, body: Value) {
    s.act(key, "subtitles", body, |s, answer, _| {
        s.subtitles_are(answer["state"].clone())
    });
}

pub fn page(s: &App) -> El {
    let state = s.subtitles["state"].as_str().unwrap_or("off");
    let (on, moving) = (state != "off", state == "unlocked");
    let file = s
        .get("subtitles.model")
        .as_str()
        .unwrap_or(RECOMMENDED)
        .to_owned();
    let ready = models::is_installed(s, &file);
    let source = s.str("subtitles.source").to_owned();
    let what = if !ready {
        "win.subs_need_model"
    } else if moving {
        "win.subs_moving"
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
            bar([
                button(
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
                ),
                button(
                    s,
                    "subtitles-lock",
                    &t(if moving {
                        "win.subs_lock"
                    } else {
                        "win.subs_move"
                    }),
                    "",
                    on && !s.is("subtitles-lock"),
                    move |s, _| change(s, "subtitles-lock", json!({"locked":moving})),
                ),
            ]),
            section(s, "win.subs_listen", "speaker", listen(s, &source)),
            section(s, "win.model", "chip", model(s, file)),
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
fn model(s: &App, file: String) -> Vec<El> {
    let languages = models::languages_known(s, &file);
    let (places, place) = models::places_for_subtitles(s, &file);
    let used = file.clone();
    let mut tongues = vec![choice("auto", t("win.detect_language"))];
    tongues.extend(
        languages
            .iter()
            .map(|code| choice(code.as_str(), language(code))),
    );
    let mut parts = vec![combo(
        s,
        "subtitles.model",
        &t("win.model"),
        &json!(file),
        models::for_subtitles(s, &file),
        true,
        |s, value, _| {
            // The recommended model is the default, so a better one later is used by itself.
            let own = value
                .as_str()
                .filter(|file| *file != RECOMMENDED)
                .map(str::to_owned);
            s.set_all(vec![
                ("subtitles.model".into(), json!(own)),
                ("subtitles.runtime".into(), Value::Null),
                ("subtitles.language".into(), json!("auto")),
            ]);
        },
    )];
    parts.extend(models::get_row(s, &file));
    parts.push(faint(t("win.subs_model_help")));
    parts.push(half(
        ["win.language", "win.runs_on"],
        col()
            .w_full()
            .gap(4.0)
            .child(caption("win.language"))
            .child(combo(
                s,
                "subtitles.language",
                &t("win.language"),
                s.get("subtitles.language"),
                tongues,
                languages.len() > 1,
                |s, value, _| s.set("subtitles.language", value),
            )),
        col()
            .w_full()
            .gap(4.0)
            .child(caption("win.runs_on"))
            .child(combo(
                s,
                "subtitles.device",
                &t("win.runs_on"),
                &json!(place),
                places,
                true,
                move |s, value, _| {
                    models::run_subtitles_on(s, &used, value.as_str().unwrap_or_default())
                },
            )),
    ));
    parts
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
                        true,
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
    // A 1080p screen at the usual scale, or the lower half of a phone held upright.
    let (width, height, screen, scale) = if phone() {
        (240.0, 200.0, 480.0, 240.0 / 412.0)
    } else {
        (320.0, 180.0, 180.0, 320.0 / 1920.0 * 96.0 / 72.0)
    };
    let cut = screen - height;
    let text = (number("subtitles.text_size") * scale).max(3.0);
    let lines = number("subtitles.lines").round().max(1.0) as usize;
    let line_height = text * 1.25;
    let box_width = width * number("subtitles.width") / 100.0;
    let box_height = line_height * lines as f32 + text * 0.5;
    let left =
        (width * number("subtitles.x") / 100.0 - box_width / 2.0).clamp(0.0, width - box_width);
    let top = (screen * number("subtitles.y") / 100.0 - box_height)
        .clamp(0.0, (screen - box_height).max(0.0))
        - cut;
    let words = t("win.subs_sample");
    let font = rune::TextStyle::new(text, 400.0).family(rune::Family::Sans);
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
        .opacity(number("subtitles.background") / 100.0);
    for index in 0..lines {
        let part = words.lines().nth(index % 2).unwrap_or_default().to_owned();
        body = body.child(
            row()
                .w_full()
                .h(line_height)
                .items_center()
                .child(line(part, WHITE).font(font)),
        );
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
