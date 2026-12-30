//! Earlybird 29M by Sahil Mahendrakar (MIT), a Moonshine Streaming Tiny that writes a word while
//! it is still being said, and guesses the next ones. English only.
//!
//! The engine is part of this program and runs on one core of the processor.
use super::chunks::{append_chunk_text, pcm_energy, SAMPLE_RATE};
use super::earlybird_network::{Line, Network, Next, STEP};
use super::rewritten::{same, Rewritten};
use crate::transcript::{Segment, Transcript, Word};
use anyhow::{Context, Result};
use std::path::Path;

/// The least new sound to work on. Twice as much is half the work, which a phone's battery is
/// glad about, and hardly anybody sees the difference.
const PIECE: usize = if cfg!(target_os = "android") {
    2 * STEP
} else {
    STEP
};

const fn ms(milliseconds: usize) -> usize {
    SAMPLE_RATE as usize * milliseconds / 1000
}
/// The work grows with the line. So one that goes on is cut at a short silence in it, and when
/// there is none for a while, at its quietest moment.
const LONG: usize = ms(5_000);
const LONGEST: usize = ms(9_000);
/// Not so close to the ends, where the model would miss what belongs together.
const EDGE: usize = ms(1_000);
/// A recording is not in a hurry, and the model hears more of what belongs together.
const LONGEST_PART: usize = ms(15_000);
const WINDOW: usize = ms(160);
/// Sound without a new word for this long is something else, such as music.
const NOTHING_NEW: usize = ms(3_500);
/// A guess shows when it is at least this likely to be right.
const LIKELY: f32 = 0.5;

pub struct Earlybird {
    network: Network,
    line: Line,
    /// All sound of the line, also what is short of a step.
    sound: Vec<i16>,
    /// Where in the line its text last changed.
    changed: usize,
}

impl Earlybird {
    pub fn load(model: &Path) -> Result<Self> {
        let network = Network::load(model, &crate::models::tokenizer_path(model));
        Ok(Self {
            network: network.context("loading Earlybird")?,
            line: Line::default(),
            sound: Vec::new(),
            changed: 0,
        })
    }

    /// Hears the next sound of a line and writes it again, as [`Rewritten`]. After `ends` the
    /// next sound starts a new line.
    pub fn stream_pcm16_16k(&mut self, samples: &[i16], ends: bool) -> String {
        let mut answer = Rewritten::default();
        self.sound.extend_from_slice(samples);
        loop {
            let heard = self.line.samples;
            let new = self.sound.len() - heard;
            let new = if ends { new } else { new / PIECE * PIECE };
            if new > 0 {
                let before = self.line.tokens.clone();
                let sound = to_floats(&self.sound[heard..heard + new]);
                let next = if ends { Next::Nothing } else { Next::Guess };
                self.network.step(&mut self.line, &sound, next);
                if self.line.tokens != before {
                    self.changed = self.line.samples;
                }
            }
            let heard = &self.sound[..self.line.samples];
            let end = if heard.len() - self.changed >= NOTHING_NEW {
                heard.len()
            } else if let Some(cut) = cut(heard) {
                self.network.end_at(&mut self.line, cut);
                cut
            } else {
                break;
            };
            let text = self.text();
            append_chunk_text(&mut answer.done, &text);
            self.sound.drain(..end);
            self.start_line();
        }
        answer.line = self.text();
        if ends {
            self.sound.clear();
            self.start_line();
        } else {
            answer.guess = self.guess();
        }
        answer.to_text()
    }

    fn start_line(&mut self) {
        self.line = Line::default();
        self.changed = 0;
    }
    fn text(&self) -> String {
        let text = self.network.text(self.line.tokens.iter().copied());
        text.trim().to_owned()
    }

    /// The next words, as far as they are likely.
    fn guess(&self) -> String {
        let guess = &self.line.guess;
        let (mut likely, mut sure) = (0, 1.0);
        for (at, (_, chance)) in guess.iter().enumerate() {
            sure *= chance;
            let next = guess.get(at + 1);
            let whole = next.is_none_or(|(token, _)| self.network.starts_word(*token));
            if sure < LIKELY {
                break;
            } else if whole {
                (likely, sure) = (at + 1, 1.0);
            }
        }
        let text = self.network.text(guess[..likely].iter().map(|one| one.0));
        text.trim().to_owned()
    }

    pub fn transcribe_pcm16_16k(&self, samples: &[i16]) -> String {
        let mut all = String::new();
        for part in parts(samples) {
            append_chunk_text(&mut all, &self.network.write_once(&to_floats(part)));
        }
        all
    }

    /// What was said, with the time of every word: a word appears about when it ends.
    pub fn transcribe_timed(&self, samples: &[f32]) -> Transcript {
        const LISTEN: usize = 2 * STEP;
        let seconds = |samples: usize| samples as f64 / f64::from(SAMPLE_RATE);
        let mut start = 0;
        let mut segments = Vec::new();
        let samples: Vec<i16> = samples.iter().map(|one| (one * 32768.0) as i16).collect();
        for part in parts(&samples) {
            let mut line = Line::default();
            let mut ends: Vec<(String, usize)> = Vec::new();
            for sound in part.chunks(LISTEN) {
                let last = line.samples + sound.len() == part.len();
                let next = if last { Next::Nothing } else { Next::More };
                self.network.step(&mut line, &to_floats(sound), next);
                let text = self.network.text(line.tokens.iter().copied());
                let last = ends.len();
                let words = text.split_whitespace().enumerate().map(|(at, word)| {
                    // A comma, or a better spelling, may come later than the word.
                    let old = ends.get(at);
                    let old = old.filter(|old| at + 1 < last || same(&old.0, word));
                    let end = old.map_or(start + line.samples, |old| old.1);
                    (word.to_owned(), end)
                });
                ends = words.collect();
            }
            let mut words: Vec<Word> = Vec::new();
            for (word, end) in ends {
                let end = seconds(end);
                let usual = 0.1 + 0.06 * word.chars().count() as f64;
                let before = words.last().map_or(seconds(start), |word| word.end);
                words.push(Word {
                    word,
                    start: (end - usual).max(before).min(end),
                    end,
                });
            }
            if let (Some(first), Some(last)) = (words.first(), words.last()) {
                segments.push(Segment {
                    start: first.start,
                    end: last.end,
                    text: self
                        .network
                        .text(line.tokens.iter().copied())
                        .trim()
                        .to_owned(),
                    words,
                });
            }
            start += part.len();
        }
        Transcript::new(segments)
    }
}

impl Network {
    /// The text of sound that is all there.
    fn write_once(&self, sound: &[f32]) -> String {
        let mut line = Line::default();
        self.step(&mut line, sound, Next::Nothing);
        self.text(line.tokens.iter().copied()).trim().to_owned()
    }
}

fn to_floats(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&one| f32::from(one) / 32768.0)
        .collect()
}

/// Where to cut a line that goes on, if it should be.
fn cut(line: &[i16]) -> Option<usize> {
    if line.len() < LONG {
        return None;
    }
    let place = quietest(&line[..line.len() - EDGE], 2 * EDGE);
    let level = |sound: &[i16]| pcm_energy(sound.iter().copied()) / sound.len() as u64;
    let silent = level(&line[place - WINDOW / 2..][..WINDOW]) * 10 < level(line);
    (silent || line.len() >= LONGEST).then_some(place)
}

/// The middle of the quietest moment after `from`.
fn quietest(line: &[i16], from: usize) -> usize {
    let windows = line[from..].as_chunks::<WINDOW>().0.iter().enumerate();
    windows
        .min_by_key(|(_, sound)| pcm_energy(sound.iter().copied()))
        .map_or(line.len(), |(at, _)| from + at * WINDOW + WINDOW / 2)
}

/// Cuts a recording where it is quiet.
fn parts(mut samples: &[i16]) -> impl Iterator<Item = &[i16]> {
    std::iter::from_fn(move || {
        let end = match samples.len() {
            0 => return None,
            all if all <= LONGEST_PART => all,
            _ => quietest(&samples[..LONGEST_PART], LONGEST_PART / 2),
        };
        let (part, rest) = samples.split_at(end);
        samples = rest;
        Some(part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_sound_is_cut_where_it_is_quiet_and_none_is_lost() {
        let mut sound = vec![1_000; ms(40_000)];
        sound[ms(9_000)..ms(9_100)].fill(0);
        let lengths: Vec<usize> = parts(&sound).map(<[i16]>::len).collect();
        assert!((ms(8_950)..=ms(9_100)).contains(&lengths[0]), "{lengths:?}");
        assert_eq!(lengths.iter().sum::<usize>(), sound.len());
        assert!(lengths.iter().all(|part| *part <= LONGEST_PART));
        // A line needs a silence, or a good length.
        let mut line = vec![1_000; ms(9_500)];
        assert_eq!(cut(&line[..ms(6_000)]), None);
        assert!(cut(&line).is_some());
        line[ms(3_000)..ms(3_400)].fill(0);
        assert_eq!(cut(&line[..ms(4_900)]), None);
        let place = cut(&line[..ms(6_000)]).unwrap();
        assert!((ms(3_000)..=ms(3_400)).contains(&place), "{place}");
    }

    /// EARLYBIRD=model.safetensors EARLYBIRD_WAV=16khz-mono.wav
    #[test]
    #[ignore = "needs a downloaded model"]
    fn a_line_in_pieces_ends_like_the_whole_recording() {
        let file = |name: &str| std::path::PathBuf::from(std::env::var(name).unwrap());
        let mut engine = Earlybird::load(&file("EARLYBIRD")).unwrap();
        let sound = hound::WavReader::open(file("EARLYBIRD_WAV")).unwrap();
        let sound: Vec<i16> = sound.into_samples().map(Result::unwrap).collect();
        let sound = &sound[..sound.len().min(ms(4_900))];
        let whole = engine.transcribe_pcm16_16k(sound);
        for piece in sound.chunks(700) {
            engine.stream_pcm16_16k(piece, false);
        }
        let last = Rewritten::parse(&engine.stream_pcm16_16k(&[], true)).unwrap();
        println!("{whole}");
        assert!(!whole.is_empty() && last.done.is_empty() && last.guess.is_empty());
        assert_eq!(last.line, whole);
        assert_eq!(engine.transcribe_timed(&to_floats(sound)).text, whole);
    }
}
