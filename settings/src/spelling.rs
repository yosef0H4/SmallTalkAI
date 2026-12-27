//! Misspelled words in the typing box: a red line under them, or the likely word instead.
use crate::kit::hx;
use crate::say::TEXT;
use crate::state::App;
use rune::TextDecoration;
use smalltalkai::common::colors::RED;
use smalltalkai::words::{fold, is_arabic, words_in, Behind, Words};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// A word that looks misspelled, and what was probably meant.
#[derive(Debug, Clone, PartialEq)]
pub struct Mistake {
    pub at: Range<usize>,
    pub meant: String,
}
#[derive(Default)]
pub struct Speller {
    /// What each word was probably meant to be. Looking for it takes a while, so it is remembered.
    known: HashMap<(String, Behind), Option<String>>,
    /// Words that were brought back after a fix.
    kept: HashSet<String>,
    /// The mistakes of `text`.
    mistakes: Vec<Mistake>,
    text: String,
    /// Where the caret was after the last key. A word that is still being written is not wrong yet.
    writing: Option<usize>,
    /// The word before the caret was fixed: where the caret is, what was typed and what is there.
    fixed: Option<(usize, String, String)>,
}

impl Speller {
    /// More than anyone types into the box before closing it.
    const MOST: usize = 2000;
    fn meant(&mut self, words: &Words, text: &str, at: Range<usize>) -> Option<String> {
        let typed = &text[at.clone()];
        if self.kept.contains(typed) {
            return None;
        }
        let key = (typed.to_owned(), words.behind(&text[..at.start]));
        if self.known.len() > Self::MOST {
            self.known.clear();
        }
        let find = || words.correct(typed, key.1);
        if let Some(known) = self.known.get(&key) {
            return known.clone();
        }
        let meant = find();
        self.known.insert(key, meant.clone());
        meant
    }
    /// The mistake around `caret`, if these are the mistakes of `text`.
    pub fn at(&self, text: &str, caret: usize) -> Option<&Mistake> {
        let mut all = self.mistakes.iter().filter(|_| self.text == text);
        all.find(|mistake| (mistake.at.start..=mistake.at.end).contains(&caret))
    }
}

fn language(word: &str) -> usize {
    usize::from(word.chars().any(is_arabic))
}

impl App {
    fn words_for(&mut self, word: &str) -> Option<Arc<Words>> {
        let which = language(word);
        self.load_words(which);
        self.typed_box.words[which].clone()
    }
    fn caret(&self) -> Option<usize> {
        let edits = self.edits.borrow();
        let (from, to) = edits.get(TEXT)?.range();
        (from == to).then_some(to)
    }
    /// Whether the caret is where the last key left it.
    pub fn just_written(&self) -> bool {
        let writing = self.typed_box.speller.writing;
        writing.is_some() && writing == self.caret()
    }
    /// The caret was put somewhere else, by a click or a key.
    pub fn caret_moved(&mut self) {
        if !self.just_written() {
            self.typed_box.speller.writing = None;
            self.offer();
        }
    }
    /// Finds the words that get a red line.
    pub fn look_for_mistakes(&mut self) {
        let text = self.text.clone();
        let caret = self.caret();
        let mut mistakes = Vec::new();
        if self.str("reading.say.spelling") == "mark" {
            for at in words_in(&text) {
                let writing = self.typed_box.speller.writing;
                if writing.is_some() && writing == caret && writing == Some(at.end) {
                    continue;
                }
                let Some(words) = self.words_for(&text[at.clone()]) else {
                    continue;
                };
                let meant = self.typed_box.speller.meant(&words, &text, at.clone());
                // A missing capital is not heard.
                if let Some(meant) = meant.filter(|meant| fold(meant) != fold(&text[at.clone()])) {
                    mistakes.push(Mistake { at, meant });
                }
            }
        }
        self.typed_box.speller.mistakes = mistakes;
        self.typed_box.speller.text = text;
    }
    pub fn red_lines(&self) -> Vec<TextDecoration> {
        let speller = &self.typed_box.speller;
        let mistakes = speller
            .mistakes
            .iter()
            .filter(|_| speller.text == self.text);
        mistakes
            .map(|mistake| {
                TextDecoration::underline(mistake.at.clone())
                    .wavy()
                    .color(hx(RED))
            })
            .collect()
    }

    /// The text was `before` and a key changed it.
    pub fn key_pressed(&mut self, before: &str) {
        let caret = self.caret();
        self.typed_box.speller.writing = caret;
        self.typed_box.speller.fixed = None;
        let Some(caret) = caret else { return };
        let Some(space) = self.text[..caret].chars().next_back() else {
            return;
        };
        // Only a space that was just typed. Undo brings one back too, but with another word.
        let start = caret - space.len_utf8();
        let grew = before.get(..start) == Some(&self.text[..start])
            && before.get(start..) == Some(&self.text[caret..]);
        if space.is_whitespace() && grew {
            self.fix(start);
        }
    }
    /// The last word has no space after it when the text is said.
    pub fn fix_last(&mut self) {
        self.fix(self.text.len());
    }
    /// Fixes the word that ends at `end`, or before the punctuation there.
    fn fix(&mut self, end: usize) {
        if self.str("reading.say.spelling") != "fix" {
            return;
        }
        let text = self.text.clone();
        // The space at the end decides what is a word, as in "example.com ".
        let Some(at) = words_in(&text).into_iter().rfind(|at| at.end <= end) else {
            return;
        };
        if text[at.end..end]
            .chars()
            .any(|c| c.is_whitespace() || c.is_alphanumeric())
        {
            return;
        }
        let typed = text[at.clone()].to_owned();
        let Some(words) = self.words_for(&typed) else {
            return;
        };
        let Some(meant) = self.typed_box.speller.meant(&words, &text, at.clone()) else {
            return;
        };
        let caret = self.caret().unwrap_or(text.len());
        let edit = self.edit(TEXT);
        edit.set_selection(at.start, at.end);
        edit.insert(&meant);
        let caret = (caret + meant.len()).saturating_sub(typed.len());
        edit.set_selection(caret, caret);
        self.text = edit.text.clone();
        self.typed_box.speller.writing = Some(caret);
        self.typed_box.speller.fixed = Some((caret, typed, meant));
    }
    /// Backspace right after a fix brings back what was typed, and it is not fixed again.
    pub fn bring_back(&mut self) -> bool {
        let Some((caret, typed, meant)) = self.typed_box.speller.fixed.take() else {
            return false;
        };
        let there = self.text.get(..caret).and_then(|text| text.rfind(&meant));
        let (Some(start), true) = (there, self.caret() == Some(caret)) else {
            return false;
        };
        let tail = self.text[start + meant.len()..caret].trim_end().to_owned();
        let edit = self.edit(TEXT);
        edit.set_selection(start, caret);
        edit.insert(&format!("{typed}{tail}"));
        self.text = edit.text.clone();
        self.typed_box.speller.writing = self.caret();
        self.typed_box.speller.kept.insert(typed);
        self.offer();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Tx;
    use serde_json::json;

    fn app(spelling: &str) -> App {
        let mut s = App::new(None, None);
        s.config["reading"]["say"]["spelling"] = json!(spelling);
        s.write(String::new());
        // The words are read when the first letters come.
        for letters in ["a", "\u{627}"] {
            s.write(letters.into());
            s.offer();
            s.poll(&mut Tx::default());
        }
        s.write(String::new());
        assert!(s.typed_box.words.iter().all(Option::is_some));
        s
    }
    fn press(s: &mut App, keys: &str) {
        for key in keys.chars() {
            let before = s.text.clone();
            if key == '<' {
                if s.bring_back() {
                    continue;
                }
                let end = s.edit(TEXT).range().1;
                s.edit(TEXT).set_selection(end - 1, end);
                s.edit(TEXT).insert("");
            } else {
                s.edit(TEXT).insert(&key.to_string());
            }
            s.text = s.edit(TEXT).text.clone();
            s.key_pressed(&before);
            s.offer();
        }
    }
    fn marked(s: &App) -> Vec<&str> {
        let mistakes = s.typed_box.speller.mistakes.iter();
        mistakes
            .map(|mistake| &s.text[mistake.at.clone()])
            .collect()
    }

    #[test]
    fn mistakes_get_a_line_but_nothing_changes() {
        let mut s = app("mark");
        press(&mut s, "hmm teh");
        assert!(marked(&s).is_empty(), "it is still being written");
        press(&mut s, " cat, nooo lol recieve");
        assert_eq!(marked(&s), ["teh"]);
        press(&mut s, ". \u{644}\u{627}\u{643}\u{646} ");
        assert_eq!(
            marked(&s),
            ["teh", "recieve", "\u{644}\u{627}\u{643}\u{646}"]
        );
        assert_eq!(s.red_lines().len(), 3);
        assert!(s.text.starts_with("hmm teh cat, nooo lol recieve. "));
        // With the caret in a wrong word, the right one is the first to pick.
        s.edit(TEXT).set_selection(5, 5);
        s.offer();
        assert!(s.take(0));
        assert!(s.text.starts_with("hmm the cat, "), "{}", s.text);
        assert_eq!(marked(&s).len(), 2);
    }

    #[test]
    fn mistakes_are_fixed_and_can_be_brought_back() {
        let mut s = app("fix");
        press(&mut s, "Teh cat, lol. becuase! ");
        assert_eq!(s.text, "The cat, lol. because! ");
        press(&mut s, "<");
        assert_eq!(s.text, "The cat, lol. becuase!");
        press(&mut s, " yes ");
        assert_eq!(s.text, "The cat, lol. becuase! yes ");
        press(&mut s, "see githb.com helli");
        s.fix_last();
        assert!(s.text.ends_with("see githb.com hello"), "{}", s.text);
        assert!(marked(&s).is_empty());
        // In the middle of a text, the caret stays behind the space.
        s.write("I now".into());
        s.edit(TEXT).set_selection(2, 2);
        press(&mut s, "beleive ");
        assert_eq!(s.text, "I believe now");
        assert_eq!(s.caret(), Some(10));
        // Undo gives back what was typed.
        let before = s.text.clone();
        s.edit(TEXT).undo();
        s.text = s.edit(TEXT).text.clone();
        s.key_pressed(&before);
        assert!(!s.text.contains("believe"), "{}", s.text);
    }

    #[test]
    fn off_leaves_every_word_alone() {
        let mut s = app("off");
        press(&mut s, "teh cat ");
        s.fix_last();
        assert_eq!(s.text, "teh cat ");
        assert!(marked(&s).is_empty() && s.red_lines().is_empty());
    }
}
