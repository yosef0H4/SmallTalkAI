//! Voice typing: the microphone, pasting, and cleaning up the text.
use super::*;

pub(crate) fn dictation_page(s: &App) -> El {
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

pub(crate) fn pair(left: El, right: El) -> El {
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
pub(crate) fn words_per_minute(percent: f64) -> u64 {
    if percent <= 50.0 {
        (50.0 + percent / 50.0 * 1950.0).round() as u64
    } else {
        (2000.0 + (percent - 50.0).min(49.0) / 49.0 * 2000.0).round() as u64
    }
}

pub(crate) fn percent(wpm: f64) -> f64 {
    if wpm <= 2000.0 {
        ((wpm - 50.0) / 1950.0 * 50.0).round().max(0.0)
    } else {
        (50.0 + (wpm - 2000.0) / 2000.0 * 49.0).round()
    }
}

pub(crate) fn rules(s: &App) -> Vec<Value> {
    s.get("output.smart_paste_rules")
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The rule for `app` becomes `mode`, or goes away.
pub(crate) fn set_rule(s: &mut App, app: &str, mode: Option<Value>) {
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

pub(crate) fn paste_modes() -> Vec<Choice> {
    options(&MODES[1..])
}

pub(crate) fn paste_page(s: &App) -> El {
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

pub(crate) fn cleanup_page(s: &App) -> El {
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

pub(crate) fn lines(list: &Value) -> String {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn split(text: &str) -> Value {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .into()
}
