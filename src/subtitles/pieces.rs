//! Cuts what the user is saying into pieces that another voice can already say, for live talking.
//!
//! A piece ends with a sentence, a part of one, a short pause, or after a few words. The last word
//! waits until the next one or a pause, as the model may still be writing it.
use super::live::{is_unspaced, words};
use std::time::{Duration, Instant};

/// A pause this long means that no more words belong to the piece.
const PAUSE: Duration = Duration::from_millis(300);
/// The model writes the last words a moment after they were said.
const SETTLED: Duration = Duration::from_millis(150);
/// Without any pause, a piece ends after this long or this many words.
const LONGEST: Duration = Duration::from_millis(1_800);
const MANY: usize = 6;
/// A part before a comma is said alone from this length.
const PART: (usize, usize) = (3, 10);

const SENTENCE_ENDS: [char; 7] = ['.', '!', '?', '\u{61f}', '\u{3002}', '\u{ff01}', '\u{ff1f}'];
const PART_ENDS: [char; 7] = [',', ';', ':', '\u{60c}', '\u{61b}', '\u{3001}', '\u{ff0c}'];
/// A piece that ends with one of these sounds cut off.
const LEADS_ON: [&str; 26] = [
    "a", "an", "and", "are", "as", "at", "because", "but", "for", "from", "i", "if", "in", "is",
    "my", "not", "of", "on", "or", "so", "that", "the", "to", "was", "with", "your",
];
const NOT_WORDS: [&str; 6] = ["uh", "uhh", "uhm", "um", "umm", "erm"];

#[derive(Default)]
pub struct Pieces {
    waiting: String,
    /// When the first waiting word came, and the last.
    first: Option<Instant>,
    last: Option<Instant>,
    /// The end of a word that was already said must not be said as a word.
    finished: bool,
}

fn plain(word: &str) -> String {
    let letters = word.chars().filter(|letter| letter.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

impl Pieces {
    /// Adds words as the model wrote them, with their spaces.
    pub fn add(&mut self, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        let mut text = text;
        if std::mem::take(&mut self.finished) && text.starts_with(char::is_alphanumeric) {
            let unspaced = text.starts_with(is_unspaced);
            if !unspaced {
                let end = text.find(char::is_whitespace).unwrap_or(text.len());
                text = &text[end..];
            }
        }
        if text.trim().is_empty() && self.waiting.is_empty() {
            return;
        }
        self.waiting.push_str(text);
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    pub fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The next piece, if there is one by now. `quiet` is how long nobody has been speaking, and
    /// `ended` whether the model finished the line.
    pub fn take(&mut self, now: Instant, quiet: Duration, ended: bool) -> Option<String> {
        if ended {
            // What comes next is a new word, with or without a space.
            self.finished = false;
        }
        let since = |then: Option<Instant>| then.map_or(Duration::ZERO, |then| now - then);
        let all = words(&self.waiting);
        if all.is_empty() {
            return None;
        }
        let paused = ended || (quiet >= PAUSE && since(self.last) >= SETTLED);
        let count = if paused {
            all.len()
        } else {
            Self::ready(&all[..all.len() - 1], since(self.first))
        };
        if count == 0 {
            return None;
        }
        self.finished = paused && !ended;
        self.waiting = all[count..].concat();
        self.first = (count < all.len()).then_some(now);
        let said: String = all[..count]
            .iter()
            .filter(|word| !NOT_WORDS.contains(&plain(word).as_str()))
            .map(String::as_str)
            .collect();
        let said = said.trim();
        said.contains(char::is_alphanumeric)
            .then(|| said.to_owned())
    }

    /// How many of the finished words can be said already.
    fn ready(done: &[String], age: Duration) -> usize {
        let ends = |ends: &[char]| done.iter().rposition(|word| word.ends_with(ends));
        if let Some(last) = ends(&SENTENCE_ENDS) {
            return last + 1;
        }
        if let Some(last) = ends(&PART_ENDS) {
            let letters: usize = done[..=last].iter().map(|word| word.chars().count()).sum();
            if last + 1 >= PART.0 && letters >= PART.1 {
                return last + 1;
            }
        }
        // A sign of a script without spaces is about half a word.
        let halves: usize = done
            .iter()
            .map(|word| 2 - usize::from(word.trim().starts_with(is_unspaced)))
            .sum();
        if halves < 2 * MANY && age < LONGEST {
            return 0;
        }
        let whole = |word: &String| !LEADS_ON.contains(&plain(word).as_str());
        done.iter().rposition(whole).map_or(0, |last| last + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Duration = Duration::ZERO;
    fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }
    fn all(pieces: &mut Pieces, now: Instant, quiet: Duration) -> Vec<String> {
        std::iter::from_fn(|| pieces.take(now, quiet, false)).collect()
    }

    #[test]
    fn a_sentence_goes_when_the_next_word_starts() {
        let (mut pieces, now) = (Pieces::default(), Instant::now());
        pieces.add(" I am here.", now);
        assert_eq!(
            pieces.take(now, NONE, false),
            None,
            "it may go on: here.com"
        );
        pieces.add(" Wh", now);
        assert_eq!(pieces.take(now, NONE, false).unwrap(), "I am here.");
        pieces.add("ere are you, my", now);
        assert_eq!(pieces.take(now, NONE, false).unwrap(), "Where are you,");
        // Too short to be said alone.
        let mut short = Pieces::default();
        short.add(" Yes, I", now);
        assert_eq!(short.take(now, NONE, false), None);
    }

    #[test]
    fn a_pause_lets_everything_go_once_the_model_has_written_it() {
        let (mut pieces, start) = (Pieces::default(), Instant::now());
        pieces.add(" yes", start);
        assert_eq!(pieces.take(start + ms(100), ms(300), false), None);
        assert_eq!(pieces.take(start + ms(200), ms(200), false), None);
        // Looking again without new words does not make the last one newer.
        pieces.add("", start + ms(190));
        let said = pieces.take(start + ms(200), ms(350), false);
        assert_eq!(said.as_deref(), Some("yes"));
        // The model adds to a word that was said already.
        pieces.add("terday I left", start + ms(300));
        assert_eq!(pieces.take(start + ms(300), NONE, true).unwrap(), "I left");
        pieces.add("Next", start);
        assert_eq!(
            pieces.take(start + ms(200), ms(350), false).unwrap(),
            "Next"
        );
        // The end of the line comes after its last word was said.
        assert_eq!(pieces.take(start + ms(300), ms(600), true), None);
        pieces.add("Next", start);
        assert_eq!(pieces.take(start, NONE, true).unwrap(), "Next");
    }

    #[test]
    fn running_speech_goes_in_parts_that_do_not_sound_cut_off() {
        let (mut pieces, start) = (Pieces::default(), Instant::now());
        pieces.add(" we went over there to the", start);
        assert!(all(&mut pieces, start, NONE).is_empty());
        pieces.add(" old house and", start);
        assert_eq!(
            all(&mut pieces, start, NONE),
            ["we went over there to the old house"]
        );
        pieces.add(" then we", start);
        assert!(all(&mut pieces, start + ms(1_000), NONE).is_empty());
        assert_eq!(all(&mut pieces, start + ms(1_900), NONE), ["and then"]);
        // Only words that lead on: they wait for one that ends well.
        let mut leads = Pieces::default();
        leads.add(" and to the fire", start);
        assert!(all(&mut leads, start + ms(5_000), NONE).is_empty());
    }

    #[test]
    fn sounds_that_are_no_words_are_left_out() {
        let (mut pieces, now) = (Pieces::default(), Instant::now());
        pieces.add(" Um, I, uh, think so", now);
        assert_eq!(pieces.take(now, NONE, true).unwrap(), "I, think so");
        pieces.add(" uh", now);
        assert_eq!(pieces.take(now, NONE, true), None);
        assert_eq!(pieces.take(now, NONE, true), None);
        pieces.add("你好你好你好你好你好你好你好", now);
        assert_eq!(pieces.take(now, NONE, false).unwrap().chars().count(), 13);
    }
}
