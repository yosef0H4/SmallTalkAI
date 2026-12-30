//! Which words are in which line of the subtitles, on every platform.
//!
//! A model writes its newest words again and again. If the lines were made anew each time, words
//! would jump between two lines and the text would scroll up and down. So a line that began at a
//! place in the text keeps beginning there, and the text only ever scrolls up.
use super::live::{is_unspaced, Caption};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub x: i32,
    pub width: i32,
    pub unsure: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub runs: Vec<Run>,
    pub right_to_left: bool,
}

/// Remembers where the lines began. One for each place that shows subtitles.
#[derive(Debug, Default)]
pub struct Rows {
    text: String,
    /// How much of the text is settled. That part only grows at its end and leaves at its start.
    settled: usize,
    /// How wide a line may be.
    room: i32,
    /// Where each line begins. The last ones are empty when their words were taken back.
    starts: Vec<usize>,
    /// Lines that left with the start of the text.
    gone: usize,
    /// The first line that shows, counted with those that are gone.
    first: usize,
}

impl Rows {
    /// Takes the newest words. Answers by how many lines a box with `most` of them scrolls up.
    pub fn update(
        &mut self,
        caption: &Caption,
        room: i32,
        most: usize,
        mut measure: impl FnMut(&str) -> i32,
    ) -> usize {
        let left = self.left(caption, room);
        let fresh = left.is_none();
        if fresh {
            *self = Self::default();
        }
        let left = left.unwrap_or(0);
        // A line that left only partly is the first one now.
        let leaves = self.starts.partition_point(|start| *start <= left);
        self.gone += self.starts.drain(..leaves.saturating_sub(1)).count();
        for start in &mut self.starts {
            *start = start.saturating_sub(left);
        }
        // Up to the line with the last settled word, all is as it was.
        let known = self.settled.saturating_sub(left);
        let same = self.starts.partition_point(|start| *start < known).max(1);
        let old = self.starts.split_off(same.min(self.starts.len()));
        let mut old = old.into_iter().peekable();

        self.text = format!("{}{}", caption.settled, caption.unsure);
        self.settled = caption.settled.len();
        self.room = room;
        let mut used = None;
        for (from, to) in words(&self.text, self.starts.last().copied().unwrap_or(0)) {
            let word = &self.text[from..to];
            let bare = word.trim_start();
            let begin = to - bare.len();
            if let Some(used) = &mut used {
                let wide = measure(word);
                let paragraph = word[..word.len() - bare.len()].contains('\n');
                let as_before = old.peek().is_some_and(|start| *start <= begin);
                if !paragraph && !as_before && *used + wide <= room {
                    *used += wide;
                    continue;
                }
                old.next();
                self.starts.push(begin);
            } else if self.starts.is_empty() {
                self.starts.push(begin);
            }
            used = Some(measure(bare));
        }
        if !self.starts.is_empty() {
            let end = self.text.len();
            self.starts.extend(old.map(|start| start.max(end)));
        }
        let first = self.gone + self.starts.len().saturating_sub(most);
        let before = std::mem::replace(&mut self.first, first);
        if fresh {
            0
        } else {
            first.saturating_sub(before)
        }
    }

    /// How much of the text left at its start since the last time. Nothing for another text.
    fn left(&self, caption: &Caption, room: i32) -> Option<usize> {
        let settled = &self.text[..self.settled];
        if self.room != room || self.text.is_empty() || caption.is_empty() {
            return None;
        }
        if caption.settled.starts_with(settled) {
            return Some(0);
        }
        let mut places = settled.char_indices().skip(1).map(|(at, _)| at);
        places.find(|at| caption.settled.starts_with(&settled[*at..]))
    }

    /// The newest lines.
    pub fn newest(&self, count: usize, mut measure: impl FnMut(&str) -> i32) -> Vec<Line> {
        let ends = self.starts.iter().skip(1).copied();
        let ends = ends.chain([self.text.len()]);
        self.starts
            .iter()
            .zip(ends)
            .skip(self.starts.len().saturating_sub(count))
            .map(|(&from, to)| self.line(from.min(self.text.len()), to, &mut measure))
            .collect()
    }

    /// The settled and the unsure words of the newest lines, with a line break after each line.
    pub fn broken(&self, count: usize) -> [String; 2] {
        let mut parts = [String::new(), String::new()];
        let mut unsure = 0;
        for (index, line) in self.newest(count, |_| 0).into_iter().enumerate() {
            if index > 0 {
                parts[unsure].push('\n');
            }
            for run in line.runs {
                unsure = usize::from(run.unsure);
                parts[unsure].push_str(&run.text);
            }
        }
        parts
    }

    fn line(&self, from: usize, to: usize, measure: &mut impl FnMut(&str) -> i32) -> Line {
        let to = from + self.text[from..to.min(self.text.len())].trim_end().len();
        let paragraph = self.text[..from].rfind('\n').map_or(0, |at| at + 1);
        let right_to_left = self.text[paragraph..]
            .chars()
            .find(|character| character.is_alphabetic())
            .is_some_and(|letter| matches!(letter as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC));
        let split = self.settled.clamp(from, to);
        let mut x = 0;
        let mut runs = Vec::new();
        for (text, unsure) in [
            (&self.text[from..split], false),
            (&self.text[split..to], true),
        ] {
            if text.is_empty() {
                continue;
            }
            let width = measure(text);
            runs.push(Run {
                text: text.to_owned(),
                x: if right_to_left {
                    self.room - x - width
                } else {
                    x
                },
                width,
                unsure,
            });
            x += width;
        }
        Line {
            runs,
            right_to_left,
        }
    }
}

/// Where words start and end from a place on, each with the space before it. Scripts without
/// spaces are taken character by character.
fn words(text: &str, from: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut space = true;
    let starts = text[from..].char_indices().filter_map(move |(at, letter)| {
        let before = std::mem::replace(&mut space, letter.is_whitespace());
        let starts = at == 0 || !before && (space || is_unspaced(letter));
        starts.then_some(from + at)
    });
    let mut starts = starts.peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        Some((start, starts.peek().copied().unwrap_or(text.len())))
    })
    .filter(|(from, to)| !text[*from..*to].trim().is_empty())
}

/// The way of the text to its new place, so that the eyes can follow it.
#[derive(Debug, Default)]
pub struct Slide(Option<Instant>);
impl Slide {
    const TIME: Duration = Duration::from_millis(200);

    pub fn start(&mut self) {
        self.0 = Some(Instant::now());
    }
    pub fn stop(&mut self) {
        self.0 = None;
    }
    pub fn runs(&self) -> bool {
        self.0.is_some_and(|since| since.elapsed() < Self::TIME)
    }
    /// How much of `height` is still to go.
    pub fn left(&self, height: i32) -> i32 {
        self.0.map_or(0, |since| Self::at(since.elapsed(), height))
    }
    /// Fast at first and then slower.
    fn at(time: Duration, height: i32) -> i32 {
        let left = 1.0 - (time.as_secs_f32() / Self::TIME.as_secs_f32()).min(1.0);
        (height as f32 * left.powi(3)).round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(settled: &str, unsure: &str) -> Caption {
        Caption {
            settled: settled.into(),
            unsure: unsure.into(),
        }
    }
    fn letters(text: &str) -> i32 {
        text.chars().filter(|letter| *letter != '\n').count() as i32
    }
    /// Shows a text and answers the lines, and by how many they went up.
    fn show(rows: &mut Rows, settled: &str, unsure: &str, room: i32) -> (Vec<String>, usize) {
        let up = rows.update(&caption(settled, unsure), room, 2, letters);
        let lines = rows.newest(2, letters);
        let text = |line: &Line| line.runs.iter().map(|run| run.text.as_str()).collect();
        (lines.iter().map(text).collect(), up)
    }
    fn lines(settled: &str, unsure: &str, room: i32) -> Vec<String> {
        show(&mut Rows::default(), settled, unsure, room).0
    }

    #[test]
    fn the_newest_lines_show_and_fill_from_their_start() {
        assert_eq!(lines("one two three four", "", 9), ["three", "four"]);
        assert_eq!(
            lines("Hello there.\n", "How are", 40),
            ["Hello there.", "How are"]
        );
        assert_eq!(lines("a\n\nb\n", "", 40), ["a", "b"]);
        assert_eq!(lines("你好再见", "", 2), ["你好", "再见"]);
        assert_eq!(lines("so 你好", "", 4), ["so 你", "好"]);
        assert!(lines("", "", 10).is_empty());
    }

    #[test]
    fn unsure_words_are_their_own_run_and_arabic_starts_at_the_right() {
        let line = |settled: &str, unsure: &str| {
            let mut rows = Rows::default();
            rows.update(&caption(settled, unsure), 40, 2, letters);
            rows.newest(2, letters).remove(0)
        };
        let english = line("one two", " three");
        assert_eq!((english.runs[1].x, english.runs[1].unsure), (7, true));
        let arabic = line("مرحبا", " بك");
        assert!(arabic.right_to_left);
        assert_eq!((arabic.runs[0].x, arabic.runs[1].x), (35, 32));
    }

    #[test]
    fn a_guess_that_is_taken_back_does_not_scroll_the_text_down() {
        let mut rows = Rows::default();
        let mut show = |settled: &str, unsure: &str| show(&mut rows, settled, unsure, 12);
        assert_eq!(show("one two", " six",).0, ["one two six"]);
        assert_eq!(
            show("one two six", " seven"),
            (vec!["one two six".into(), "seven".into()], 0)
        );
        // The words fill the second line, and a guess needs a third.
        let (lines, up) = show("one two six seven", " eight now");
        assert_eq!((&*lines[0], &*lines[1], up), ("seven eight", "now", 1));
        let (lines, up) = show("one two six seven", " eight");
        assert_eq!((&*lines[0], &*lines[1], up), ("seven eight", "", 0));
        // A shorter word would fit into the line above, but the line stays where it began.
        let (lines, up) = show("one two six seven", " eigh not");
        assert_eq!((&*lines[0], &*lines[1], up), ("seven eigh", "not", 0));
        // One that is too long takes its line along, and does not leave it alone there.
        let (lines, up) = show("one two six seven", " eighteen not");
        assert_eq!((&*lines[0], &*lines[1], up), ("seven", "eighteen not", 0));
        assert_eq!(rows.broken(2), ["seven\n", "eighteen not"]);
        assert_eq!(rows.broken(3), ["one two six\nseven\n", "eighteen not"]);
    }

    /// Old words leave in the middle of a line, or a program asks only now and then.
    #[test]
    fn lines_stay_when_the_start_of_the_text_leaves() {
        let mut rows = Rows::default();
        let text = "aa bb cc dd ee ff gg hh";
        let (before, _) = show(&mut rows, text, " ii", 8);
        assert_eq!(before, ["dd ee ff", "gg hh ii"]);
        let (after, up) = show(&mut rows, &text[6..], " ii", 8);
        assert_eq!((after, up), (before.clone(), 0));
        let (after, up) = show(&mut rows, "ee ff gg hh ii", " jj", 8);
        assert_eq!((&*after[0], &*after[1], up), ("gg hh ii", "jj", 1));
        // Something else, or another width, starts from the beginning.
        assert_eq!(show(&mut rows, "xx yy", "", 8), (vec!["xx yy".into()], 0));
        assert_eq!(
            show(&mut rows, "xx yy", "", 4),
            (vec!["xx".into(), "yy".into()], 0)
        );
    }

    /// Whatever is said and taken back, the lines above the last settled word stay the same.
    #[test]
    fn no_line_ever_goes_down() {
        let said: Vec<String> = (0..400)
            .map(|at| "abcdefg"[..1 + at * 5 % 7].into())
            .collect();
        let (mut rows, mut seen) = (Rows::default(), Vec::<String>::new());
        for at in 0..said.len() - 3 {
            let mut settled = said[at.saturating_sub(120)..at].join(" ");
            settled.truncate(settled.trim_end().len());
            let unsure: String = (0..at % 4)
                .map(|next| format!(" {}", said[at + next]))
                .collect();
            let unsure = if settled.is_empty() {
                unsure.trim_start()
            } else {
                &unsure
            };
            rows.update(&caption(&settled, unsure), 20, 3, letters);
            let first = rows.first;
            for (index, line) in rows.newest(3, letters).iter().enumerate() {
                let text: String = line.runs.iter().map(|run| run.text.as_str()).collect();
                assert!(letters(&text) <= 20, "{text}");
                let sure = line.runs.iter().all(|run| !run.unsure) && !text.is_empty();
                match seen.get_mut(first + index) {
                    Some(old) if sure => {
                        assert!(text.starts_with(old.as_str()), "{old} became {text}");
                        *old = text;
                    }
                    Some(_) => {}
                    None => seen.push(if sure { text } else { String::new() }),
                }
            }
        }
        assert!(seen.len() > 60);
    }

    #[test]
    fn a_slide_begins_at_the_old_place_and_ends_at_the_new_one() {
        let steps: Vec<i32> = (0..=20)
            .map(|step| Slide::at(Duration::from_millis(step * 10), 40))
            .collect();
        assert_eq!((steps[0], steps[20]), (40, 0));
        assert!(steps.is_sorted_by(|one, next| one >= next));
        assert_eq!(Slide::at(Duration::from_secs(9), 40), 0);
        assert!(!Slide::default().runs());
    }
}
