//! The list of words at the caret of the typing box, as in a code editor: Up and Down choose, Tab
//! takes, Esc hides it, and Ctrl+Space shows it at any time.
use crate::kit::*;
use crate::say::TEXT;
use crate::state::App;
use crate::still::row;
use crate::words::t;
use rune::{Align, Cx, El, Key, KeyEvent, Side, Tx};
use std::cell::Cell;

#[derive(Default)]
pub struct WordList {
    words: Vec<String>,
    open: bool,
    lit: usize,
    /// An arrow key chose one, so Enter takes it instead of speaking.
    chosen: bool,
    /// Where the word starts that Ctrl+Space was pressed for, and the one that Esc was pressed for.
    asked: Option<usize>,
    hidden: Option<usize>,
    /// Where the word starts that the list belongs to, and where it was opened. It stays there
    /// while the word grows.
    start: usize,
    place: Cell<Option<(usize, [f32; 4])>>,
}

/// Why the list may be shown by itself.
#[derive(Clone, Copy, PartialEq)]
pub enum Because {
    /// A word is being typed.
    Typing,
    /// The caret was put in a misspelled word.
    Mistake,
    Nothing,
}

impl WordList {
    /// New words for the word that starts at `start`.
    pub fn show(&mut self, words: Vec<String>, start: usize, why: Because, auto: bool) {
        if why == Because::Nothing || self.start != start {
            self.hidden = None;
        }
        let asked = self.asked == Some(start);
        let wanted = asked || why == Because::Mistake || (auto && why == Because::Typing);
        if self.words != words || self.start != start {
            (self.lit, self.chosen) = (0, false);
        }
        self.open = wanted && self.hidden.is_none() && !words.is_empty();
        if !self.open {
            self.place.set(None);
        }
        if !asked {
            self.asked = None;
        }
        self.start = start;
        self.words = words;
    }
    pub fn close(&mut self) {
        *self = Self::default();
    }
    pub fn word(&self, at: usize) -> Option<&String> {
        self.words.get(at)
    }
    #[cfg(test)]
    pub fn shown(&self) -> &[String] {
        if self.open {
            &self.words
        } else {
            &[]
        }
    }
    fn step(&mut self, down: bool) {
        let count = self.words.len();
        self.lit = (self.lit + if down { 1 } else { count - 1 }) % count;
        self.chosen = true;
    }
}

/// The keys of the list. The others go on to the box.
pub fn on_key(s: &mut App, event: &KeyEvent) -> bool {
    if event.is_command(' ') {
        let list = &mut s.typed_box.list;
        if list.open {
            list.close();
            return true;
        }
        let start = list.start;
        (list.asked, list.hidden) = (Some(start), None);
        s.offer();
        return true;
    }
    let list = &mut s.typed_box.list;
    if !list.open || event.mods.shift || event.mods.ctrl || event.mods.alt || event.mods.cmd {
        return false;
    }
    match event.key {
        Key::Up => list.step(false),
        Key::Down => list.step(true),
        Key::Tab => return s.take(s.typed_box.list.lit),
        Key::Enter if list.chosen => return s.take(s.typed_box.list.lit),
        Key::Escape => {
            (list.hidden, list.asked, list.open) = (Some(list.start), None, false);
        }
        _ => return false,
    }
    true
}

pub fn view(s: &App, cx: &mut Cx<App>) -> Option<El> {
    let list = &s.typed_box.list;
    let caret = cx.caret(TEXT);
    if !list.open {
        return None;
    }
    let rows = list.words.iter().enumerate().map(|(at, word)| {
        let lit = at == list.lit;
        option_row(&format!("say:word:{at}"), word, lit)
            .gap(24.0)
            .children(lit.then(|| line("Tab", WHITE)))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.take(at);
                tx.focus(TEXT, false);
            })
    });
    let body = list_frame()
        .key("say:words")
        .min_w(150.0)
        .role("listbox")
        .label(t("say.words"))
        .children(rows);
    // It moves only to another word or another line.
    let place = match (list.place.get(), caret) {
        (Some((start, old)), Some(now)) if start == list.start && old[1] == now[1] => Some(old),
        (_, now) => now,
    };
    list.place.set(place.map(|place| (list.start, place)));
    let body = match place {
        Some(place) => body.anchored_rect(place, Side::Bottom, Align::Start, 2.0),
        None => body.anchored(TEXT, Side::Bottom, Align::Start, 2.0),
    };
    Some(row().child(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;
    use serde_json::json;

    fn app() -> App {
        let mut s = App::new(None, None);
        s.write("a".into());
        s.offer();
        s.poll(&mut Tx::default());
        s.write(String::new());
        s
    }
    fn typed(s: &mut App, letters: &str) {
        for letter in letters.chars() {
            let before = s.text.clone();
            s.edit(TEXT).insert(&letter.to_string());
            s.text = s.edit(TEXT).text.clone();
            s.key_pressed(&before);
            s.offer();
        }
    }
    fn press(s: &mut App, key: Key) -> bool {
        let mods = Mods::default();
        on_key(s, &KeyEvent { key, mods })
    }

    #[test]
    fn a_word_is_chosen_like_in_a_code_editor() {
        let mut s = app();
        typed(&mut s, "I am hap");
        assert!(s.typed_box.list.shown().len() > 2);
        assert!(!press(&mut s, Key::Enter), "Enter speaks");
        assert!(press(&mut s, Key::Down) && press(&mut s, Key::Up) && press(&mut s, Key::Up));
        let last = s.typed_box.list.shown().last().unwrap().clone();
        assert!(press(&mut s, Key::Enter));
        assert_eq!(s.text, format!("I am {last} "));
        // Nothing is in the way before the next word.
        assert!(s.typed_box.list.shown().is_empty());
        assert!(!press(&mut s, Key::Up) && !press(&mut s, Key::Tab));
        typed(&mut s, "tomorr");
        assert!(press(&mut s, Key::Tab));
        assert!(s.text.ends_with(" tomorrow "));
    }

    #[test]
    fn the_list_can_be_hidden_and_asked_for() {
        let mut s = app();
        typed(&mut s, "he");
        assert!(press(&mut s, Key::Escape));
        typed(&mut s, "l");
        assert!(s.typed_box.list.shown().is_empty(), "hidden for this word");
        assert!(!press(&mut s, Key::Escape), "the next Esc is for the box");
        typed(&mut s, "p me");
        assert!(!s.typed_box.list.shown().is_empty());

        s.config["reading"]["say"]["suggest_words"] = json!(false);
        typed(&mut s, " no");
        assert!(s.typed_box.list.shown().is_empty());
        assert!(press(&mut s, Key::Command(' ')));
        assert!(!s.typed_box.list.shown().is_empty());
        typed(&mut s, "t");
        assert!(!s.typed_box.list.shown().is_empty(), "until the word ends");
        typed(&mut s, " y");
        assert!(s.typed_box.list.shown().is_empty());
        // Between words it offers the next one.
        typed(&mut s, " how are ");
        assert!(press(&mut s, Key::Command(' ')));
        assert_eq!(s.typed_box.list.shown()[0], "you");
        assert!(press(&mut s, Key::Command(' ')));
        assert!(s.typed_box.list.shown().is_empty());
    }
}
