//! General: files and text, shortcuts, and how the app looks.
use super::*;

// General

pub(crate) fn text_page(s: &App) -> El {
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

pub(crate) fn save(s: &mut App, key: &'static str, operation: &'static str) {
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
pub(crate) fn open(s: &mut App, _: &mut Tx) {
    s.act(
        "pick",
        "platform-action",
        json!({"action":"open_file"}),
        |_, _, _| {},
    );
}

#[cfg(not(target_os = "android"))]
pub(crate) fn open(_: &mut App, tx: &mut Tx) {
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
pub(crate) fn load(s: &mut App, path: &std::path::Path) {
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
pub(crate) fn can_record_keys() -> bool {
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

pub(crate) fn keys_shown(keys: &str) -> String {
    if keys.eq_ignore_ascii_case("none") || keys.is_empty() {
        return t("win.none");
    }
    keys.replace("CapsLock", "Caps Lock").replace('+', " + ")
}

pub(crate) fn shortcuts_page(s: &App) -> El {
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

pub(crate) fn change_shortcut(s: &mut App, tx: &mut Tx) {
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

pub(crate) fn listen_for_shortcut(s: &mut App, path: String) {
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

pub(crate) fn assign_shortcut(s: &mut App, path: &str, keys: &str) -> Result<(), String> {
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
pub(crate) fn step(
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

pub(crate) fn look_page(s: &App) -> El {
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
pub(crate) fn monitor() -> El {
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

pub(crate) const MODES: [(&str, &str); 6] = [
    ("smart_paste", "delivery.smart_paste"),
    ("type", "delivery.type"),
    ("paste_ctrl_v", "delivery.paste_ctrl_v"),
    ("paste_ctrl_shift_v", "delivery.paste_ctrl_shift_v"),
    ("paste_shift_insert", "delivery.paste_shift_insert"),
    ("clipboard", "delivery.clipboard"),
];
