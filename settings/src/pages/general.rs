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
        _ if busy => {
            let part = s
                .opening
                .as_ref()
                .map(|opening| opening.done.load(Ordering::Relaxed));
            let words = match part {
                Some(part) if part > 0 => format!("{} {part} %", t("win.getting_text")),
                _ => t("win.getting_text"),
            };
            let stop = button(s, "stop-open", &t("win.cancel"), "", true, |s, _| {
                if let Some(opening) = &s.opening {
                    opening.stop.store(true, Ordering::Relaxed);
                }
                if phone() {
                    let body = json!({"action":"stop_open"});
                    s.act("stop-open", "platform-action", body, |_, _, _| {});
                }
            });
            top.child(line(words, theme().ink))
                .child(stop.hidden(s.opening.is_none()))
        }
        _ if s.is("record") => top.child(line(t("win.getting_text"), theme().ink)),
        _ => top.child(toggle(s, "general.read_on_open", "win.read_on_open", true).ml(8.0)),
    };
    let hint = |field: El| field.placeholder(t("win.text_hint"), theme().off);
    let (id, name) = ("text", t("win.text"));
    let text = area_with(s, (id, &name), &s.text, true, hint, |s, text, _| {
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
            match &s.transcript {
                Some(shown) => formats(s, shown.format),
                None => row().hidden(true),
            },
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
                        save(s, "save-audio", "reader-save-audio", s.plain_text())
                    },
                ),
                button(
                    s,
                    "save-text",
                    &t("win.save_text"),
                    "disk16",
                    ready && !s.is("save-text"),
                    |s, _| save(s, "save-text", "reader-save-text", s.text.clone()),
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

/// Plain text, or captions and times of the same words.
fn formats(s: &App, now: Format) -> El {
    let names =
        Format::ALL.map(|format| choice(format.id(), t(&format!("win.format_{}", format.id()))));
    let choose = combo(
        s,
        "general.transcript_format",
        &t("win.format"),
        &json!(now),
        names.to_vec(),
        true,
        |s, value, _| {
            s.show_as(serde_json::from_value(value.clone()).unwrap_or_default());
            s.set("general.transcript_format", value);
        },
    );
    labeled(&t("win.format"), true, choose).shrink_by(0.0)
}

pub fn speak(s: &mut App) {
    let body = json!({"action":"read_text","text":s.plain_text()});
    s.act("speak", "reader-action", body, |_, _, _| {});
}

fn save(s: &mut App, key: &'static str, operation: &'static str, text: String) {
    let format = s.transcript.as_ref().map(|shown| shown.format);
    let body = json!({"name":s.text_name,"text":text,"format":format.unwrap_or_default()});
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
    let all = [media::TEXT, media::IMAGES, media::AUDIO, media::VIDEO].concat();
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
    let opening = Opening::default();
    s.opening = Some(opening.clone());
    let (backend, post, path) = (s.backend.clone(), s.post.clone(), path.to_owned());
    std::thread::spawn(move || {
        let said = media::read(&backend, &path, |done| {
            opening.done.store((done * 100.0) as u32, Ordering::Relaxed);
            post.send(|_, _| {});
            !opening.stop.load(Ordering::Relaxed)
        });
        let said = said.map_err(|error| match error.is::<media::Stopped>() {
            true => String::new(),
            false => format!("{error:#}"),
        });
        post.send(move |s, _| s.opened(name, said, None));
    });
}

/// Windows records a shortcut as it is pressed. Elsewhere it is typed.
pub(crate) fn can_record_keys() -> bool {
    crate::platform::name() == "windows"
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
    let language = [combo(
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
    )];
    flow(
        s,
        [
            section(
                s,
                "win.theme",
                "palette",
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
                ["win.language", "win.starting"],
                section(s, "win.language", "book", language),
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

/// A recording that was turned into text, for the pictures of this page and its test.
pub fn sample_transcript(s: &mut App) {
    use smalltalkai::transcript::{Segment, Transcript, Word};
    let said = [
        (2.0, "Hang on a second, I'm typing."),
        (9.5, "The train to the city leaves at 10:05."),
        (25.0, "شكرا جزيلا، أراك غدا."),
    ];
    let segments = said.map(|(start, text)| {
        let words = text.split(' ').enumerate().map(|(at, word)| Word {
            word: word.into(),
            start: start + at as f64 * 0.4,
            end: start + at as f64 * 0.4 + 0.3,
        });
        let words: Vec<_> = words.collect();
        Segment {
            start,
            end: words[words.len() - 1].end,
            text: text.into(),
            words,
        }
    });
    s.show_transcript(Transcript::new(segments.into()));
}
