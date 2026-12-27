//! The windows that open over a page.
use super::*;

// Dialogs

pub(crate) fn cancel(s: &App) -> El {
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
        Dialog::Sentence { at } => sentence_dialog(s, *at),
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
            let act = act.clone();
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
                        move |s, tx| match &act {
                            Act::GetCuda | Act::RemoveCuda => {
                                let get = matches!(act, Act::GetCuda);
                                s.close_dialog(tx);
                                models::cuda(s, if get { "install" } else { "remove" })
                            }
                            Act::RemoveModel { feature, id } => {
                                s.close_dialog(tx);
                                models::remove(s, feature, id)
                            }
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

pub(crate) fn add_app(
    s: &App,
    how: &str,
    modes: Vec<Choice>,
    save: fn(&mut App, String, Value),
) -> El {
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

pub(crate) fn shortcut_dialog(s: &App, path: &str, waiting: bool, problem: &str) -> El {
    let name = shortcut_name(path).unwrap_or_default();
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
    let remove = path.to_owned();
    let set = keys_shown(keys_of(s, path)) != t("win.none");
    let remove = button(s, "dialog:none", &t("win.remove"), "", set, move |s, tx| {
        set_keys(s, &remove, "None");
        s.close_dialog(tx)
    });
    crate::kit::dialog(s, &name, body, [go, remove, cancel(s)])
}

/// Everything someone presses to turn the page, with its timing.
pub(crate) fn page_keys(s: &App, events: &[Value]) -> El {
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

pub(crate) fn known_key(name: &str) -> bool {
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

pub(crate) fn cycle(s: &App) -> El {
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
