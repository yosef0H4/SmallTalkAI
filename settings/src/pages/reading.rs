//! Reading aloud, reading along and copying the selection.
use super::*;
use smalltalkai::config::{OWN_MICROPHONE, SYSTEM_DEFAULT};

// Reading

/// The sound devices to choose from, also when the chosen one is unplugged: a list without it would
/// show its number instead of a name. `known` is false until the devices have been looked up.
pub(crate) fn with_chosen(mut devices: Vec<Choice>, chosen: &Value, known: bool) -> Vec<Choice> {
    let missing = !chosen.is_null() && devices.iter().all(|device| device.value != *chosen);
    if missing {
        let name = if known {
            t("win.device_missing")
        } else {
            String::new()
        };
        devices.push(choice(chosen.clone(), name));
    }
    devices
}
/// A choice between the sound outputs, after those in `first`.
fn speakers(s: &App, path: &'static str, name: &str, first: Vec<Choice>) -> El {
    let mut devices = first;
    for device in s.outputs.as_array().into_iter().flatten() {
        let device = match device {
            Value::String(name) => choice(name.as_str(), name.as_str()),
            device => choice(
                device["id"].clone(),
                device["name"].as_str().unwrap_or_default(),
            ),
        };
        // The microphone that the app makes is also a device while it is there.
        if devices.iter().all(|other| other.value != device.value) {
            devices.push(device);
        }
    }
    let control = combo(
        s,
        path,
        &t(name),
        s.get(path),
        with_chosen(devices, s.get(path), s.outputs.is_array()),
        true,
        move |s, value, _| s.set(path, value),
    );
    named(name, true, control)
}
/// The two devices that say what is typed or said. Which is which does not matter.
pub(crate) fn both_outputs(s: &App, paths: [&'static str; 2]) -> [El; 3] {
    let device = |path, name| {
        let mut first = vec![
            choice(Value::Null, t("win.none")),
            choice(SYSTEM_DEFAULT, t("win.system_default")),
        ];
        if shown("win.own_microphone") {
            first.push(choice(OWN_MICROPHONE, t("win.own_microphone")));
        }
        speakers(s, path, name, first)
    };
    [
        note(t("win.outputs_help")),
        device(paths[0], "win.first_output"),
        device(paths[1], "win.second_output"),
    ]
}
fn reader(s: &App, id: &'static str, name: &str, art: &str, action: &'static str) -> El {
    command(s, id, name, art, true, "reader-action", action)
}

pub(crate) fn read_page(s: &App) -> El {
    let [clean, currency] = Says::Reading.rules(s);
    flow(
        s,
        [
            section(
                s,
                "win.reading_now",
                "book",
                [
                    note(t("win.reading_now_help")),
                    bar([
                        reader(s, "pause", "win.pause", "", "pause"),
                        reader(s, "resume", "win.resume", "", "resume"),
                        reader(s, "stop", "win.stop", "stop16", "stop"),
                    ]),
                    keys_row(s, "win.key_selection", "reading.shortcuts.read_selection"),
                    keys_row(s, "win.key_copies", "reading.shortcuts.listen_clipboard"),
                ],
            ),
            models::link(s, "tts"),
            section(
                s,
                "win.playback",
                "speaker",
                [
                    speakers(
                        s,
                        "reading.playback.output_device",
                        "win.output_device",
                        vec![choice(Value::Null, t("win.system_default"))],
                    ),
                    Says::Reading.speed(s),
                ],
            ),
            section(
                s,
                "win.how_it_speaks",
                "speaker",
                [
                    clean,
                    currency,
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
                [note(t("win.skip_help")), Says::Reading.skipped(s).h(74.0)],
            ),
            selected_text(s),
        ],
    )
}

pub(crate) fn screen_page(s: &App) -> El {
    let parts = [
        section(
            s,
            "win.from_screen",
            "screen",
            [
                note(t("win.read_help")),
                bar([
                    reader(s, "copy-screen", "win.copy_screen", "copy16", "copy_region"),
                    reader(
                        s,
                        "read-screen",
                        "win.read_screen",
                        "sound16",
                        "read_region",
                    ),
                    reader(s, "stop", "win.stop", "stop16", "stop"),
                ]),
                keys_row(s, "win.copy_screen", "reading.shortcuts.copy_region"),
                keys_row(s, "win.read_screen", "reading.shortcuts.read_region"),
            ],
        ),
        section(
            s,
            "win.from_phone",
            "screen",
            [
                note(t("win.from_phone_help")),
                bar([button(
                    s,
                    "to-floating",
                    &t("win.to_floating"),
                    "",
                    true,
                    |s, _| s.visit("win.floating"),
                )]),
            ],
        ),
        section(
            s,
            "win.from_file",
            "general",
            [
                note(t("win.from_file_help")),
                bar([button(
                    s,
                    "open",
                    &t("win.open_file"),
                    "folder16",
                    !s.is("open"),
                    |s, tx| {
                        s.visit("win.text_and_files");
                        open(s, tx)
                    },
                )]),
            ],
        ),
        models::link(s, "ocr"),
    ];
    flow(s, parts.into_iter().chain(along(s)))
}

/// Reading aloud, the typing window and live talking say things by rules of their own, with the
/// same controls.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Says {
    Reading,
    Typing,
    Live,
}
impl Says {
    fn path(self, key: &str) -> String {
        match (self, key) {
            (Self::Typing, _) => format!("reading.say.{key}"),
            (Self::Live, _) => format!("reading.live_talk.{key}"),
            (_, "excluded_words") => "reading.speech.excluded_words".into(),
            _ => format!("reading.speech.selection.single.{key}"),
        }
    }
    fn set(self, s: &mut App, key: &str, value: Value) {
        if self != Self::Reading || key == "excluded_words" {
            return s.set(&self.path(key), value);
        }
        // The general voice and every language's own voice.
        let changes = s.voice_paths(key).into_iter();
        s.set_all(changes.map(|path| (path, value.clone())).collect());
    }
    pub(crate) fn speed(self, s: &App) -> El {
        let name = if self == Self::Reading {
            "win.reading_speed"
        } else {
            "win.say_speed"
        };
        let path = self.path("speed_percent");
        let control = slider(
            s,
            &path,
            &t(name),
            s.get(&path).as_f64().unwrap_or(100.0),
            range(50.0, 200.0, 5.0),
            "%",
            true,
            move |s, value, _| self.set(s, "speed_percent", number(value)),
        );
        named(name, true, control)
    }
    /// What is left out or said in another way.
    pub(crate) fn rules(self, s: &App) -> [El; 2] {
        let on = |key: &str| s.get(&self.path(key)).as_bool().unwrap_or(true);
        let rule = |key: &'static str, name: &str, enabled: bool| {
            check(
                &self.path(key),
                &t(name),
                on(key),
                enabled,
                move |s, value, _| self.set(s, key, json!(value)),
            )
        };
        [
            rule("clean_text", "win.clean_speech", true),
            rule("currency_words", "win.currency", on("clean_text")),
        ]
    }
    pub(crate) fn skipped(self, s: &App) -> El {
        let path = self.path("excluded_words");
        area(
            s,
            &path,
            &t("win.skip_words"),
            &lines(s.get(&path)),
            false,
            move |s, text, _| self.set(s, "excluded_words", split(&text)),
        )
    }
}

/// Reading page by page.
fn along(s: &App) -> [El; 3] {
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
    [
        section(
            s,
            "win.along",
            "screen",
            [
                note(t("win.along_help")),
                bar([reader(
                    s,
                    "along",
                    "win.start_along",
                    "play16",
                    "read_along",
                )]),
                keys_row(s, "win.shortcut", "reading.shortcuts.read_along"),
            ],
        ),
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
    ]
}

/// "ControlLeft + KeyA" as people know it: "Ctrl + A".
pub(crate) fn key_names(events: &[Value]) -> String {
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

pub(crate) const COPY_KEYS: [(&str, &str); 3] = [
    ("ctrl_insert", "Ctrl+Insert"),
    ("ctrl_c", "Ctrl+C"),
    ("ctrl_shift_c", "Ctrl+Shift+C"),
];

/// How marked text is copied for reading, also in apps with another shortcut.
fn selected_text(s: &App) -> El {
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
            note(t("win.other_apps")),
            list(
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
