//! The typing box: a small window that says what is typed into it. Everything happens in it: the
//! text, words to pick, whether the voice is being made or heard, and the part it is saying.
//! After Enter the keyboard goes back to the app you were in, and the box closes when it is done.
use crate::kit::*;
use crate::spelling::Speller;
use crate::state::{call, App};
use crate::still::{col, el, row, text};
use crate::word_list::{self, Because, WordList};
use crate::words::{t, with};
use crate::{interface_fonts, platform, window};
use rune::{
    AppSpec, CloseResponse, CpuFirst, Cx, Direction, El, Key, KeyEvent, Span, Titlebar, Tx,
    WindowOptions,
};
use serde_json::{json, Value};
use smalltalkai::words::{capital, is_arabic, typing, Words};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const APP_ID: &str = "ai.smalltalk.say";
const SIZE: (f32, f32) = (560.0, 286.0);
/// How many words are offered.
const OFFERED: usize = 4;
/// The key of the text, shared with the first page of Settings.
pub const TEXT: &str = "text";
/// So the last words can still be read before the box is gone.
const LINGER: Duration = Duration::from_millis(900);

/// What only the box needs to know.
#[derive(Default)]
pub struct Typed {
    /// The reader's status of this voice. Null before it was used.
    pub status: Value,
    /// What was said, for the Up key. Only while the box is open.
    said: Vec<String>,
    recalled: Option<usize>,
    pub words: [Option<Arc<Words>>; 2],
    loading: [bool; 2],
    pub list: WordList,
    pub speller: Speller,
    /// Whether the box has the keyboard. The thread that asks for the status reads it.
    front: Arc<AtomicBool>,
    watching: bool,
    /// Something was said, so the box closes when that is over.
    spoke: bool,
    /// The window to go back to.
    before: isize,
}

pub fn start(state_file: Option<std::path::PathBuf>, token: Option<String>) {
    let before = window::in_front();
    let first = cfg!(feature = "look") || platform::headless() || rune::single_instance(APP_ID);
    if !first {
        return;
    }
    // A missing voice is told in the box, not in a tooltip of this program.
    let _ = smalltalkai::reader::WARN.set(Box::new(|_| {}));
    app(move || {
        let mut s = App::new(state_file, token);
        s.dialog = None;
        s.typed_box.before = before;
        s
    })
    .run();
}

fn app(init: impl FnOnce() -> App + 'static) -> rune::App<App> {
    let fonts = interface_fonts();
    let family = if fonts.is_empty() { "" } else { "Tahoma" };
    let spec = AppSpec {
        min_size: Some((SIZE.0, 120.0)),
        fonts: Vec::leak(fonts),
        families: (family, family),
        scenes: SCENES,
        setup: Some(|s: &mut App, waker| {
            s.wake_with(waker);
            s.open_box();
        }),
        poll: Some(|s, _, tx| s.poll(tx)),
        ..AppSpec::without_init("SmallTalkAI", SIZE, view)
    };
    rune::App::new_with(spec, init)
        .cpu_first(CpuFirst::Only)
        .on_window(window::set_main)
        .window_options(
            WindowOptions::default()
                .always_on_top(true)
                .resizable(false),
        )
        .titlebar(Titlebar::new(TITLE).controls(false).own_frame(true))
        .app_id(APP_ID)
        .on_close_request(|s, _| {
            s.leave();
            CloseResponse::Close
        })
        .on_focus(|s, focused, tx| {
            s.typed_box.front.store(focused, Ordering::Relaxed);
            if focused {
                tx.focus(TEXT, false);
            } else {
                // Whatever is used next is found when it is needed.
                s.typed_box.before = 0;
            }
        })
}

impl App {
    /// Gets everything ready that the first words need, away from the window.
    fn open_box(&mut self) {
        self.edit(TEXT);
        self.offer();
        if platform::headless() {
            return;
        }
        self.run("say-prepare", Value::Null, |s, answer, _| match answer {
            Ok(_) => s.watch(),
            Err(problem) => s.fail(problem),
        });
    }

    /// Says the text, and gives the keyboard back unless the box stays open.
    fn speak_typed(&mut self, tx: &mut Tx) {
        self.fix_last();
        let said = self.text.trim().to_owned();
        if said.is_empty() {
            return;
        }
        self.write(String::new());
        self.say_now(said, tx);
    }
    fn say_now(&mut self, said: String, tx: &mut Tx) {
        self.say(String::new());
        self.typed_box.said.retain(|before| *before != said);
        self.typed_box.said.push(said.clone());
        self.typed_box.recalled = None;
        self.typed_box.spoke = true;
        self.typed_box.list.close();
        let body = json!({"text":said});
        self.run("say", body, move |s, answer, tx| match answer {
            Ok(_) => s.watch(),
            Err(problem) => {
                s.typed_box.spoke = false;
                s.fail(problem);
                // What was typed is not lost.
                if s.text.is_empty() {
                    s.write(said);
                }
                tx.focus(TEXT, false);
            }
        });
        self.offer();
        if !self.flag("reading.say.keep_open") {
            window::go_back(self.typed_box.before, tx);
        }
    }
    fn hush(&mut self) {
        self.typed_box.spoke = false;
        self.run("say-stop", Value::Null, |s, answer, _| {
            if let Err(problem) = answer {
                s.fail(problem);
            }
        });
    }
    fn talking(&self) -> bool {
        self.typed_box.spoke || self.typed_box.status["speaking"] == true
    }

    /// Follows the voice until it is silent. Nothing asks while nothing happens.
    fn watch(&mut self) {
        if std::mem::replace(&mut self.typed_box.watching, true) || platform::headless() {
            return;
        }
        let (backend, post) = (self.backend.clone(), self.post.clone());
        let front = Arc::clone(&self.typed_box.front);
        std::thread::spawn(move || {
            let mut shown = Value::Null;
            loop {
                let body = json!({"watched": front.load(Ordering::Relaxed)});
                let status = match call(&backend, "say-status", body) {
                    Ok(status) => status,
                    Err(problem) => {
                        post.send(move |s, _| {
                            s.typed_box.watching = false;
                            s.typed_box.spoke = false;
                            s.typed_box.status = Value::Null;
                            s.fail(format!("{problem:#}"));
                        });
                        return;
                    }
                };
                let phase = status["activity"]["phase"].as_str().unwrap_or("idle");
                let busy = status["speaking"] == true || !matches!(phase, "idle" | "error");
                let changed = status != shown;
                shown.clone_from(&status);
                let open = !changed && busy
                    || post.send(move |s, tx| {
                        s.typed_box.status = status;
                        if !busy {
                            s.typed_box.watching = false;
                            s.quiet(tx);
                        }
                    });
                if !busy || !open {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    }
    /// The voice has finished: the box goes too, unless it is still needed.
    fn quiet(&mut self, _: &mut Tx) {
        let spoke = std::mem::take(&mut self.typed_box.spoke);
        if !spoke || self.flag("reading.say.keep_open") || self.trouble().is_some() {
            return;
        }
        let post = self.post.clone();
        std::thread::spawn(move || {
            std::thread::sleep(LINGER);
            post.send(|s, tx| {
                let used = s.talking() || !s.text.trim().is_empty();
                if !used && !s.flag("reading.say.keep_open") {
                    s.leave();
                    tx.close_window();
                }
            })
        });
    }
    /// What went wrong: in plain words, and in full for those who look for it.
    fn trouble(&self) -> Option<(String, String)> {
        let told = self.status.1.then(|| self.status.0.clone());
        if let Some(problem) = told {
            // What the app says itself is short. The rest comes from the parts below it.
            let problem = t(&problem);
            let plain = problem.chars().count() <= 140 && !problem.contains(['_', '\\']);
            let words = if plain {
                problem.clone()
            } else {
                t("say.failed")
            };
            return Some((words, problem));
        }
        let status = &self.typed_box.status;
        let problem = match status["output_problem"].as_str().unwrap_or_default() {
            "" if status["activity"]["phase"] == "error" => "say.failed",
            "" => return None,
            problem => problem,
        };
        Some((t(problem), t(problem)))
    }

    /// The text up to the caret, which is what the offered words continue.
    pub fn before_caret(&self) -> String {
        let edits = self.edits.borrow();
        edits.get(TEXT).map_or_else(String::new, |edit| {
            let (from, to) = edit.range();
            if from == to {
                edit.text[..to].to_owned()
            } else {
                String::new()
            }
        })
    }
    /// Finds the words to offer. The list of a language is read when its letters are first typed.
    pub fn offer(&mut self) {
        self.look_for_mistakes();
        let before = self.before_caret();
        let arabic = before
            .chars()
            .rev()
            .find(|c| c.is_alphabetic())
            .map_or_else(crate::words::arabic, is_arabic);
        let which = usize::from(arabic);
        if self.load_words(which) {
            let Some(words) = &self.typed_box.words[which] else {
                return;
            };
            let auto = self.flag("reading.say.suggest_words");
            let written = self.just_written();
            let mistake = self.typed_box.speller.at(&self.text, before.len());
            if let Some(mistake) = mistake.filter(|_| !before.is_empty()) {
                let typed = &self.text[mistake.at.clone()];
                let mut offered =
                    words.suggest(typed, words.behind(&self.text[..mistake.at.start]), OFFERED);
                offered.retain(|word| *word != mistake.meant);
                offered.insert(0, mistake.meant.clone());
                offered.truncate(OFFERED);
                let why = if written {
                    Because::Typing
                } else {
                    Because::Mistake
                };
                let start = mistake.at.start;
                self.typed_box.list.show(offered, start, why, auto);
                return;
            }
            let mut offered = words.after(&before, OFFERED);
            let starts = before.trim_end().is_empty()
                || before
                    .trim_end()
                    .ends_with(['.', '!', '?', '\u{61f}', '\u{2026}']);
            if starts && typing(&before).is_empty() {
                offered = offered.iter().map(|word| capital(word)).collect();
            }
            let start = before.len() - typing(&before).len();
            let why = if written && start < before.len() {
                Because::Typing
            } else {
                Because::Nothing
            };
            self.typed_box.list.show(offered, start, why, auto);
        }
    }
    /// Whether the words of a language are there. If not, they are read, and `offer` runs again.
    pub fn load_words(&mut self, which: usize) -> bool {
        if self.typed_box.words[which].is_some() {
            return true;
        }
        if std::mem::replace(&mut self.typed_box.loading[which], true) {
            return false;
        }
        let post = self.post.clone();
        let load = move || {
            let words = smalltalkai::words::folder()
                .and_then(|folder| Words::load(&folder, ["en", "ar"][which]).ok());
            post.send(move |s, _| {
                if let Some(words) = words {
                    s.typed_box.words[which] = Some(Arc::new(words));
                    s.offer();
                }
            });
        };
        if platform::headless() {
            load();
        } else {
            std::thread::spawn(load);
        }
        false
    }
    /// Puts an offered word where the typed part of it is.
    pub fn take(&mut self, which: usize) -> bool {
        let Some(word) = self.typed_box.list.word(which).cloned() else {
            return false;
        };
        let before = self.before_caret();
        let mistake = self.typed_box.speller.at(&self.text, before.len());
        let place = mistake.map(|mistake| mistake.at.clone());
        let edit = self.edit(TEXT);
        if let Some(place) = place.filter(|_| !before.is_empty()) {
            edit.set_selection(place.start, place.end);
            edit.insert(&word);
        } else {
            edit.set_selection(before.len() - typing(&before).len(), before.len());
            edit.insert(&format!("{word} "));
        }
        self.text = edit.text.clone();
        self.typed_box.list.close();
        self.offer();
        true
    }
    /// Up and Down go through what was said, like in a terminal.
    fn recall(&mut self, back: bool) -> bool {
        let count = self.typed_box.said.len();
        let now = self.typed_box.recalled;
        // Someone who is writing moves the caret with these keys.
        if count == 0 || (now.is_none() && !(back && self.text.is_empty())) {
            return false;
        }
        let next = match (now, back) {
            (None, _) => Some(count - 1),
            (Some(at), true) => Some(at.saturating_sub(1)),
            (Some(at), false) => (at + 1 < count).then_some(at + 1),
        };
        self.typed_box.recalled = next;
        self.write(next.map_or_else(String::new, |at| self.typed_box.said[at].clone()));
        let end = self.text.len();
        self.edit(TEXT).set_selection(end, end);
        self.offer();
        true
    }
}

/// These keys only count while the box has the keyboard, so they take nothing from other apps.
fn on_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let writing = s.typing.as_deref() == Some(TEXT);
    if writing && word_list::on_key(s, event) {
        return true;
    }
    match &event.key {
        Key::Enter if writing && !event.mods.shift => {
            s.speak_typed(tx);
            true
        }
        Key::Escape => {
            if s.talking() {
                s.hush();
            } else {
                s.leave();
                tx.close_window();
            }
            true
        }
        Key::Backspace if writing => s.bring_back(),
        Key::Up if writing => s.recall(true),
        Key::Down if writing => s.recall(false),
        Key::Command(digit) => {
            let phrase = digit
                .to_digit(10)
                .and_then(|n| (n as usize).checked_sub(1))
                .and_then(|at| s.phrases().into_iter().nth(at));
            phrase.is_some_and(|phrase| {
                s.say_now(phrase, tx);
                true
            })
        }
        _ => false,
    }
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    crate::prepare(s, cx);
    set_narrow(false);
    set_room(400.0);
    let (w, h) = cx.window_size();
    if let Some([_, wanted]) = cx.layout_size("box") {
        if (wanted - h).abs() > 0.9 {
            s.post.send(move |_, _| window::resize_main((w, wanted)));
        }
    }
    let marked = |field: El| {
        field
            .text_decorations(s.red_lines())
            .on_input_selection(|s: &mut App, _: &mut Tx| s.caret_moved())
    };
    let label = t("say.text");
    let writing = area_with(s, (TEXT, &label), &s.text, true, marked, |s, text, _| {
        let before = std::mem::replace(&mut s.text, text);
        s.typed_box.recalled = None;
        s.key_pressed(&before);
        s.offer();
    })
    .h(66.0);
    let body = col()
        .w_full()
        .px(10.0)
        .pt(6.0)
        .pb(10.0)
        .gap(7.0)
        .child(writing)
        .child(voice(s))
        .child(buttons(s))
        .child(phrases(s));
    col()
        .size(w, h)
        .dir(direction())
        .child(bevel(Edge::Raised, theme().face))
        .child(
            col()
                .key("box")
                .w_full()
                .child(head(s))
                .child(body)
                .on_key_preview(on_key),
        )
        .children(word_list::view(s, cx))
        .instant_changes()
}

fn head(s: &App) -> El {
    let bar = row()
        .w_full()
        .h(22.0)
        .grow(1.0)
        .px(4.0)
        .gap(6.0)
        .items_center()
        .fill(theme().blue)
        .window_drag()
        .child(icon("small", 18.0))
        .child(bold(t("menu.say"), WHITE).grow(1.0))
        .child(tiny(
            s,
            "say:close",
            &t("win.close"),
            (20.0, 18.0),
            CLOSE,
            |s, tx| {
                s.leave();
                tx.close_window();
            },
        ));
    row()
        .w_full()
        .h(TITLE)
        .padding(3.0)
        .shrink_by(0.0)
        .child(bar)
}

/// What the voice is doing, in words and as bars, and the part it is saying.
fn voice(s: &App) -> El {
    let th = theme();
    let status = &s.typed_box.status;
    let phase = status["activity"]["phase"].as_str().unwrap_or("idle");
    let heard = matches!(phase, "reading" | "playing");
    let flat = smalltalkai::capture::overlay::waveform_for_level(0.0);
    let trouble = s.trouble();
    let (bars, mut words) = match &trouble {
        Some((problem, _)) => (String::new(), problem.clone()),
        _ if heard => (
            status["waveform"].as_str().unwrap_or_default().to_owned(),
            t("say.speaking"),
        ),
        _ if phase != "idle" => (
            String::new(),
            t(status["activity"]["message_id"]
                .as_str()
                .unwrap_or("reader.preparing")),
        ),
        _ if s.talking() => (String::new(), t("reader.preparing")),
        _ => (String::new(), t("say.ready")),
    };
    if let Some(total) = status["chunk_total"]
        .as_u64()
        .filter(|total| heard && *total > 1)
    {
        let now = status["chunk"].as_u64().unwrap_or(0) + 1;
        words = with(
            "say.part",
            &[
                ("now", &now.min(total).to_string()),
                ("total", &total.to_string()),
            ],
        );
    }
    let waiting = status["waiting"].as_u64().filter(|count| *count > 0);
    // What to press, while there is nothing else to tell.
    let idle = phase == "idle" && !s.talking() && trouble.is_none();
    // Another app gets the keys while it has the keyboard.
    let esc = s.talking() && s.typed_box.front.load(Ordering::Relaxed);
    let saying = (s.talking() && trouble.is_none()).then(|| said_now(status));
    col()
        .w_full()
        .min_h(78.0)
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .child(bevel(Edge::Sunken, th.field))
        .child(
            row()
                .w_full()
                .min_h(16.0)
                .gap(10.0)
                .items_center()
                .child(wave(if bars.is_empty() { &flat } else { &bars }))
                .child(if trouble.is_some() {
                    note(words).grow(1.0).w(0.0).help(
                        trouble
                            .as_ref()
                            .map_or_else(String::new, |(_, all)| all.clone()),
                    )
                } else {
                    bold(words, th.ink).grow(1.0)
                })
                .children(
                    waiting.map(|count| {
                        plain_note(with("say.waiting", &[("count", &count.to_string())]))
                    }),
                )
                .children(esc.then(|| plain_note(t("say.stop_key"))))
                .role("status"),
        )
        .children(idle.then(|| faint(t("say.keys"))))
        .children(
            saying
                .filter(|(words, _)| !words.is_empty())
                .map(|(words, part)| {
                    let mut mark = Span::new(part.start, part.end);
                    mark.bg = Some(th.blue);
                    mark.color = Some(WHITE);
                    let way = if words
                        .chars()
                        .find(|c| c.is_alphabetic())
                        .is_some_and(is_arabic)
                    {
                        Direction::Rtl
                    } else {
                        Direction::Ltr
                    };
                    text(words)
                        .font(font(false))
                        .color(th.ink)
                        .wrap()
                        .w_full()
                        .spans(vec![mark])
                        .dir(way)
                }),
        )
}

fn plain_note(words: String) -> El {
    line(words, theme().off)
}

/// The text that is being said, around the part that is heard now, and where that part is.
fn said_now(status: &Value) -> (String, std::ops::Range<usize>) {
    /// Longer texts are cut, so the box stays small.
    const AROUND: usize = 160;
    let plain = |value: &Value| {
        let words = value.as_str().unwrap_or_default().split_whitespace();
        words.collect::<Vec<_>>().join(" ")
    };
    let (all, part) = (plain(&status["text"]), plain(&status["chunk_text"]));
    if part.is_empty() {
        return (all.chars().take(2 * AROUND).collect(), 0..0);
    }
    // The same words can be there twice; the right ones are about as far in as the part is.
    let share = status["chunk"].as_f64().unwrap_or(0.0)
        / status["chunk_total"].as_f64().unwrap_or(1.0).max(1.0);
    let about = (all.len() as f64 * share) as usize;
    let Some(from) = all
        .match_indices(&part)
        .map(|(at, _)| at)
        .min_by_key(|at| at.abs_diff(about))
    else {
        // The voice may say something else than was written, such as a number in words.
        let end = part.len();
        return (part, 0..end);
    };
    let to = from + part.len();
    let start = all[..from]
        .char_indices()
        .rev()
        .take(AROUND)
        .last()
        .map_or(from, |(at, _)| at);
    let end = all[to..]
        .char_indices()
        .nth(AROUND)
        .map_or(all.len(), |(at, _)| to + at);
    let before = if start > 0 { "\u{2026}" } else { "" };
    let after = if end < all.len() { "\u{2026}" } else { "" };
    let move_by = |at: usize| at - start + before.len();
    (
        format!("{before}{}{after}", &all[start..end]),
        move_by(from)..move_by(to),
    )
}

fn buttons(s: &App) -> El {
    let ready = !s.text.trim().is_empty();
    bar([
        button(
            s,
            "say:speak",
            &t("say.speak"),
            "sound16",
            ready,
            |s, tx| s.speak_typed(tx),
        ),
        button(
            s,
            "say:stop",
            &t("win.stop"),
            // Red while there is something to stop.
            if s.talking() { "halt16" } else { "stop16" },
            s.talking(),
            |s, tx| {
                s.hush();
                tx.focus(TEXT, false);
            },
        ),
        el().grow(1.0),
        check(
            "say:keep",
            &t("say.keep_open"),
            s.flag("reading.say.keep_open"),
            true,
            |s, on, tx| {
                s.set("reading.say.keep_open", json!(on));
                tx.focus(TEXT, false);
            },
        ),
    ])
}

/// Sentences for one press. The typed text can become one.
fn phrases(s: &App) -> El {
    /// The rest is in Settings; more would hide what is behind the box.
    const SHOWN: usize = 6;
    let all = s.phrases();
    let shown = all.into_iter().take(SHOWN).enumerate().map(|(at, phrase)| {
        let mut short: String = phrase.chars().take(28).collect();
        if short.len() < phrase.len() {
            short.push('\u{2026}');
        }
        let id = format!("say:phrase:{at}");
        low_button(s, &id, (&short, &phrase.clone()), true, move |s, tx| {
            s.say_now(phrase.clone(), tx)
        })
    });
    let typed = s.text.trim().to_owned();
    let fits = !typed.is_empty() && typed.chars().count() <= 300;
    bar(shown).child(low_button(
        s,
        "say:save",
        (&t("say.save_phrase"), &t("say.save_phrase")),
        fits,
        move |s, tx| {
            let mut own = s.phrases();
            own.retain(|phrase| *phrase != typed);
            own.push(typed.clone());
            own.drain(..own.len().saturating_sub(50));
            s.set("reading.say.phrases", json!(own));
            tx.focus(TEXT, false);
        },
    ))
}

static SCENES: &[(&str, fn(&mut App))] = &[
    ("ready", |s| s.write(String::new())),
    ("typing", |s| {
        s.write("How are y".into());
        s.edit(TEXT).set_selection(9, 9);
        s.key_pressed("How are ");
        s.offer();
    }),
    ("mistake", |s| {
        s.write("I will recieve it tommorow, ok".into());
        s.edit(TEXT).set_selection(10, 10);
        s.offer();
    }),
    ("speaking", |s| {
        s.typed_box.status = json!({
            "speaking": true, "waiting": 1, "chunk": 1, "chunk_total": 3,
            "text": "One moment, I'm typing. I can hear you well. My microphone is off.",
            "chunk_text": "I can hear you well.", "waveform": "\u{2582}\u{2583}\u{2585}\u{2586}\u{2587}\u{2587}\u{2586}\u{2585}\u{2583}\u{2582}",
            "activity": {"phase": "reading", "message_id": "reader.phase.reading"},
        });
    }),
    ("making", |s| {
        s.typed_box.status = json!({
            "speaking": true, "waiting": 0, "text": "One moment, I'm typing.",
            "activity": {"phase": "synthesizing", "message_id": "reader.phase.synthesizing"},
        });
    }),
    ("trouble", |s| s.fail(t("say.failed"))),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_part_that_is_heard_is_marked_in_the_text() {
        let marked = |status: Value| {
            let (words, part) = said_now(&status);
            words[part].to_owned()
        };
        let text = "Yes.  I hear you.\nYes. Bye.";
        for (chunk, part) in ["Yes.", "I hear you.", "Yes.", "Bye."]
            .into_iter()
            .enumerate()
        {
            let status = json!({"text":text,"chunk_text":part,"chunk":chunk,"chunk_total":4});
            assert_eq!(marked(status.clone()), part);
            let at = said_now(&status).1.start;
            assert_eq!(at > 10, chunk > 1, "{chunk}");
        }
        // Said differently than written, and a long text in Arabic that must be cut.
        assert_eq!(
            marked(json!({"text":"I am 5","chunk_text":"I am five"})),
            "I am five"
        );
        let long = "مرحبا بكم جميعا. ".repeat(80);
        let (words, part) = said_now(
            &json!({"text":long,"chunk_text":"مرحبا بكم جميعا.","chunk":40,"chunk_total":80}),
        );
        assert_eq!(&words[part], "مرحبا بكم جميعا.");
        assert!(
            words.chars().count() < 400
                && words.starts_with('\u{2026}')
                && words.ends_with('\u{2026}')
        );
    }

    #[test]
    fn offered_words_replace_what_is_typed_of_them() {
        let mut s = App::new(None, None);
        let mut tx = Tx::default();
        s.write("I am hap and so on".into());
        s.edit(TEXT).set_selection(8, 8);
        s.offer();
        s.poll(&mut tx);
        assert!(s.typed_box.list.word(OFFERED - 1).is_some());
        let at = (0..OFFERED).find(|at| {
            s.typed_box
                .list
                .word(*at)
                .is_some_and(|word| word == "happy")
        });
        assert!(s.take(at.expect("happy is offered")));
        assert_eq!(s.text, "I am happy and so on");
        // A selection is not a word being typed.
        s.edit(TEXT).set_selection(0, 4);
        assert_eq!(s.before_caret(), "");
    }

    #[test]
    fn up_brings_back_what_was_said_but_not_while_writing() {
        let mut s = App::new(None, None);
        assert!(!s.recall(true));
        s.typed_box.said = vec!["one".into(), "two".into()];
        s.write("draft".into());
        assert!(!s.recall(true));
        s.write(String::new());
        assert!(s.recall(true) && s.text == "two");
        assert!(s.recall(true) && s.text == "one");
        assert!(s.recall(false) && s.text == "two");
        assert!(s.recall(false) && s.text.is_empty());
        assert!(!s.recall(false));
    }
}
