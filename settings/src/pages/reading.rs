//! Reading aloud, reading along and copying the selection.
use super::*;

// Reading

pub(crate) fn read_page(s: &App) -> El {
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
pub(crate) fn every_voice(s: &mut App, key: &str, value: Value) {
    let changes = s.voice_paths(key).into_iter();
    s.set_all(changes.map(|path| (path, value.clone())).collect());
}

pub(crate) fn along_page(s: &App) -> El {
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

pub(crate) fn selection_page(s: &App) -> El {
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

pub(crate) fn speech_page(s: &App) -> El {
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
