//! Type to talk: the typing window, where its voice goes, and the sentences for one press.
use super::*;

const PHRASES: &str = "reading.say.phrases";
const LIST: &str = "sentences";

pub(crate) fn talk_page(s: &App) -> El {
    let [help, first, second] = both_outputs(
        s,
        [
            "reading.say.output_device",
            "reading.say.second_output_device",
        ],
    );
    let [clean, currency] = Says::Typing.rules(s);
    flow(
        s,
        [
            section(
                s,
                "win.say",
                "keys",
                [
                    note(t(if phone() {
                        "win.say_help_phone"
                    } else {
                        "win.say_help"
                    })),
                    bar([button(
                        s,
                        "say-open",
                        &t("win.say_open"),
                        "play16",
                        !s.is("say-open"),
                        |s, _| {
                            let body = json!({"action":"open_typing_box"});
                            s.act("say-open", "platform-action", body, |_, _, _| {})
                        },
                    )]),
                    keys_row(s, "win.shortcut", "reading.shortcuts.say"),
                    toggle(s, "reading.say.keep_open", "win.say_keep_open", true),
                    toggle(s, "reading.say.suggest_words", "win.say_suggest", true),
                    named(
                        "win.say_spelling",
                        true,
                        pick(
                            s,
                            "reading.say.spelling",
                            "win.say_spelling",
                            &[
                                ("off", "win.off"),
                                ("mark", "win.say_mark"),
                                ("fix", "win.say_fix"),
                            ],
                            true,
                        ),
                    ),
                ],
            ),
            section(
                s,
                "win.say_sound",
                "speaker",
                [
                    help,
                    first,
                    second,
                    dial(
                        s,
                        "reading.say.lead_ms",
                        "win.say_lead",
                        range(0.0, 2000.0, 50.0),
                        "win.ms",
                        true,
                    ),
                    faint(t("win.say_lead_help")),
                ],
            ),
            sentences(s),
            models::link(s, "say"),
            section(
                s,
                "win.say_how",
                "speaker",
                [
                    Says::Typing.speed(s),
                    toggle(s, "reading.say.finish_first", "win.say_finish", true),
                    clean,
                    currency,
                    note(t("win.skip_help")),
                    Says::Typing.skipped(s).h(74.0),
                ],
            ),
            ways(s),
            guide(s),
        ],
    )
}

/// How other apps get the voice as their microphone.
pub(crate) fn guide(s: &App) -> El {
    let way = if crate::platform::name() == "linux" {
        "win.say_guide_linux"
    } else {
        "win.say_guide_windows"
    };
    section(
        s,
        "win.say_guide",
        "mic",
        [
            note(t(way)),
            note(t("win.say_guide_back")),
            bar([command(
                s,
                "say-cable",
                "win.say_cable",
                "down16",
                true,
                "platform-action",
                "open_cable_page",
            )])
            .hidden(!shown("win.say_cable")),
        ],
    )
}

/// A phone has no shortcut for this, so there are other quick ways to the window.
fn ways(s: &App) -> El {
    let doors = &s.state["phone"]["talk"];
    if !phone() {
        return nothing();
    }
    let way = |id, name, action| command(s, id, name, "", true, "platform-action", action);
    let icon = if doors["icon"] == true {
        "win.say_icon_off"
    } else {
        "win.say_icon_on"
    };
    section(
        s,
        "win.say_ways",
        "bulb",
        [
            note(t("win.say_tile_help")),
            bar([way("talk-tile", "win.say_tile", "add_talk_tile")]).hidden(doors["tile"] != true),
            note(t("win.say_widget_help")),
            bar([way("talk-widget", "win.say_widget", "add_talk_widget")])
                .hidden(doors["widget"] != true),
            note(t("win.say_icon_help")),
            bar([way("talk-icon", icon, "toggle_talk_icon")]),
        ],
    )
}

impl App {
    /// The user's sentences, or those that come with the app.
    pub fn phrases(&self) -> Vec<String> {
        match self.get(PHRASES).as_array() {
            Some(own) => own
                .iter()
                .filter_map(|phrase| phrase.as_str().map(str::to_owned))
                .collect(),
            None => t(if phone() {
                "say.phrases_phone"
            } else {
                "say.phrases"
            })
            .lines()
            .map(str::to_owned)
            .collect(),
        }
    }
    /// Asks which sentences have their sound, again and again while they are being made.
    pub fn refresh_sentences(&mut self) {
        self.run("say-phrases", Value::Null, |s, answer, _| {
            s.keep(answer, |s, value| s.sentences = value);
            if s.making().is_some() && !crate::platform::headless() {
                let post = s.post.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    post.send(|s, _| s.refresh_sentences())
                });
            }
        });
    }
    /// How many of the sentences that are being made are done, and how many there are.
    fn making(&self) -> Option<(u64, u64)> {
        let making = &self.sentences["making"];
        let (done, total) = (making["done"].as_u64()?, making["total"].as_u64()?);
        (making["problem"].is_null() && done < total).then_some((done, total))
    }
}

/// Changes the sentences and marks one of them.
fn arrange(s: &mut App, change: impl FnOnce(&mut Vec<String>) -> usize) {
    let mut all = s.phrases();
    let marked = change(&mut all);
    s.set(PHRASES, json!(all));
    s.select(LIST, marked.to_string());
}

fn sentences(s: &App) -> El {
    let all = s.phrases();
    let ready = |phrase: &str| {
        let known = s.sentences["phrases"].as_array().into_iter().flatten();
        known
            .into_iter()
            .any(|one| one["text"] == *phrase && one["ready"] == true)
    };
    let rows = all
        .iter()
        .enumerate()
        .map(|(at, phrase)| {
            let state = if ready(phrase) {
                "win.sentence_ready"
            } else {
                "win.sentence_later"
            };
            let keys = keys_shown(keys_of(s, &phrase_path(phrase)));
            entry(at.to_string(), vec![phrase.clone(), keys, t(state)])
        })
        .collect();
    let at = s
        .selected(LIST)
        .parse::<usize>()
        .ok()
        .filter(|at| *at < all.len());
    let chosen = at.is_some();
    let at = at.unwrap_or(0);
    let making = s.making();
    let failed = making.is_none() && s.sentences["making"]["problem"].is_string();
    let missing = !all.iter().all(|phrase| ready(phrase));
    let make = button(
        s,
        "sentences-make",
        &t("win.sentences_make"),
        "sound16",
        missing && making.is_none() && !s.is("sentences-make"),
        |s, _| {
            s.act("sentences-make", "say-make", Value::Null, |s, _, _| {
                s.refresh_sentences()
            })
        },
    );
    let sound = match making {
        Some((done, total)) => bar([
            progress(done as f32 / total.max(1) as f32),
            line(
                with(
                    "win.sentences_making",
                    &[("done", &done.to_string()), ("total", &total.to_string())],
                ),
                theme().ink,
            ),
        ]),
        None => bar([make]).children(failed.then(|| note(t("win.sentences_failed")))),
    };
    let edit = |s: &mut App, tx: &mut Tx| {
        let at = s.selected(LIST).parse::<usize>().ok();
        let words = at.and_then(|at| s.phrases().get(at).cloned());
        s.edit("sentence")
            .replace_text(words.as_deref().unwrap_or_default());
        s.show(
            Dialog::Sentence {
                at: at.filter(|_| words.is_some()),
            },
            tx,
        );
    };
    // The keys work anywhere, which a phone has no way for.
    let keys = (!phone()).then(|| {
        button(
            s,
            "sentence-keys",
            &t("win.sentence_keys"),
            "",
            chosen && shown("win.shortcuts"),
            |s, tx| {
                let at = s.selected(LIST).parse::<usize>().ok();
                if let Some(phrase) = at.and_then(|at| s.phrases().get(at).cloned()) {
                    change_keys(s, &phrase_path(&phrase), tx);
                }
            },
        )
    });
    section(
        s,
        "win.sentences",
        "",
        [
            note(t(if phone() {
                "win.sentences_help_phone"
            } else {
                "win.sentences_help"
            })),
            list(
                s,
                LIST,
                vec![
                    column(t("win.sentence"), 0.0),
                    // Without a keyboard there are no shortcuts, and less room.
                    column(t("win.shortcut"), if phone() { -1.0 } else { 130.0 }),
                    column(t("win.sentence_sound"), if phone() { 116.0 } else { 130.0 }),
                ],
                rows,
                &t("win.no_sentences"),
                edit,
            ),
            bar([
                button(
                    s,
                    "sentence-add",
                    &t("win.sentence_add"),
                    "",
                    all.len() < 50,
                    |s, tx| {
                        s.edit("sentence").replace_text("");
                        s.show(Dialog::Sentence { at: None }, tx)
                    },
                ),
                button(
                    s,
                    "sentence-change",
                    &t("win.sentence_change"),
                    "",
                    chosen,
                    edit,
                ),
            ]
            .into_iter()
            .chain(keys)
            .chain([
                button(
                    s,
                    "sentence-remove",
                    &t("win.remove"),
                    "",
                    chosen,
                    move |s, _| {
                        arrange(s, |all| {
                            all.remove(at);
                            at.min(all.len().saturating_sub(1))
                        })
                    },
                ),
                button(
                    s,
                    "sentence-up",
                    &t("win.sentence_up"),
                    "",
                    chosen && at > 0,
                    move |s, _| {
                        arrange(s, |all| {
                            all.swap(at, at - 1);
                            at - 1
                        })
                    },
                ),
                button(
                    s,
                    "sentence-down",
                    &t("win.sentence_down"),
                    "",
                    chosen && at + 1 < all.len(),
                    move |s, _| {
                        arrange(s, |all| {
                            all.swap(at, at + 1);
                            at + 1
                        })
                    },
                ),
            ])),
            sound,
        ],
    )
}

/// Writing one sentence: a new one, or the one at `at`.
pub(crate) fn sentence_dialog(s: &App, at: Option<usize>) -> El {
    let typed = s.typed("sentence").trim().to_owned();
    let fits = !typed.is_empty() && typed.chars().count() <= 300;
    crate::kit::dialog(
        s,
        &t(if at.is_some() {
            "win.sentence_change"
        } else {
            "win.sentence_new"
        }),
        [live_field(s, "sentence", &t("win.sentence"), |_, _, _| {})],
        [
            button(s, "dialog:ok", &t("win.ok"), "", fits, move |s, tx| {
                let typed = s.typed("sentence").trim().to_owned();
                // Its keys stay with it when it is written differently.
                let before = at.and_then(|at| s.phrases().get(at).cloned());
                let keys = before.map(|before| keys_of(s, &phrase_path(&before)).to_owned());
                let path = phrase_path(&typed);
                arrange(s, |all| match at.filter(|at| *at < all.len()) {
                    Some(at) => {
                        all[at] = typed;
                        at
                    }
                    None => {
                        all.push(typed);
                        all.len() - 1
                    }
                });
                if let Some(keys) = keys.filter(|keys| !keys.eq_ignore_ascii_case("none")) {
                    set_keys(s, &path, &keys);
                }
                s.close_dialog(tx);
            }),
            dialogs::cancel(s),
        ],
    )
}
