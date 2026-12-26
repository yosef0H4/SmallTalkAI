//! Memory, the server and what is for experts.
use super::*;

// System

pub(crate) fn engine_page(s: &App) -> El {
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

pub(crate) fn api_page(s: &App) -> El {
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
