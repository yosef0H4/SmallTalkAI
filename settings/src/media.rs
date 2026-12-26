//! Turns a file into text: images are read, recordings are transcribed, the rest is text already.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use smalltalkai::settings::Backend;
use std::path::Path;
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

const RATE: f64 = 16_000.0;
const MAX_TEXT: u64 = 1024 * 1024;
pub const AUDIO: &[&str] = &["wav", "mp3", "m4a", "mp4", "aac", "flac", "ogg", "oga"];
pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];
pub const TEXT: &[&str] = &["txt", "md", "srt", "vtt", "csv", "json", "log"];

pub fn read(backend: &Backend, path: &Path) -> Result<String> {
    let kind = path
        .extension()
        .and_then(|end| end.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let ask = |operation: &str, path: &Path| -> Result<String> {
        let answer: Value = backend.call(operation, json!({ "path": path }))?;
        Ok(answer["text"].as_str().unwrap_or_default().to_owned())
    };
    if IMAGES.contains(&&*kind) {
        let smaller = Scratch(
            std::env::temp_dir().join(format!("smalltalkai-open-{}.png", std::process::id())),
        );
        let small = shrink(path, &smaller.0)?;
        return ask("reader-ocr", if small { path } else { &smaller.0 });
    }
    if AUDIO.contains(&&*kind) {
        let wav = Scratch(
            std::env::temp_dir().join(format!("smalltalkai-open-{}.wav", std::process::id())),
        );
        decode(path, &wav.0)?;
        return ask("reader-transcribe", &wav.0);
    }
    anyhow::ensure!(path.metadata()?.len() <= MAX_TEXT, "The file is too large");
    String::from_utf8(std::fs::read(path)?)
        .context("This file is not text, an image or a recording")
}

/// Reading text takes pictures up to this size: a sharp page of text needs less.
const MAX_PIXELS: u64 = 20_000_000;
const MAX_BYTES: u64 = 12 * 1024 * 1024;
/// Says whether the picture can be read as it is, or puts a smaller copy in `to`.
fn shrink(from: &Path, to: &Path) -> Result<bool> {
    let open = || -> Result<_> { Ok(image::ImageReader::open(from)?.with_guessed_format()?) };
    let wrong = "This picture cannot be read";
    let reader = open()?;
    // The kinds the reader of text knows.
    use image::ImageFormat::{Jpeg, Png, WebP};
    let known = matches!(reader.format(), Some(Png | Jpeg | WebP));
    let (w, h) = reader.into_dimensions().context(wrong)?;
    if known && u64::from(w) * u64::from(h) <= MAX_PIXELS && from.metadata()?.len() <= MAX_BYTES {
        return Ok(true);
    }
    // Enough for the largest photos phones take, 200 megapixels.
    let mut reader = open()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(900 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().context(wrong)?;
    // The copy is without colours, so it also takes few bytes.
    let picture = if w.max(h) > 3600 {
        picture.thumbnail(3600, 3600)
    } else {
        picture
    }
    .into_luma8();
    picture.save_with_format(to, image::ImageFormat::Png)?;
    Ok(false)
}

/// Removes the converted recording even when transcription fails.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Any supported recording to the 16 kHz mono WAV the speech engine reads. The decoder gives up
/// with a panic on some damaged files.
fn decode(from: &Path, to: &Path) -> Result<()> {
    std::panic::catch_unwind(|| decode_whole(from, to))
        .unwrap_or_else(|_| anyhow::bail!("This recording cannot be read"))
}
fn decode_whole(from: &Path, to: &Path) -> Result<()> {
    let source = MediaSourceStream::new(Box::new(std::fs::File::open(from)?), Default::default());
    let mut hint = Hint::new();
    if let Some(end) = from.extension().and_then(|end| end.to_str()) {
        hint.with_extension(end);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .context("This recording cannot be read")?;
    let mut format = probed.format;
    let track = format.default_track().context("This file has no sound")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .context("This kind of recording is not supported")?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut out = hound::WavWriter::create(to, spec)?;
    let mut mixer = Mixer::default();
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(error) => return Err(error).context("Reading the recording"),
        };
        if packet.track_id() != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(Error::DecodeError(_)) => continue,
            Err(error) => return Err(error).context("Reading the recording"),
        };
        let spec = *sound.spec();
        let mut samples = SampleBuffer::<f32>::new(sound.capacity() as u64, spec);
        samples.copy_interleaved_ref(sound);
        for frame in samples.samples().chunks_exact(spec.channels.count().max(1)) {
            let mono = frame.iter().sum::<f32>() / frame.len() as f32;
            mixer.push(mono, f64::from(spec.rate), |sample| {
                out.write_sample((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
            })?;
        }
    }
    out.finalize()?;
    Ok(())
}

/// Averages down to the target rate, which also removes the highest tones, and interpolates up.
#[derive(Default)]
struct Mixer {
    sum: f64,
    weight: f64,
    last: f32,
    ahead: f64,
}
impl Mixer {
    fn push<E>(
        &mut self,
        sample: f32,
        rate: f64,
        mut write: impl FnMut(f32) -> Result<(), E>,
    ) -> Result<(), E> {
        if rate <= RATE {
            let step = rate / RATE;
            while self.ahead < 1.0 {
                write(self.last + (sample - self.last) * self.ahead as f32)?;
                self.ahead += step;
            }
            self.ahead -= 1.0;
            self.last = sample;
            return Ok(());
        }
        let span = rate / RATE;
        let mut left = 1.0;
        while self.weight + left >= span {
            let part = span - self.weight;
            write(((self.sum + f64::from(sample) * part) / span) as f32)?;
            left -= part;
            (self.sum, self.weight) = (0.0, 0.0);
        }
        self.sum += f64::from(sample) * left;
        self.weight += left;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_rate_becomes_sixteen_thousand_samples_a_second() {
        for rate in [8_000, 16_000, 22_050, 44_100, 48_000] {
            let mut mixer = Mixer::default();
            let mut count = 0;
            for i in 0..rate {
                let tone = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                mixer
                    .push(tone, f64::from(rate), |sample| {
                        assert!(sample.abs() < 0.51);
                        count += 1;
                        Ok::<_, ()>(())
                    })
                    .unwrap();
            }
            assert!((15_998..=16_002).contains(&count), "{rate}: {count}");
        }
    }
    #[test]
    fn huge_and_damaged_pictures_do_not_crash() {
        let folder = std::env::temp_dir().join(format!("smalltalkai-big-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (from, to) = (folder.join("in.png"), folder.join("out.png"));
        let huge = image::GrayImage::from_fn(7200, 3000, |x, y| image::Luma([(x ^ y) as u8]));
        huge.save(&from).unwrap();
        assert!(!shrink(&from, &to).unwrap());
        assert_eq!(image::image_dimensions(&to).unwrap(), (3600, 1500));
        assert!(to.metadata().unwrap().len() <= MAX_BYTES);
        // Another kind of picture is copied as it is.
        let other = from.with_extension("bmp");
        image::GrayImage::new(40, 30).save(&other).unwrap();
        assert!(!shrink(&other, &to).unwrap());
        assert_eq!(image::image_dimensions(&to).unwrap(), (40, 30));
        image::GrayImage::new(40, 30).save(&from).unwrap();
        assert!(shrink(&from, &to).unwrap());
        let good = std::fs::read(&from).unwrap();
        for end in 0..good.len() {
            std::fs::write(&from, &good[..end]).unwrap();
            let _ = shrink(&from, &to);
            let mut bytes = good.clone();
            bytes[end] ^= 0xFF;
            std::fs::write(&from, bytes).unwrap();
            let _ = shrink(&from, &to);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
    /// Half downloaded, renamed or damaged recordings give text or an error, and never a crash.
    #[test]
    fn damaged_recordings_do_not_crash() {
        let folder = std::env::temp_dir().join(format!("smalltalkai-bad-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let good = folder.join("good.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(&good, spec).unwrap();
        (0..4000).for_each(|i| wav.write_sample((i % 300) as i16 * 90).unwrap());
        wav.finalize().unwrap();
        let good = std::fs::read(good).unwrap();
        let mut seed = 7u64;
        let mut random = |below: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let (damaged, out) = (folder.join("in"), folder.join("out.wav"));
        for round in 0..600 {
            let mut bytes = good.clone();
            match round % 4 {
                0 => bytes.truncate(random(good.len())),
                // The beginning says what the rest means.
                1 => (0..3).for_each(|_| bytes[random(44)] = random(256) as u8),
                2 => {
                    let at = random(11) * 4;
                    bytes[at..at + 4].copy_from_slice(&[[0; 4], [255; 4]][random(2)]);
                }
                _ => bytes = (0..random(3000)).map(|_| random(256) as u8).collect(),
            }
            let from = damaged.with_extension(AUDIO[round / 4 % AUDIO.len()]);
            std::fs::write(&from, bytes).unwrap();
            let _ = decode(&from, &out);
            let size = out.metadata().map_or(0, |file| file.len());
            assert!(size < 4_000_000, "round {round} made {size} bytes");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn a_wav_file_is_converted() {
        let folder = std::env::temp_dir();
        let (from, to) = (
            folder.join(format!("st-media-{}.wav", std::process::id())),
            folder.join(format!("st-media-out-{}.wav", std::process::id())),
        );
        let (from, to) = (Scratch(from), Scratch(to));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut out = hound::WavWriter::create(&from.0, spec).unwrap();
        for _ in 0..48_000 {
            out.write_sample(8_000i16).unwrap();
            out.write_sample(8_000i16).unwrap();
        }
        out.finalize().unwrap();
        decode(&from.0, &to.0).unwrap();
        let wav = hound::WavReader::open(&to.0).unwrap();
        assert_eq!((wav.spec().sample_rate, wav.spec().channels), (16_000, 1));
        assert!((15_990..=16_010).contains(&wav.duration()));
    }
}
