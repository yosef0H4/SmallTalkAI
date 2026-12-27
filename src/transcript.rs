//! What was said in a recording and when, and the files it can be saved as. Every platform, the
//! command line and the local server use this one.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub text: String,
    /// Empty when the model does not say when it heard something.
    #[serde(default)]
    pub segments: Vec<Segment>,
}

/// A stretch of speech. Times are seconds from the beginning.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    pub start: f64,
    pub end: f64,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Text,
    Srt,
    Vtt,
    Json,
}

impl Format {
    pub const ALL: [Self; 4] = [Self::Text, Self::Srt, Self::Vtt, Self::Json];
    pub fn id(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Json => "json",
        }
    }
    /// What the names of its files end with.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Text => "txt",
            other => other.id(),
        }
    }
}

/// A line of captions holds this much, and a caption two lines.
const LINE: usize = 42;
const LONGEST: f64 = 7.0;
/// A silence this long ends a caption.
const PAUSE: f64 = 0.8;

impl Segment {
    /// Has no words with times, and is only a piece the engine cut a sound of `length` seconds
    /// into, not something that was said. Engines cut every 25 to 30 seconds.
    pub fn whole(&self, length: f64) -> bool {
        let long = self.end - self.start;
        self.words.is_empty() && (long <= 0.0 || long > length * 0.9 || long > 20.0)
    }
}

impl From<String> for Transcript {
    fn from(text: String) -> Self {
        Self {
            text,
            segments: Vec::new(),
        }
    }
}

impl Transcript {
    pub fn new(segments: Vec<Segment>) -> Self {
        let mut text = String::new();
        for segment in &segments {
            crate::infer::chunks::append_chunk_text(&mut text, &segment.text);
        }
        Self { text, segments }
    }

    pub fn timed(&self) -> bool {
        !self.segments.is_empty()
    }

    /// Adds what was said in the sound from `start` to `end` of the whole recording.
    pub fn append(&mut self, mut part: Self, start: f64, end: f64) {
        if part.text.trim().is_empty() {
            return;
        }
        let timed = part.timed();
        // One part without times keeps its place between the others.
        if !timed && self.timed() {
            part.segments.push(Segment {
                start: 0.0,
                end: end - start,
                text: part.text.trim().to_owned(),
                words: Vec::new(),
            });
        }
        if timed && !self.timed() && !self.text.is_empty() {
            self.segments.push(Segment {
                start: 0.0,
                end: start,
                text: self.text.clone(),
                words: Vec::new(),
            });
        }
        for segment in &mut part.segments {
            segment.start += start;
            segment.end += start;
            for word in &mut segment.words {
                word.start += start;
                word.end += start;
            }
        }
        crate::infer::chunks::append_chunk_text(&mut self.text, &part.text);
        self.segments.append(&mut part.segments);
    }

    /// The transcript as a file of this kind, or nothing when that needs times and there are none.
    pub fn write(&self, format: Format) -> Option<String> {
        match format {
            Format::Text => Some(self.text.clone()),
            Format::Json => Some(format!("{:#}\n", self.json())),
            _ if !self.timed() => None,
            Format::Srt => Some(
                self.captions()
                    .iter()
                    .enumerate()
                    .map(|(at, caption)| {
                        let (start, end) = (clock(caption.start, ','), clock(caption.end, ','));
                        format!(
                            "{}\n{start} --> {end}\n{}\n\n",
                            at + 1,
                            lines(&caption.text)
                        )
                    })
                    .collect(),
            ),
            Format::Vtt => Some(
                std::iter::once("WEBVTT\n\n".to_owned())
                    .chain(self.captions().iter().map(|caption| {
                        let (start, end) = (clock(caption.start, '.'), clock(caption.end, '.'));
                        let text = caption.text.replace('&', "&amp;").replace('<', "&lt;");
                        format!("{start} --> {end}\n{}\n\n", lines(&text))
                    }))
                    .collect(),
            ),
        }
    }

    /// The same shape as `verbose_json` of the OpenAI transcription API.
    pub fn json(&self) -> Value {
        let round = |time: f64| (time * 1000.0).round() / 1000.0;
        if !self.timed() {
            return json!({ "text": self.text });
        }
        let segments = self.captions().into_iter().enumerate().map(|(id, part)| {
            json!({"id":id,"start":round(part.start),"end":round(part.end),"text":part.text})
        });
        let words =
            self.segments.iter().flat_map(|part| &part.words).map(
                |word| json!({"word":word.word,"start":round(word.start),"end":round(word.end)}),
            );
        json!({
            "text":self.text,
            "segments":segments.collect::<Vec<_>>(),
            "words":words.collect::<Vec<_>>(),
        })
    }

    /// Short pieces to show on a video: a sentence or less, at most two lines.
    pub fn captions(&self) -> Vec<Segment> {
        let mut all: Vec<Segment> = Vec::new();
        for segment in &self.segments {
            match placed(segment) {
                Some(words) => split(&segment.text, &words, &mut all),
                None => all.push(Segment {
                    text: segment.text.trim().to_owned(),
                    words: Vec::new(),
                    ..*segment
                }),
            }
        }
        all.retain(|caption| !caption.text.is_empty());
        // Nobody can read a word that shows for a moment.
        for at in 0..all.len() {
            let next = all.get(at + 1).map_or(f64::MAX, |next| next.start);
            let caption = &mut all[at];
            caption.end = caption.end.max(caption.start + 1.0).min(next);
            caption.end = caption.end.max(caption.start + 0.001);
        }
        all
    }
}

/// A word and where it is in the text of its segment, up to the beginning of the next one.
struct Placed {
    start: f64,
    end: f64,
    from: usize,
    to: usize,
}

/// Cutting the text itself keeps its spaces and punctuation, also in languages without spaces.
fn placed(segment: &Segment) -> Option<Vec<Placed>> {
    let mut at = 0;
    let mut words: Vec<Placed> = Vec::new();
    for word in &segment.words {
        let from = at + segment.text[at..].find(word.word.trim())?;
        at = from + word.word.trim().len();
        if let Some(last) = words.last_mut() {
            last.to = from;
        }
        words.push(Placed {
            start: word.start,
            end: word.end,
            from,
            to: segment.text.len(),
        });
    }
    words.first_mut()?.from = 0;
    Some(words)
}

fn split(text: &str, words: &[Placed], all: &mut Vec<Segment>) {
    let piece = |words: &[Placed]| &text[words[0].from..words[words.len() - 1].to];
    let mut push = |words: &[Placed]| {
        all.push(Segment {
            start: words[0].start,
            end: words[words.len() - 1].end,
            text: piece(words).trim().to_owned(),
            words: Vec::new(),
        });
    };
    let mut first = 0;
    for at in 1..words.len() {
        let now = &words[first..at];
        let said = piece(now).trim_end();
        let (last, next) = (&now[now.len() - 1], &words[at]);
        let sentence = said.ends_with(['.', '?', '!', '؟', '。', '？', '！', '…'])
            && (last.end - now[0].start >= 1.0 || width(said) >= LINE / 2);
        if sentence || next.start - last.end >= PAUSE {
            push(now);
            first = at;
        } else if width(piece(&words[first..=at])) > LINE * 2 || next.end - now[0].start > LONGEST {
            // Better after a comma than in the middle of a thought.
            let comma = (now.len() / 2..now.len()).rev().find(|&end| {
                piece(&now[..=end])
                    .trim_end()
                    .ends_with([',', ';', ':', '،', '؛', '、', '，'])
            });
            let cut = first + comma.map_or(now.len(), |end| end + 1);
            push(&words[first..cut]);
            first = cut;
        }
    }
    if first < words.len() {
        push(&words[first..]);
    }
}

/// Chinese, Japanese and Korean letters take the room of two.
fn width(text: &str) -> usize {
    text.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFF60 => 2,
            _ => 1,
        })
        .sum()
}

/// Puts a long caption on two lines of about the same length.
fn lines(text: &str) -> String {
    let all = width(text);
    if all <= LINE {
        return text.to_owned();
    }
    let middle = text
        .match_indices(' ')
        .min_by_key(|(at, _)| (width(&text[..*at]) * 2).abs_diff(all));
    match middle {
        Some((at, _)) => format!("{}\n{}", &text[..at], &text[at + 1..]),
        None => text.to_owned(),
    }
}

fn clock(time: f64, dot: char) -> String {
    let ms = (time.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{dot}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every word takes 0.4 seconds, and `|` is a second of silence.
    fn said(text: &str) -> Transcript {
        let mut at = 0.0;
        let mut words = Vec::new();
        for word in text.split_whitespace() {
            if word == "|" {
                at += 1.0;
                continue;
            }
            words.push(Word {
                // Engines often leave the punctuation out.
                word: word.trim_matches(['.', ',']).to_owned(),
                start: at,
                end: at + 0.4,
            });
            at += 0.4;
        }
        Transcript::new(vec![Segment {
            start: 0.0,
            end: at,
            text: text.replace("| ", ""),
            words,
        }])
    }
    fn texts(transcript: &Transcript) -> Vec<String> {
        let captions = transcript.captions().into_iter();
        captions.map(|caption| caption.text).collect()
    }

    #[test]
    fn captions_end_with_sentences_pauses_and_full_lines() {
        let sentences = said("This is the first one. Here is another. After | a pause.");
        assert_eq!(
            texts(&sentences),
            [
                "This is the first one.",
                "Here is another.",
                "After",
                "a pause."
            ]
        );
        let long = said(
            "when somebody talks for a very long time without ever ending, the words go on and \
             on and on until they do not fit on the screen any more",
        );
        let pieces = texts(&long);
        assert_eq!(
            pieces[0],
            "when somebody talks for a very long time without ever ending,"
        );
        assert_eq!(pieces.join(" "), long.text);
        assert!(long.captions().iter().all(|caption| {
            width(&caption.text) <= LINE * 2 && caption.end - caption.start <= LONGEST
        }));
    }

    #[test]
    fn languages_without_spaces_keep_their_text() {
        let text = "今日は天気がいい。散歩に行きましょう。";
        let words = [
            "今日",
            "は",
            "天気",
            "が",
            "いい",
            "散歩",
            "に",
            "行き",
            "ましょう",
        ];
        let transcript = Transcript::new(vec![Segment {
            start: 0.0,
            end: 9.0,
            text: text.into(),
            words: (0..9)
                .map(|at| Word {
                    word: words[at].into(),
                    start: at as f64 * 0.5,
                    end: at as f64 * 0.5 + 0.5,
                })
                .collect(),
        }]);
        assert_eq!(
            texts(&transcript),
            ["今日は天気がいい。", "散歩に行きましょう。"]
        );
    }

    #[test]
    fn files_have_the_times_of_the_whole_recording() {
        let mut whole = Transcript::default();
        whole.append(said("Good morning everybody."), 0.0, 30.0);
        whole.append(said("Salt & <pepper>."), 3661.5, 3690.0);
        assert_eq!(whole.text, "Good morning everybody. Salt & <pepper>.");
        assert_eq!(
            whole.write(Format::Srt).unwrap(),
            "1\n00:00:00,000 --> 00:00:01,200\nGood morning everybody.\n\n\
             2\n01:01:01,500 --> 01:01:02,700\nSalt & <pepper>.\n\n"
        );
        let vtt = whole.write(Format::Vtt).unwrap();
        assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:01.200\nGood"));
        assert!(vtt.contains("Salt &amp; &lt;pepper>."));
        let json: Value = serde_json::from_str(&whole.write(Format::Json).unwrap()).unwrap();
        assert_eq!(json["words"][3]["start"], 3661.5);
        assert_eq!(json["segments"][1]["text"], "Salt & <pepper>.");
    }

    #[test]
    fn without_times_there_are_no_captions() {
        let mut whole = Transcript::default();
        whole.append(Transcript::from("one".to_owned()), 0.0, 10.0);
        assert!(whole.write(Format::Srt).is_none());
        assert_eq!(whole.json(), json!({"text":"one"}));
        // One part with times gives the others the place of their sound.
        whole.append(said("two"), 10.0, 20.0);
        whole.append(Transcript::from("three".to_owned()), 20.0, 30.0);
        let times: Vec<_> = whole.captions().iter().map(|c| (c.start, c.end)).collect();
        assert_eq!(times, [(0.0, 10.0), (10.0, 11.0), (20.0, 30.0)]);
    }

    #[test]
    fn a_word_that_is_not_in_the_text_keeps_the_segment_whole() {
        let mut transcript = said("It costs twenty dollars today.");
        transcript.segments[0].text = "It costs $20 today.".into();
        assert_eq!(texts(&transcript), ["It costs $20 today."]);
    }

    /// Engines without times still say where they cut the sound, which is no use as captions.
    #[test]
    fn a_piece_the_engine_cut_is_not_a_time() {
        let piece = |start, end| Segment {
            start,
            end,
            ..Segment::default()
        };
        assert!(piece(0.0, 25.0).whole(25.0) && piece(25.0, 50.0).whole(77.0));
        assert!(piece(0.0, 0.0).whole(5.0));
        assert!(!piece(2.0, 6.5).whole(25.0));
    }
}
