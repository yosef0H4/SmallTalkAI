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
        return ask("reader-ocr", path);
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

/// Removes the converted recording even when transcription fails.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Any supported recording to the 16 kHz mono WAV the speech engine reads.
fn decode(from: &Path, to: &Path) -> Result<()> {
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
