//! The network of [`super::earlybird`]: sound goes in, 80 ms at a time, and the text of the whole
//! line comes out, with a guess of what comes next.
//!
//! It does the same as the `earlybird.py` that comes with the model (MIT). It is so small that
//! one core is enough, and that a graphics card is hardly quicker.
use super::sums::{add_chances, attend, even_out, gelu, largest, silu, Weights, BLOCK, GROUP};
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::Path;

/// Samples of one step, 80 ms.
pub const STEP: usize = 1280;
const FRAME: usize = 80;
const WIDTH: usize = 320;
const HEADS: usize = 8;
const HEAD: usize = WIDTH / HEADS;
/// How much of a head tells the position.
const TURNED: usize = 32;
const VOCABULARY: usize = 19_007;
const BEGIN: usize = 1;
const END: usize = 2;
const KERNEL: usize = 5;
/// Each encoder layer looks this many frames back, itself included, and this many ahead.
const BACK: usize = 16;
const AHEAD: [usize; 6] = [3, 3, 0, 0, 3, 3];
/// A word that has not changed for this many samples stays until the line ends. With more or
/// less of it, as many words are right.
const SETTLED: usize = 16 * 1200;
const GUESSED_WORDS: usize = 2;
/// Before this many samples there is nothing to write yet.
const FIRST: usize = 16 * 240;

struct Layer {
    weights: Weights,
    bias: Vec<f32>,
}
impl Layer {
    fn of(&self, rows: &[f32]) -> Vec<f32> {
        let height = self.weights.height();
        let mut out = vec![0.0; rows.len() / self.weights.width * height];
        self.weights.multiply(rows, &mut out);
        if !self.bias.is_empty() {
            for row in out.chunks_exact_mut(height) {
                add(row, &self.bias);
            }
        }
        out
    }
}
fn add(to: &mut [f32], other: &[f32]) {
    to.iter_mut()
        .zip(other)
        .for_each(|(to, other)| *to += other);
}
/// Evens out rows before a layer, with the scale of every place.
struct Norm(Vec<f32>);
impl Norm {
    fn of(&self, rows: &[f32]) -> Vec<f32> {
        let mut rows = rows.to_vec();
        even_out(&mut rows, &self.0);
        rows
    }
}

/// Rows of every head on their own.
type Heads = [Vec<f32>; HEADS];
fn heads(rows: &[f32]) -> Heads {
    std::array::from_fn(|head| {
        let own = rows
            .as_chunks::<WIDTH>()
            .0
            .iter()
            .map(|row| &row[head * HEAD..][..HEAD]);
        own.flatten().copied().collect()
    })
}
/// What can be looked at, and what is found there.
#[derive(Clone, Default)]
struct Keys {
    keys: Heads,
    values: Heads,
}
impl Keys {
    fn add(&mut self, more: Keys) {
        let all = self.keys.iter_mut().chain(&mut self.values);
        for (old, new) in all.zip(more.keys.iter().chain(&more.values)) {
            old.extend_from_slice(new);
        }
    }
    fn len(&self) -> usize {
        self.keys[0].len() / HEAD
    }
    fn truncate(&mut self, count: usize) {
        let all = self.keys.iter_mut().chain(&mut self.values);
        all.for_each(|one| one.truncate(count * HEAD));
    }
}
struct Attention {
    question: Layer,
    key: Layer,
    value: Layer,
    out: Layer,
}
impl Attention {
    fn keys(&self, rows: &[f32]) -> Keys {
        Keys {
            keys: heads(&self.key.of(rows)),
            values: heads(&self.value.of(rows)),
        }
    }
    fn of(
        &self,
        questions: &Heads,
        at: &Keys,
        seen: &dyn Fn(usize) -> std::ops::Range<usize>,
    ) -> Vec<f32> {
        let count = questions[0].len() / HEAD;
        let mut all = vec![0.0; count * WIDTH];
        let mut own = vec![0.0; count * HEAD];
        for head in 0..HEADS {
            own.fill(0.0);
            let (keys, values) = (&at.keys[head], &at.values[head]);
            attend(&questions[head], keys, values, HEAD, seen, &mut own);
            for (row, own) in all
                .as_chunks_mut::<WIDTH>()
                .0
                .iter_mut()
                .zip(own.as_chunks::<HEAD>().0)
            {
                row[head * HEAD..][..HEAD].copy_from_slice(own);
            }
        }
        self.out.of(&all)
    }
}
struct EncoderLayer {
    before: Norm,
    attention: Attention,
    between: Norm,
    widen: Layer,
    narrow: Layer,
}
struct DecoderLayer {
    before: Norm,
    itself: Attention,
    between: Norm,
    sound: Attention,
    last: Norm,
    widen: Layer,
    narrow: Layer,
}

pub struct Network {
    loudness: f32,
    frames: Layer,
    /// Convolutions, as layers that see all rows under the kernel at once.
    convolutions: [Layer; 2],
    encoder: Vec<EncoderLayer>,
    encoded: Norm,
    positions: Weights,
    words: Layer,
    decoder: Vec<DecoderLayer>,
    decoded: Norm,
    vocabulary: Vec<Vec<u8>>,
}

/// The file of the model: the length of a list, the list, and the numbers it tells about.
struct Stored<'a> {
    list: Value,
    numbers: &'a [u8],
    /// How the numbers of each layer are packed.
    about: Value,
}
impl<'a> Stored<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        let (length, rest) = bytes.split_first_chunk()?;
        let (list, numbers) = rest.split_at_checked(u64::from_le_bytes(*length) as usize)?;
        let list: Value = serde_json::from_slice(list).ok()?;
        let about = list["__metadata__"]["earlybird"].as_str()?;
        Some(Self {
            about: serde_json::from_str(about).ok()?,
            list,
            numbers,
        })
    }
    fn bytes(&self, name: &str, kind: &str) -> Result<&'a [u8]> {
        let entry = &self.list[name];
        let place = |at: usize| Some(entry["data_offsets"][at].as_u64()? as usize);
        let range = place(0).zip(place(1)).filter(|_| entry["dtype"] == kind);
        range
            .and_then(|(from, to)| self.numbers.get(from..to))
            .with_context(|| format!("the model has no {name}"))
    }
    fn halves(&self, name: &str) -> Result<Vec<f32>> {
        let halves = self.bytes(name, "F16")?.as_chunks::<2>().0.iter();
        Ok(halves
            .map(|half| from_half(u16::from_le_bytes(*half)))
            .collect())
    }
    fn weights(&self, name: &str) -> Result<Weights> {
        let about = &self.about[name];
        let number = |of: &Value| of.as_u64().map(|n| n as usize);
        let shape = about["shape"]
            .as_array()
            .with_context(|| format!("{name} is missing"))?;
        let shape: Vec<usize> = shape.iter().filter_map(number).collect();
        let (count, height) = (shape.iter().product::<usize>(), shape[0]);
        let width = count / height;
        let codes = self.bytes(&format!("{name}.q"), "U8")?.to_vec();
        let packed = match number(&about["bits"]) {
            Some(4) => true,
            Some(8) => false,
            other => anyhow::bail!("{name} has {other:?} bits"),
        };
        let scales = self.halves(&format!("{name}.s"))?;
        let zeros = self.halves(&format!("{name}.z"))?;
        anyhow::ensure!(
            codes.len() == if packed { count / 2 } else { count }
                && (!packed || width.is_multiple_of(BLOCK))
                && number(&about["n"]) == Some(width)
                && number(&about["group"]) == Some(GROUP)
                && scales.len() == height * width.div_ceil(GROUP)
                && zeros.len() == scales.len(),
            "{name} has another size"
        );
        Ok(Weights {
            codes,
            packed,
            groups: scales.into_iter().zip(zeros).collect(),
            width,
        })
    }
    fn layer(&self, name: &str, bias: bool) -> Result<Layer> {
        let bias = bias
            .then(|| self.halves(&format!("{name}.bias")))
            .transpose()?;
        Ok(Layer {
            weights: self.weights(&format!("{name}.weight"))?,
            bias: bias.unwrap_or_default(),
        })
    }
    fn attention(&self, name: &str) -> Result<Attention> {
        Ok(Attention {
            question: self.layer(&format!("{name}.q_proj"), false)?,
            key: self.layer(&format!("{name}.k_proj"), false)?,
            value: self.layer(&format!("{name}.v_proj"), false)?,
            out: self.layer(&format!("{name}.o_proj"), false)?,
        })
    }
    fn norm(&self, name: &str) -> Result<Norm> {
        let mut scales = self.halves(name)?;
        anyhow::ensure!(scales.len() == WIDTH, "{name} has another size");
        // The encoder keeps how far its scales are from one.
        if name.ends_with("gamma") {
            scales.iter_mut().for_each(|scale| *scale += 1.0);
        }
        Ok(Norm(scales))
    }
}
fn from_half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let (exponent, fraction) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    sign * match exponent {
        0 => fraction * 2_f32.powi(-24),
        _ => (1024.0 + fraction) * 2_f32.powi(exponent - 25),
    }
}

/// The bytes of every token. "▁" is a space, and "<0x41>" one byte.
fn vocabulary(file: &Path) -> Result<Vec<Vec<u8>>> {
    let file: Value = serde_json::from_slice(&std::fs::read(file)?)?;
    let mut all = vec![Vec::new(); VOCABULARY];
    for (text, id) in file["model"]["vocab"].as_object().context("no words")? {
        let byte = text
            .strip_prefix("<0x")
            .and_then(|text| text.strip_suffix('>'));
        let byte = byte.and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(entry) = id.as_u64().and_then(|id| all.get_mut(id as usize)) {
            *entry = match byte {
                Some(byte) => vec![byte],
                None => text.replace('▁', " ").into_bytes(),
            };
        }
    }
    let added = file["added_tokens"].as_array().into_iter().flatten();
    for id in added
        .filter(|one| one["special"] == true)
        .filter_map(|one| one["id"].as_u64())
    {
        if let Some(entry) = all.get_mut(id as usize) {
            entry.clear();
        }
    }
    Ok(all)
}

/// What comes after the sound of a step.
#[derive(Clone, Copy, PartialEq)]
pub enum Next {
    /// More sound. The model guesses the words in it.
    Guess,
    More,
    Nothing,
}

/// One line of speech.
pub struct Line {
    pub samples: usize,
    /// Samples short of a whole frame.
    rest: Vec<f32>,
    before: [Heard; 2],
    /// The finished output of the front end and of each layer, as much as is still looked at,
    /// and how many rows there were in all.
    finished: [(Vec<f32>, usize); AHEAD.len() + 1],
    /// The finished sound for each decoder layer.
    sound: Vec<Keys>,
    /// What the decoder read at the last step: the text, its end, and the guess. And what it
    /// remembers of that.
    written: Vec<usize>,
    past: Vec<Keys>,
    pub tokens: Vec<usize>,
    /// After how many samples each token got its place.
    since: Vec<usize>,
    /// What may come next, and how likely that is.
    pub guess: Vec<(usize, f32)>,
}
impl Default for Line {
    fn default() -> Self {
        let heard = |width| Heard {
            recent: Vec::new(),
            width,
            seen: 0,
        };
        Self {
            samples: 0,
            rest: Vec::new(),
            before: [heard(WIDTH), heard(2 * WIDTH)],
            finished: Default::default(),
            sound: Vec::new(),
            written: Vec::new(),
            past: Vec::new(),
            tokens: Vec::new(),
            since: Vec::new(),
            guess: Vec::new(),
        }
    }
}
/// The newest rows that went into a convolution. `seen` counts all of them.
struct Heard {
    recent: Vec<f32>,
    width: usize,
    seen: usize,
}

impl Network {
    pub fn load(model: &Path, tokenizer: &Path) -> Result<Self> {
        let bytes = std::fs::read(model)?;
        let file = Stored::open(&bytes).context("this is not an Earlybird model")?;
        let encoder = (0..AHEAD.len()).map(|at| {
            let name = format!("model.encoder.layers.{at}");
            Ok(EncoderLayer {
                before: file.norm(&format!("{name}.input_layernorm.gamma"))?,
                attention: file.attention(&format!("{name}.self_attn"))?,
                between: file.norm(&format!("{name}.post_attention_layernorm.gamma"))?,
                widen: file.layer(&format!("{name}.mlp.fc1"), true)?,
                narrow: file.layer(&format!("{name}.mlp.fc2"), true)?,
            })
        });
        let decoder = (0..6).map(|at| {
            let name = format!("model.decoder.layers.{at}");
            Ok(DecoderLayer {
                before: file.norm(&format!("{name}.input_layernorm.weight"))?,
                itself: file.attention(&format!("{name}.self_attn"))?,
                between: file.norm(&format!("{name}.post_attention_layernorm.weight"))?,
                sound: file.attention(&format!("{name}.encoder_attn"))?,
                last: file.norm(&format!("{name}.final_layernorm.weight"))?,
                widen: file.layer(&format!("{name}.mlp.fc1"), true)?,
                narrow: file.layer(&format!("{name}.mlp.fc2"), true)?,
            })
        });
        let words = file.layer("model.decoder.embed_tokens", false)?;
        anyhow::ensure!(
            words.weights.height() == VOCABULARY && words.weights.packed,
            "another vocabulary"
        );
        Ok(Self {
            loudness: file.halves("model.encoder.embedder.comp.log_k")?[0].exp(),
            frames: file.layer("model.encoder.embedder.linear", false)?,
            convolutions: [
                file.layer("model.encoder.embedder.conv1", true)?,
                file.layer("model.encoder.embedder.conv2", true)?,
            ],
            encoder: encoder.collect::<Result<_>>()?,
            encoded: file.norm("model.encoder.final_norm.gamma")?,
            positions: file.weights("model.decoder.pos_emb.weight")?,
            words,
            decoder: decoder.collect::<Result<_>>()?,
            decoded: file.norm("model.decoder.norm.weight")?,
            vocabulary: vocabulary(tokenizer)?,
        })
    }

    pub fn starts_word(&self, token: usize) -> bool {
        self.vocabulary[token].first() == Some(&b' ')
    }

    /// The words of some tokens.
    pub fn text(&self, tokens: impl Iterator<Item = usize>) -> String {
        let bytes: Vec<u8> = tokens
            .flat_map(|token| &self.vocabulary[token])
            .copied()
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Runs a convolution of stride 2 over new rows. With `keep`, they count as heard.
    fn convolve(&self, which: usize, heard: &mut Heard, new: &[f32], keep: bool) -> Vec<f32> {
        let width = heard.width;
        let total = heard.seen + new.len() / width;
        let mut rows = std::mem::take(&mut heard.recent);
        let old = rows.len();
        rows.extend_from_slice(new);
        let first = total - rows.len() / width;
        let (from, to) = (heard.seen.div_ceil(2), total.div_ceil(2));
        let mut under = vec![0.0; (to - from) * KERNEL * width];
        for (at, under) in (from..to).zip(under.chunks_exact_mut(KERNEL * width)) {
            for place in 0..KERNEL {
                // The last row under the kernel is number 2 * at. Before the first is silence.
                let Some(row) = (2 * at + place + 1).checked_sub(KERNEL + first) else {
                    continue;
                };
                let row = &rows[row * width..][..width];
                for (under, value) in under.as_chunks_mut::<KERNEL>().0.iter_mut().zip(row) {
                    under[place] = *value;
                }
            }
        }
        if keep {
            let kept = (2 * to).saturating_sub(KERNEL - 1).max(first);
            heard.recent = rows[(kept - first) * width..].to_vec();
            heard.seen = total;
        } else {
            rows.truncate(old);
            heard.recent = rows;
        }
        self.convolutions[which].of(&under)
    }

    /// The rows of new sound, and those that silence after it would give.
    fn listen(&self, line: &mut Line, sound: &[f32]) -> (Vec<f32>, Vec<f32>) {
        line.rest.extend_from_slice(sound);
        let whole = line.rest.len() / FRAME * FRAME;
        let mut frames: Vec<f32> = line.rest.drain(..whole).collect();
        for frame in frames.as_chunks_mut::<FRAME>().0 {
            let mean = frame.iter().sum::<f32>() / FRAME as f32;
            frame.iter_mut().for_each(|x| *x -= mean);
            let power = frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32;
            let scale = self.loudness / (power + 1e-6).sqrt();
            frame.iter_mut().for_each(|x| *x = (*x * scale).asinh());
        }
        let [first, second] = &mut line.before;
        let mut rows = self.frames.of(&frames);
        silu(&mut rows);
        let mut rows = self.convolve(0, first, &rows, true);
        silu(&mut rows);
        let new = self.convolve(1, second, &rows, true);
        if first.seen == 0 {
            return (new, Vec::new());
        }
        // As much silence as the kernels reach.
        let silence = |seen: usize| (seen + KERNEL - 2) / 2 * 2 + 1 - seen;
        let mut rows = self.convolve(0, first, &vec![0.0; silence(first.seen) * WIDTH], false);
        silu(&mut rows);
        let more = silence(second.seen + rows.len() / second.width);
        rows.resize(rows.len() + more * second.width, 0.0);
        (new, self.convolve(1, second, &rows, false))
    }

    fn encode_layer(&self, at: usize, rows: &[f32], skipped: usize) -> Vec<f32> {
        let layer = &self.encoder[at];
        let count = rows.len() / WIDTH;
        let even = layer.before.of(rows);
        let keys = layer.attention.keys(&even);
        let questions = heads(&layer.attention.question.of(&even[skipped * WIDTH..]));
        let seen = |row: usize| {
            let own = skipped + row;
            (own + 1).saturating_sub(BACK)..(own + 1 + AHEAD[at]).min(count)
        };
        let mut out = layer.attention.of(&questions, &keys, &seen);
        add(&mut out, &rows[skipped * WIDTH..]);
        let mut wide = layer.widen.of(&layer.between.of(&out));
        gelu(&mut wide);
        add(&mut out, &layer.narrow.of(&wide));
        out
    }

    /// Encodes new sound: what is finished, and what later sound may still change.
    fn encode(&self, line: &mut Line, sound: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let (mut new, mut unsure) = self.listen(line, sound);
        for at in 0..AHEAD.len() {
            // Up to here the next layer is finished, and it looks a little further back.
            let done = line.finished[at + 1].1;
            let (kept, seen) = &mut line.finished[at];
            kept.extend_from_slice(&new);
            *seen += new.len() / WIDTH;
            let first = *seen - kept.len() / WIDTH;
            let low = done.saturating_sub(BACK - 1).max(first);
            kept.drain(..(low - first) * WIDTH);
            let rows = [&kept[..], &unsure].concat();
            if rows.len() / WIDTH <= done - low {
                return Default::default();
            }
            new = self.encode_layer(at, &rows, done - low);
            let sure = seen.saturating_sub(AHEAD[at] + done) * WIDTH;
            unsure = new.split_off(sure.min(new.len()));
        }
        (new, unsure)
    }

    /// What the decoder looks at for encoded sound that begins at row `start`.
    fn sound_keys(&self, rows: &[f32], start: usize) -> Vec<Keys> {
        let mut rows = self.encoded.of(rows);
        for (at, row) in rows.as_chunks_mut::<WIDTH>().0.iter_mut().enumerate() {
            add(row, &self.positions.row(start + at));
        }
        self.decoder
            .iter()
            .map(|layer| layer.sound.keys(&rows))
            .collect()
    }

    /// The scores of what follows each token.
    fn decode(&self, tokens: &[usize], past: &mut [Keys], sound: &[Keys]) -> Vec<f32> {
        let start = past[0].len();
        let rows = tokens
            .iter()
            .flat_map(|token| self.words.weights.row(*token));
        let mut rows: Vec<f32> = rows.collect();
        let angles: Vec<(f32, f32)> = (start..start + tokens.len())
            .flat_map(|place| {
                (0..TURNED / 2).map(move |at| {
                    let speed = 10_000_f32.powf(-((2 * at) as f32) / TURNED as f32);
                    (place as f32 * speed).sin_cos()
                })
            })
            .collect();
        let turn = |heads: &mut Heads| {
            let places = heads.iter_mut().flat_map(|head| {
                head.as_chunks_mut::<HEAD>()
                    .0
                    .iter_mut()
                    .zip(angles.as_chunks::<{ TURNED / 2 }>().0)
            });
            for (row, angles) in places {
                for (pair, (sin, cos)) in row.as_chunks_mut::<2>().0.iter_mut().zip(angles) {
                    let [a, b] = *pair;
                    *pair = [a * cos - b * sin, a * sin + b * cos];
                }
            }
        };
        for ((layer, past), sound) in self.decoder.iter().zip(past).zip(sound) {
            let even = layer.before.of(&rows);
            let mut questions = heads(&layer.itself.question.of(&even));
            let mut new = layer.itself.keys(&even);
            turn(&mut questions);
            turn(&mut new.keys);
            past.add(new);
            add(
                &mut rows,
                &layer.itself.of(&questions, past, &|row| 0..start + row + 1),
            );
            let questions = heads(&layer.sound.question.of(&layer.between.of(&rows)));
            add(
                &mut rows,
                &layer.sound.of(&questions, sound, &|_| 0..sound.len()),
            );
            let wide = layer.widen.of(&layer.last.of(&rows));
            let mut through = Vec::with_capacity(wide.len() / 2);
            for row in wide.as_chunks::<{ 8 * WIDTH }>().0 {
                let (value, gate) = row.split_at(4 * WIDTH);
                let from = through.len();
                through.extend_from_slice(gate);
                silu(&mut through[from..]);
                through[from..]
                    .iter_mut()
                    .zip(value)
                    .for_each(|(x, value)| *x *= value);
            }
            add(&mut rows, &layer.narrow.of(&through));
        }
        self.words.of(&self.decoded.of(&rows))
    }

    /// Hears more of a line and writes its end again, or all of it when this is the last of it.
    pub fn step(&self, line: &mut Line, sound: &[f32], next: Next) {
        line.samples += sound.len();
        let (new, unsure) = self.encode(line, sound);
        let done = &mut line.finished[AHEAD.len()].1;
        let start = *done;
        *done += new.len() / WIDTH;
        let done = *done;
        line.sound.resize(self.decoder.len(), Keys::default());
        for (old, new) in line.sound.iter_mut().zip(self.sound_keys(&new, start)) {
            old.add(new);
        }
        if line.samples < FIRST {
            return;
        }
        for (old, new) in line.sound.iter_mut().zip(self.sound_keys(&unsure, done)) {
            old.add(new);
        }
        self.write(line, next);
        line.sound.iter_mut().for_each(|keys| keys.truncate(done));
    }

    /// Writes a line as if it had ended earlier, after so many samples.
    pub fn end_at(&self, line: &mut Line, samples: usize) {
        line.samples = samples;
        let frames = samples / (4 * FRAME);
        line.sound.iter_mut().for_each(|keys| keys.truncate(frames));
        self.write(line, Next::Nothing);
    }

    /// Writes the likeliest text for the sound, and then its guess.
    ///
    /// Most of it is what the last step wrote. So the decoder gets all of that at once, and
    /// only goes token by token where it now says something else. While the line goes on, the
    /// decoder leaves alone what it has not changed for a while: that is most of the work.
    fn write(&self, line: &mut Line, next: Next) {
        // Nobody says more tokens in this time.
        let most = line.samples * 13 / 32_000 + 4;
        let settled = |since: &&usize| **since + SETTLED <= line.samples;
        let sure = match next {
            Next::Nothing => 0,
            _ => line.since.iter().take_while(settled).count(),
        };
        let old = std::mem::take(&mut line.written);
        let mut past = std::mem::take(&mut line.past);
        past.resize(self.decoder.len(), Keys::default());
        past.iter_mut().for_each(|keys| keys.truncate(sure));
        let mut writer = Writer {
            model: self,
            sound: &line.sound,
            past,
            asked: old[..sure].to_vec(),
            old,
            scores: Vec::new(),
            used: sure,
        };
        let before = line.tokens.clone();
        line.tokens.truncate(sure);
        line.guess.clear();
        let mut token = line.tokens.last().copied().unwrap_or(BEGIN);
        while line.tokens.len() < most {
            token = likeliest(writer.after(token));
            if token == END {
                break;
            }
            line.tokens.push(token);
        }
        let same = before.iter().zip(&line.tokens);
        let same = same.take_while(|(old, new)| old == new).count();
        line.since.truncate(same);
        line.since.resize(line.tokens.len(), line.samples);
        if next == Next::Guess && token == END {
            let mut words = 0;
            for _ in 0..4 * GUESSED_WORDS + 2 {
                let scores = writer.after(token);
                token = likeliest(scores);
                words += usize::from(self.starts_word(token));
                if token == END || words > GUESSED_WORDS {
                    break;
                }
                let mut all = 0.0;
                add_chances(scores, scores[token], &mut all);
                line.guess.push((token, 1.0 / all));
            }
        }
        line.written = writer.asked;
        line.past = writer.past;
    }
}

/// Goes through a text token by token, and looks ahead with the text of the last step.
struct Writer<'a> {
    model: &'a Network,
    sound: &'a [Keys],
    past: Vec<Keys>,
    old: Vec<usize>,
    /// The tokens that went through the decoder, and the scores after the last of them.
    asked: Vec<usize>,
    scores: Vec<f32>,
    /// How many of `asked` were right.
    used: usize,
}
impl Writer<'_> {
    /// The scores of what follows the text so far and this token.
    fn after(&mut self, token: usize) -> &[f32] {
        if self.asked.get(self.used) != Some(&token) {
            self.asked.truncate(self.used);
            self.past
                .iter_mut()
                .for_each(|keys| keys.truncate(self.used));
            // The old text may go on the same way from here, or from a little later.
            let later = self.old.get(self.used..).unwrap_or_default();
            let same = later.iter().position(|&old| old == token);
            let next = same.map_or(std::slice::from_ref(&token), |at| &later[at..]);
            self.asked.extend_from_slice(next);
            self.scores = self.model.decode(next, &mut self.past, self.sound);
        }
        self.used += 1;
        let left = self.asked.len() - self.used;
        let end = self.scores.len() - left * VOCABULARY;
        &self.scores[end - VOCABULARY..end]
    }
}

fn likeliest(scores: &[f32]) -> usize {
    let most = largest(scores);
    scores
        .iter()
        .position(|&score| score == most)
        .unwrap_or(END)
}
