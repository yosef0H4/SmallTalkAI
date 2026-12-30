//! Turns a running sound into subtitles with any dictation model, on every platform.
//!
//! A streaming model gets each piece of sound once and answers with the new words, or writes its
//! line again and guesses the next words; there, a word is settled once it stays the same. Any other
//! model hears the current line again and again; a word is settled once two passes in a row
//! agree on it. A pause ends the line. Time is counted in samples, so a slow model gets fewer
//! passes. If it still falls behind, old sound is skipped so that the text stays with what is
//! being said now. Nothing runs while nobody speaks.
use crate::infer::chunks::{pcm_energy, SAMPLE_RATE};
use crate::infer::rewritten::{same, Rewritten};
use std::time::Duration;

const fn ms(milliseconds: usize) -> usize {
    SAMPLE_RATE as usize * milliseconds / 1000
}
const FRAME: usize = ms(20);
/// Sound kept from before the first word, so it is not cut off.
const LEAD_IN: usize = ms(300);
/// Shorter noises, such as a click, never reach the model.
const SHORTEST: usize = ms(160);
const FIRST_PASS: usize = ms(700);
const NEXT_PASS: usize = ms(300);
/// A streaming model gets sound in pieces of at least this length.
const PIECE: usize = ms(40);
/// A word that a model has not changed for this long while it wrote its line again is settled.
const STEADY: usize = ms(400);
/// More words than these never stay open, so nothing changes far behind what is being said.
const OPEN: usize = 4;
const PAUSE: usize = ms(600);
/// A line without a pause is cut near here, where it is quietest.
const LONGEST: usize = ms(8_000);
const CUT_FROM: usize = ms(5_000);
/// With more waiting sound than this, only the newest is kept.
const TOO_FAR_BEHIND: usize = ms(12_000);
const PIECES_TOO_FAR_BEHIND: usize = ms(3_000);
const CAUGHT_UP: usize = ms(1_000);
/// Text disappears after this long without speech, or with sound but no new words, as in music.
const CLEAR_AFTER: usize = ms(4_000);
/// Finished text that stays, so a tall window has something to show.
const KEPT: usize = 600;
/// Removing part of a paragraph moves its lines, so that waits until it is this long.
const LONGEST_PARAGRAPH: usize = 6_000;

/// What to show: settled words, and the newest ones that may still change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caption {
    pub settled: String,
    pub unsure: String,
}
impl Caption {
    pub fn is_empty(&self) -> bool {
        self.settled.is_empty() && self.unsure.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The line goes on.
    Open,
    /// The speaker paused.
    Pause,
    /// The line became too long.
    Cut,
}

/// A word that the model may still change.
#[derive(Debug)]
struct Open {
    shown: String,
    newest: String,
    /// How long it has been the same.
    steady: usize,
}
impl Open {
    fn next(old: Option<Self>, word: &str, length: usize) -> Self {
        let newest = word.to_owned();
        let Some(old) = old else {
            return Self {
                shown: newest.clone(),
                newest,
                steady: 0,
            };
        };
        let stays = same(&old.newest, word);
        Self {
            // Often the model changes its mind for one step only, so a change shows once it stays.
            // Another dot or capital is not worth a flicker.
            shown: if stays && !same(&old.shown, word) {
                newest.clone()
            } else {
                old.shown
            },
            newest,
            steady: if stays { old.steady + length } else { 0 },
        }
    }
}

#[derive(Debug, Default)]
pub struct Live {
    /// The model takes pieces, see [`Self::take_piece`].
    streams: bool,
    /// Sound of the current line, with whatever arrived after it.
    pcm: Vec<i16>,
    /// Samples of `pcm` already sorted into speech and quiet.
    sorted: usize,
    speech: usize,
    quiet: usize,
    floor: f32,
    /// Where the running pass stops, and what follows it.
    pass: Option<(usize, End)>,
    /// Length of the line at the last pass, and how much has to be added before the next one.
    heard: usize,
    wait: usize,
    empty_passes: u32,
    /// Sound the model listened to since it last found a new word.
    wordless: usize,
    /// A streaming model said that the speaker finished, and nobody spoke since. It hears no more
    /// until somebody does: from silence alone it makes up words.
    finished: bool,
    done: String,
    settled: Vec<String>,
    unsure: Vec<String>,
    /// The words after the settled ones, of a line that is written again and again.
    open: Vec<Open>,
    behind: bool,
    /// For live talking: the words that settled since they were last taken, and whether a line
    /// ended with them. None when nobody takes them.
    fresh: Option<(String, bool)>,
}

impl Live {
    pub fn new(streams: bool) -> Self {
        Self {
            streams,
            ..Self::default()
        }
    }

    /// Also hands over each word once, see [`Self::take_fresh`].
    pub fn telling(streams: bool) -> Self {
        Self {
            fresh: Some(Default::default()),
            ..Self::new(streams)
        }
    }

    pub fn streams(&self) -> bool {
        self.streams
    }

    /// The words that settled since the last call, and whether a line ended with them.
    pub fn take_fresh(&mut self) -> (String, bool) {
        self.fresh.as_mut().map(std::mem::take).unwrap_or_default()
    }
    fn tell(&mut self, words: &str) {
        if let Some((fresh, _)) = &mut self.fresh {
            fresh.push_str(words);
        }
    }
    /// How long nobody has been speaking.
    pub fn quiet(&self) -> Duration {
        Duration::from_millis((self.quiet / ms(1)) as u64)
    }

    /// The next sound for a streaming model, and whether the line ends with it. Answer with
    /// [`Self::wrote`] or [`Self::failed`].
    pub fn take_piece(&mut self) -> Option<(Vec<i16>, bool)> {
        if self.pass.is_some() || self.speech < SHORTEST {
            return None;
        }
        if self.finished {
            let extra = self.sorted.saturating_sub(LEAD_IN);
            self.pcm.drain(..extra);
            self.sorted -= extra;
            if self.quiet >= PAUSE {
                self.end_line(true);
                self.forget_quiet();
            }
            return None;
        }
        if self.pcm.len() > PIECES_TOO_FAR_BEHIND {
            self.behind = true;
            let drop = self.pcm.len() - CAUGHT_UP;
            self.pcm.drain(..drop);
            self.sorted -= drop.min(self.sorted);
        }
        let ends = self.quiet >= PAUSE;
        if self.sorted < PIECE && !ends {
            return None;
        }
        self.pass = Some((self.sorted, if ends { End::Pause } else { End::Open }));
        Some((self.pcm[..self.sorted].to_vec(), ends))
    }

    /// Takes the answer to the last piece: the words it added, or the line as [`Rewritten`]. A
    /// line break after added words: the speaker finished.
    pub fn wrote(&mut self, text: &str) {
        let Some((length, end)) = self.pass.take() else {
            return;
        };
        if let Some(new) = Rewritten::parse(text) {
            let changed = self.rewrite(&new, length, end);
            self.took(length, end, changed);
            return;
        }
        let finished = text.ends_with('\n');
        let text = &*text.replace('\n', "");
        if let Some((_, ended)) = self.fresh.as_mut().filter(|_| finished) {
            *ended = true;
        }
        // Somebody may have gone on while the model listened.
        self.finished = finished && self.quiet + length > self.sorted;
        if !text.is_empty() {
            self.tell(text);
            let starts = self.done.is_empty() || self.done.ends_with('\n');
            let text = if starts { text.trim_start() } else { text };
            self.settled.push(text.to_owned());
        }
        self.end_line(end == End::Pause);
        self.took(length, end, !text.trim().is_empty());
    }

    /// Shows what a model now thinks of the line. Returns whether that is something else. Settled
    /// words stay as they are, since a change there costs a reader more than a wrong word.
    fn rewrite(&mut self, new: &Rewritten, length: usize, end: End) -> bool {
        let mut line = words(&new.done);
        let done = line.len();
        line.extend(words(&new.line));
        let from = after(&self.settled, &line);
        let mut old = std::mem::take(&mut self.open).into_iter().map(Some);
        let mut changed = old.len() != line.len() - from;
        let mut open: Vec<Open> = Vec::new();
        for word in &line[from..] {
            let old = old.next().flatten();
            changed |= old.as_ref().is_none_or(|old| old.newest != *word);
            open.push(Open::next(old, word, length));
        }
        let mut ready = if end == End::Pause {
            open.len()
        } else {
            done.saturating_sub(from)
        };
        while open.len() > ready + OPEN || open.get(ready).is_some_and(|word| word.steady >= STEADY)
        {
            ready += 1;
        }
        let settled: Vec<String> = open.drain(..ready).map(|word| word.newest).collect();
        self.tell(&settled.concat());
        self.settled.extend(settled);
        if end == End::Pause {
            self.end_line(true);
        } else if done > 0 {
            // The model goes on with a new line, which may have settled words already.
            let kept = (from + ready).saturating_sub(done).min(self.settled.len());
            let kept = self.settled.split_off(self.settled.len() - kept);
            self.end_line(false);
            self.settled = kept;
        }
        self.unsure = open.iter().map(|word| word.shown.clone()).collect();
        if end != End::Pause {
            self.unsure
                .extend(words(&format!("x {}", new.guess)).drain(1..));
        }
        self.open = open;
        changed
    }

    /// Lets go of the sound of a piece.
    fn took(&mut self, length: usize, end: End, words: bool) {
        self.pcm.drain(..length);
        self.sorted = self.sorted.saturating_sub(length);
        self.wordless += length;
        if words {
            self.wordless = 0;
        } else if self.wordless >= CLEAR_AFTER {
            self.clear();
        }
        if end == End::Pause {
            self.recount();
        }
    }

    /// Adds 16 kHz mono sound.
    pub fn push(&mut self, samples: &[i16]) {
        self.pcm.extend_from_slice(samples);
        while self.pcm.len() - self.sorted >= FRAME {
            let frame = &self.pcm[self.sorted..self.sorted + FRAME];
            let loud = is_loud(frame, &mut self.floor);
            self.sorted += FRAME;
            if loud {
                self.speech += FRAME;
                self.quiet = 0;
                self.finished = false;
            } else {
                self.quiet += FRAME;
            }
            if self.pass.is_none() && self.speech < SHORTEST && self.quiet >= PAUSE.min(LEAD_IN) {
                self.forget_quiet();
            }
        }
        if self.quiet >= CLEAR_AFTER && self.pass.is_none() && self.speech == 0 {
            self.clear();
        }
    }

    fn clear(&mut self) {
        self.done.clear();
        self.settled.clear();
        self.unsure.clear();
        self.open.clear();
        self.wordless = 0;
    }

    /// Keeps only the lead-in while nobody speaks.
    fn forget_quiet(&mut self) {
        let extra = self.sorted.saturating_sub(LEAD_IN);
        self.pcm.drain(..extra);
        self.sorted -= extra;
        self.speech = 0;
        self.heard = 0;
        self.finished = false;
    }

    /// Whether the sound that arrived still needs a pass, now or soon.
    pub fn pending(&self) -> bool {
        self.speech > 0 || !self.caption().is_empty()
    }

    /// The sound to transcribe now. Answer with [`Self::heard`] or [`Self::failed`].
    pub fn take_pass(&mut self) -> Option<Vec<i16>> {
        if self.pass.is_some() || self.speech < SHORTEST {
            return None;
        }
        if self.pcm.len() > TOO_FAR_BEHIND {
            self.behind = true;
            let drop = self.pcm.len() - CUT_FROM;
            self.pcm.drain(..drop);
            self.sorted -= drop.min(self.sorted);
            self.end_line(true);
        }
        let (length, end) = if self.pcm.len() >= LONGEST {
            (quietest(&self.pcm[..LONGEST], CUT_FROM), End::Cut)
        } else if self.quiet >= PAUSE {
            (self.sorted, End::Pause)
        } else {
            let due = if self.heard == 0 {
                FIRST_PASS.max(self.wait)
            } else {
                self.heard + self.wait.max(NEXT_PASS)
            };
            if self.pcm.len() < due {
                return None;
            }
            (self.pcm.len(), End::Open)
        };
        self.pass = Some((length, end));
        Some(self.pcm[..length].to_vec())
    }

    /// Takes the transcript of the last pass and how long it took.
    pub fn heard(&mut self, text: &str, took: Duration) {
        let Some((length, end)) = self.pass.take() else {
            return;
        };
        let before = (self.letters(), length.saturating_sub(self.heard));
        self.take_words(text, took, length, end);
        self.wordless += before.1;
        if self.letters() != before.0 {
            self.wordless = 0;
        } else if self.wordless >= CLEAR_AFTER {
            self.clear();
            // The model would write the old words again if it heard their sound again.
            let old = self.heard.saturating_sub(LEAD_IN).min(self.sorted);
            self.pcm.drain(..old);
            self.sorted -= old;
            self.heard = 0;
            self.recount();
        }
    }
    /// All words that show, without the spaces and line breaks between them.
    fn letters(&self) -> String {
        let parts = self.settled.iter().chain(&self.unsure).map(String::as_str);
        std::iter::once(self.done.as_str())
            .chain(parts)
            .flat_map(str::split_whitespace)
            .collect()
    }
    fn take_words(&mut self, text: &str, took: Duration, length: usize, end: End) {
        let words = words(text);
        self.empty_passes = if words.is_empty() {
            self.empty_passes + 1
        } else {
            0
        };
        // The model rests at least as long as it works, and more often during music.
        self.wait = (ms(1) * took.as_millis() as usize * 3)
            .max(NEXT_PASS << self.empty_passes.min(3))
            .min(LONGEST / 2);
        self.heard = length;
        let previous = std::mem::take(&mut self.unsure);
        let fresh = words.get(self.settled.len()..).unwrap_or_default();
        if end == End::Open {
            let agreed = fresh
                .iter()
                .zip(&previous)
                .take_while(|(new, old)| same(new, old))
                .count();
            self.tell(&fresh[..agreed].concat());
            self.settled.extend_from_slice(&fresh[..agreed]);
            self.unsure = fresh[agreed..].to_vec();
            return;
        }
        self.tell(&fresh.concat());
        self.settled.extend_from_slice(fresh);
        if end == End::Cut {
            // Words after the cut stay visible until the next pass hears them again.
            self.unsure = previous.get(fresh.len()..).unwrap_or_default().to_vec();
        }
        self.end_line(end == End::Pause);
        self.pcm.drain(..length);
        self.sorted = self.sorted.saturating_sub(length);
        self.recount();
    }

    /// The pass did not work out. The sound stays for the next one.
    pub fn failed(&mut self) {
        self.pass = None;
        self.wait = LONGEST / 4;
        self.heard = self.pcm.len();
    }

    /// Whether the model fell behind since the last call.
    pub fn take_behind(&mut self) -> bool {
        std::mem::take(&mut self.behind)
    }

    pub fn caption(&self) -> Caption {
        let mut settled = self.done.clone();
        settled.extend(self.settled.iter().map(String::as_str));
        let mut unsure: String = self.unsure.concat();
        if settled.is_empty() || settled.ends_with('\n') {
            unsure = unsure.trim_start().to_owned();
        }
        Caption {
            settled: tidy(&settled),
            unsure,
        }
    }

    fn end_line(&mut self, paused: bool) {
        if let Some((_, ended)) = &mut self.fresh {
            *ended |= paused;
        }
        for word in self.settled.drain(..) {
            self.done.push_str(&word);
        }
        if paused && !self.done.is_empty() && !self.done.ends_with('\n') {
            self.done.push('\n');
        }
        let kept = self
            .done
            .char_indices()
            .rev()
            .nth(KEPT)
            .map_or(0, |(at, _)| at);
        if let Some(end) = self.done[..kept].rfind('\n') {
            self.done.drain(..=end);
        } else if self.done.len() > LONGEST_PARAGRAPH {
            let end = self.done[kept..].find(char::is_whitespace).unwrap_or(0);
            self.done.drain(..kept + end);
        }
        self.heard = 0;
        self.open.clear();
    }

    /// Sorts what is left after a line ended, now that the noise floor is known.
    fn recount(&mut self) {
        (self.speech, self.quiet) = (0, 0);
        let mut floor = self.floor;
        for frame in self.pcm[..self.sorted].as_chunks::<FRAME>().0 {
            if is_loud(frame, &mut floor) {
                self.speech += FRAME;
                self.quiet = 0;
            } else {
                self.quiet += FRAME;
            }
        }
        if self.speech < SHORTEST && self.quiet >= LEAD_IN {
            self.forget_quiet();
        }
    }
}

/// Where a line goes on after the words that are settled, although the model may write some of
/// those differently by now. It is the place up to which the letters are most alike.
fn after(settled: &[String], line: &[String]) -> usize {
    const LETTER: usize = 2;
    /// For each word more or less.
    const WORD: usize = 3;
    fn letters(word: &str) -> impl Iterator<Item = char> + '_ {
        let letters = word.chars().filter(|letter| letter.is_alphanumeric());
        letters.flat_map(char::to_lowercase)
    }
    let old: Vec<char> = settled.iter().flat_map(|word| letters(word)).collect();
    // How many letters differ between the line so far and each beginning of the settled words.
    let mut row: Vec<usize> = (0..=old.len()).collect();
    let mut best = (old.len() * LETTER + settled.len() * WORD, 0);
    for (at, word) in line.iter().enumerate() {
        for letter in letters(word) {
            let mut corner = row[0];
            row[0] += 1;
            for (index, old) in old.iter().enumerate() {
                let changed = corner + usize::from(*old != letter);
                corner = row[index + 1];
                row[index + 1] = changed.min(corner + 1).min(row[index] + 1);
            }
        }
        let differs = row[old.len()] * LETTER + settled.len().abs_diff(at + 1) * WORD;
        if differs <= best.0 {
            best = (differs, at + 1);
        }
    }
    best.1
}

/// Speech stands out from the quietest sound of the last seconds.
fn is_loud(frame: &[i16], floor: &mut f32) -> bool {
    const SOFTEST: f32 = 60.0;
    const LOUDEST_FLOOR: f32 = 500.0;
    let level = pcm_energy(frame.iter().copied()) as f32 / frame.len() as f32;
    *floor = if level < *floor {
        level
    } else {
        // Doubles in about five seconds of steady noise. A floor below `SOFTEST` changes nothing.
        (floor.max(SOFTEST / 3.0) * 1.003)
            .min(level)
            .min(LOUDEST_FLOOR)
    };
    level > (*floor * 3.0).max(SOFTEST)
}

/// The middle of the quietest 100 ms after `from`.
fn quietest(samples: &[i16], from: usize) -> usize {
    let window = ms(100);
    samples[from..]
        .chunks_exact(window)
        .enumerate()
        .min_by_key(|(_, chunk)| pcm_energy(chunk.iter().copied()))
        .map_or(samples.len(), |(index, _)| {
            from + index * window + window / 2
        })
}

/// Words with the space before them. Scripts without spaces are taken character by character.
pub(super) fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut joins = false;
    for (index, word) in text.split_whitespace().enumerate() {
        let mut space = if index > 0 || joins || word.starts_with(char::is_alphanumeric) {
            " "
        } else {
            ""
        };
        for character in word.chars() {
            let single = is_unspaced(character);
            if single || !joins || !space.is_empty() {
                words.push(format!("{space}{character}"));
            } else if let Some(last) = words.last_mut() {
                last.push(character);
            }
            space = "";
            joins = !single;
        }
        joins = true;
    }
    words
}
pub(super) fn is_unspaced(character: char) -> bool {
    matches!(character as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}
fn tidy(text: &str) -> String {
    text.trim_start().replace("\n ", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(milliseconds: usize) -> Vec<i16> {
        (0..ms(milliseconds))
            .map(|at| if at / 40 % 2 == 0 { 4_000 } else { -4_000 })
            .collect()
    }
    fn quiet(milliseconds: usize) -> Vec<i16> {
        vec![0; ms(milliseconds)]
    }
    fn quick() -> Duration {
        Duration::from_millis(50)
    }

    #[test]
    fn silence_and_clicks_never_reach_the_model() {
        let mut live = Live::default();
        for _ in 0..100 {
            live.push(&quiet(500));
            assert!(live.take_pass().is_none());
        }
        live.push(&speech(60));
        live.push(&quiet(2_000));
        assert!(live.take_pass().is_none());
        assert!(!live.pending());
        assert!(live.pcm.len() <= LEAD_IN + FRAME);
    }

    #[test]
    fn words_settle_when_two_passes_agree() {
        let mut live = Live::default();
        live.push(&quiet(1_000));
        live.push(&speech(700));
        assert_eq!(live.take_pass().unwrap().len(), LEAD_IN + ms(700));
        assert!(live.take_pass().is_none(), "one pass at a time");
        live.heard("The quick brown", quick());
        assert_eq!(
            live.caption(),
            Caption {
                settled: String::new(),
                unsure: "The quick brown".into()
            }
        );
        live.push(&speech(500));
        assert!(live.take_pass().is_some());
        live.heard("the quick, browning fox", quick());
        assert_eq!(
            live.caption(),
            Caption {
                settled: "the quick,".into(),
                unsure: " browning fox".into()
            }
        );
    }

    #[test]
    fn a_pause_ends_the_line_and_old_text_leaves() {
        let mut live = Live::default();
        live.push(&speech(900));
        live.take_pass().unwrap();
        live.heard("Hello", quick());
        live.push(&quiet(700));
        live.take_pass().unwrap();
        live.heard("Hello there.", quick());
        assert_eq!(
            live.caption(),
            Caption {
                settled: "Hello there.\n".into(),
                unsure: String::new()
            }
        );
        live.push(&speech(900));
        live.take_pass().unwrap();
        live.heard("Next", quick());
        assert_eq!(
            live.caption(),
            Caption {
                settled: "Hello there.\n".into(),
                unsure: "Next".into()
            }
        );
        live.push(&quiet(700));
        live.take_pass().unwrap();
        live.heard("Next one.", quick());
        live.push(&quiet(5_000));
        assert!(live.caption().is_empty() && !live.pending());
    }

    /// Music is as loud as speech, so only the missing words tell that nobody talks.
    #[test]
    fn old_text_leaves_while_music_plays() {
        for streams in [false, true] {
            let mut live = Live::new(streams);
            // Answers whatever the model is asked, and tells how long the text stayed.
            let mut play = |text: &str, milliseconds: usize| {
                let mut said = false;
                for step in 0..milliseconds / 100 {
                    live.push(&speech(100));
                    if streams {
                        if live.take_piece().is_some() {
                            live.wrote(if said { "" } else { text });
                            said = true;
                        }
                    } else if let Some(pcm) = live.take_pass() {
                        // The words are at the start of the line, until it is cut off.
                        let first = step * 100 < ms(8_000) / ms(1) && pcm.len() > ms(600);
                        live.heard(if first { text } else { "" }, quick());
                    }
                    if step > 20 && live.caption().is_empty() {
                        return (step * 100, live.caption());
                    }
                }
                (milliseconds, live.caption())
            };
            let (stayed, _) = play("Hello there", 30_000);
            assert!((3_500..9_000).contains(&stayed), "{streams} {stayed}");
            // Words that come later show again, without the old ones.
            let (_, caption) = play("Next one", 2_000);
            let shown = caption.settled + &caption.unsure;
            assert_eq!(shown.trim(), "Next one", "{streams}");
        }
    }

    #[test]
    fn live_talking_gets_every_word_once() {
        let mut live = Live::telling(false);
        live.push(&speech(900));
        live.take_pass().unwrap();
        live.heard("one two", quick());
        assert_eq!(live.take_fresh(), (String::new(), false));
        live.push(&speech(500));
        live.take_pass().unwrap();
        live.heard("one two three", quick());
        assert_eq!(live.take_fresh(), (" one two".into(), false));
        live.push(&quiet(700));
        assert_eq!(live.quiet(), Duration::from_millis(700));
        live.take_pass().unwrap();
        live.heard("one two three four", quick());
        assert_eq!(live.take_fresh(), (" three four".into(), true));
        assert_eq!(live.take_fresh(), (String::new(), false));

        let mut live = Live::telling(true);
        live.push(&speech(400));
        live.take_piece().unwrap();
        live.wrote(" hel");
        live.push(&quiet(700));
        live.take_piece().unwrap();
        live.wrote("lo");
        assert_eq!(live.take_fresh(), (" hello".into(), true));
    }

    #[test]
    fn a_model_that_hears_the_speaker_finish_is_believed_before_the_pause() {
        let mut live = Live::telling(true);
        live.push(&speech(400));
        live.take_piece().unwrap();
        live.wrote("thank you\n");
        assert_eq!(live.take_fresh(), ("thank you".into(), true));
        live.push(&speech(400));
        live.take_piece().unwrap();
        live.wrote("\n yes");
        assert_eq!(live.take_fresh(), (" yes".into(), false));
        // The subtitles go on in the same line until a real pause.
        assert_eq!(live.caption().settled, "thank you yes");
    }

    #[test]
    fn a_model_that_heard_the_end_gets_no_silence_only_the_next_words() {
        let mut live = Live::telling(true);
        live.push(&speech(400));
        live.push(&quiet(200));
        live.take_piece().unwrap();
        live.wrote("yes\n");
        live.push(&quiet(200));
        assert_eq!(live.take_piece(), None);
        // Somebody goes on: the model hears it from a moment before.
        assert_eq!(live.pcm.len(), ms(200));
        live.push(&quiet(140));
        assert_eq!(live.take_piece(), None);
        live.push(&speech(60));
        live.push(&quiet(20));
        assert_eq!(live.take_piece().unwrap().0.len(), LEAD_IN + ms(80));
        live.wrote(" no\n");
        live.push(&quiet(700));
        assert_eq!(live.take_piece(), None);
        assert_eq!(live.caption().settled, "yes no\n");
        // The next line starts as usual.
        live.push(&speech(200));
        assert_eq!(live.take_piece().unwrap(), (live.pcm.clone(), false));
        live.wrote("");
        // It said so while the next words were already there.
        live.push(&speech(100));
        live.take_piece().unwrap();
        live.push(&speech(100));
        live.wrote("so\n");
        assert_eq!(live.take_piece().unwrap().0.len(), ms(100));
    }

    #[test]
    fn a_line_without_a_pause_is_cut_where_it_is_quiet() {
        let mut live = Live::default();
        live.push(&speech(6_000));
        live.take_pass().unwrap();
        live.heard("one two three four", quick());
        live.push(&quiet(100));
        live.push(&speech(3_000));
        let first = live.take_pass().unwrap().len();
        assert!((ms(6_000)..=ms(6_100)).contains(&first), "{first}");
        live.heard("one two three", quick());
        // Nothing is lost, and "four" does not blink.
        assert_eq!(
            live.caption(),
            Caption {
                settled: "one two three".into(),
                unsure: " four".into()
            }
        );
        assert_eq!(live.pcm.len(), ms(9_100) - first);
        live.take_pass().unwrap();
        live.heard("four five", quick());
        assert_eq!(
            live.caption(),
            Caption {
                settled: "one two three four".into(),
                unsure: " five".into()
            }
        );
    }

    #[test]
    fn a_slow_model_waits_longer_and_reports_falling_behind() {
        let mut live = Live::default();
        live.push(&speech(800));
        live.take_pass().unwrap();
        live.heard("a", Duration::from_secs(2));
        live.push(&speech(3_000));
        assert!(live.take_pass().is_none());
        live.push(&speech(1_100));
        assert!(live.take_pass().is_some());
        assert!(!live.take_behind());
        live.push(&speech(30_000));
        live.heard("a b", Duration::from_secs(30));
        assert!(live.take_pass().is_some());
        assert!(live.take_behind() && !live.take_behind());
        assert!(live.pcm.len() <= LONGEST);
    }

    #[test]
    fn a_streaming_model_gets_every_sample_once_and_its_words_show_at_once() {
        let mut live = Live::new(true);
        live.push(&quiet(1_000));
        assert!(live.take_piece().is_none());
        live.push(&speech(200));
        let (first, ends) = live.take_piece().unwrap();
        assert_eq!((first.len(), ends), (LEAD_IN + ms(200), false));
        assert!(live.take_piece().is_none(), "one piece at a time");
        live.wrote(" hel");
        assert_eq!(live.caption().settled, "hel");
        live.push(&speech(20));
        assert!(live.take_piece().is_none());
        live.push(&speech(80));
        assert_eq!(live.take_piece().unwrap().0.len(), ms(100));
        live.wrote("lo there");
        assert_eq!(live.caption().settled, "hello there");
        live.push(&quiet(700));
        let (last, ends) = live.take_piece().unwrap();
        assert_eq!((last.len(), ends), (ms(700), true));
        live.wrote(" you");
        assert_eq!(live.caption().settled, "hello there you\n");
        assert!(live.take_piece().is_none());
        live.push(&quiet(5_000));
        assert!(live.caption().is_empty() && !live.pending());
    }

    fn answer(done: &str, line: &str, guess: &str) -> String {
        let (done, line, guess) = (done.into(), line.into(), guess.into());
        Rewritten { done, line, guess }.to_text()
    }

    #[test]
    fn a_line_that_is_written_again_corrects_itself_and_shows_the_guess() {
        let mut live = Live::new(true);
        let mut next = |sound: usize, text: String| {
            live.push(&speech(sound));
            live.take_piece().unwrap();
            live.wrote(&text);
            let caption = live.caption();
            (caption.settled, caption.unsure)
        };
        let both = |settled: &str, unsure: &str| (settled.to_owned(), unsure.to_owned());
        assert_eq!(
            next(200, answer("", "Recognise", "speech")),
            both("", "Recognise speech")
        );
        assert_eq!(
            next(400, answer("", "recognise beach,", "")),
            both("recognise", " beach,")
        );
        // The last word was wrong, which shows once the model stays with it.
        assert_eq!(
            next(80, answer("", "recognise peach", "")),
            both("recognise", " beach,")
        );
        assert_eq!(
            next(80, answer("", "Recognised peach and", "")),
            both("recognise", " peach and")
        );
        assert_eq!(
            next(80, answer("", "recognise beach and", "")),
            both("recognise", " peach and")
        );
        // The model begins a new line, with nothing lost and nothing twice.
        assert_eq!(
            next(80, answer("recognise a peach", "And to", "")),
            both("recognise a peach", " And to")
        );
        live.push(&quiet(700));
        assert!(live.take_piece().unwrap().1);
        live.wrote(&answer("", "And today.", ""));
        assert_eq!(live.caption().settled, "recognise a peach And today.\n");
    }

    /// What the model wrote about a video, where settled words went back and forth for seconds.
    #[test]
    fn settled_words_never_change_and_only_the_newest_stay_open() {
        let mut live = Live::new(true);
        let mut settled = String::new();
        for line in [
            "the import duty,",
            "the import duty, even",
            "the import duty, even the car",
            "the import-unity, even the car that",
            "the import-ut, even the car that delivered it",
            "the import duty, even a car that delivered it to my",
            "The import-ut, even the car that delivered it to my door.",
            "the import-unity, even the car that delivered it to my door. How",
        ] {
            live.push(&speech(200));
            live.take_piece().unwrap();
            live.wrote(&answer("", line, ""));
            let caption = live.caption();
            assert!(caption.settled.starts_with(&settled), "{caption:?}");
            assert!(words(&caption.unsure).len() <= OPEN, "{caption:?}");
            settled = caption.settled;
        }
        live.push(&quiet(700));
        live.take_piece().unwrap();
        let line = "The import-unity, even the car that delivered it to my door. How?";
        live.wrote(&answer("", line, ""));
        assert_eq!(
            live.caption().settled,
            "the import duty, even the car that delivered it to my door. How?\n"
        );
    }

    #[test]
    fn the_line_goes_on_where_the_settled_words_end() {
        let place = |settled: &str, line: &str| after(&words(settled), &words(line));
        assert_eq!(place("", "one two"), 0);
        assert_eq!(place("the import duty,", "the import-unity, even the"), 2);
        assert_eq!(place("I", "Ice screen for you"), 1);
        assert_eq!(
            place("twisted strategy a", "twisted strategy are Chinese"),
            3
        );
        assert_eq!(place("and so on", "and"), 1);
    }

    #[test]
    fn live_talking_says_a_rewritten_word_once_and_only_when_it_is_steady() {
        let mut live = Live::telling(true);
        let mut next = |sound: Vec<i16>, text: String| {
            live.push(&sound);
            live.take_piece().unwrap();
            live.wrote(&text);
            live.take_fresh()
        };
        assert_eq!(
            next(speech(200), answer("", "I scream", "now")),
            (String::new(), false)
        );
        assert_eq!(
            next(speech(400), answer("", "I screen for", "")),
            (" I".into(), false)
        );
        assert_eq!(
            next(speech(400), answer("", "Ice screen for you", "")),
            (" screen for".into(), false)
        );
        // What was said stays said.
        assert_eq!(
            next(quiet(700), answer("", "Ice cream for you.", "")),
            (" you.".into(), true)
        );
    }

    #[test]
    fn a_streaming_model_that_is_late_jumps_to_the_newest_sound() {
        let mut live = Live::new(true);
        live.push(&speech(400));
        live.take_piece().unwrap();
        live.push(&speech(6_000));
        live.wrote("old");
        assert_eq!(live.take_piece().unwrap().0.len(), CAUGHT_UP);
        live.wrote(" new");
        assert_eq!(live.caption().settled, "old new");
        assert!(live.take_behind() && !live.take_behind());
        // The end of a line that was skipped still reaches the model.
        live.push(&speech(400));
        live.push(&quiet(6_000));
        assert!(live.take_piece().unwrap().1);
    }

    #[test]
    fn steady_noise_is_not_speech_and_scripts_without_spaces_work() {
        let mut live = Live::default();
        let hum: Vec<i16> = (0..ms(20_000))
            .map(|at| if at % 2 == 0 { 90 } else { -90 })
            .collect();
        live.push(&hum);
        live.speech = 0;
        live.push(&hum[..ms(5_000)]);
        assert_eq!(live.speech, 0);
        assert_eq!(
            words("你好 world 再见"),
            [" 你", "好", " world", " 再", "见"]
        );
    }
}
