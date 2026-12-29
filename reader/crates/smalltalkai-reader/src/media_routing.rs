//! Shared file and HTTP speech routing, and speech of several voices as one sound.
use anyhow::Result;
use reader_core::{
    resample::{resample, Resampler},
    routing::{Feature, SelectionMode},
    AppConfig,
};
use std::time::Duration;

/// Other programs expect samples without a header at this rate, as OpenAI sends them.
pub const RAW_RATE: u32 = 24_000;
/// The longest sound that is made at once.
pub const LONGEST: Duration = Duration::from_secs(300);

pub fn unit_route(current: &AppConfig, text: &str) -> Result<AppConfig> {
    if current.speech.selection.mode == SelectionMode::FollowKeyboard {
        return Ok(current.clone());
    }
    let route = reader_core::language::detect(text)
        .and_then(|language| current.routed(Feature::Tts, Some(&language)).ok());
    // One foreign quote must not end the reading: the text's own voice reads it.
    Ok(route.unwrap_or_else(|| current.clone()))
}

pub fn length(samples: usize, rate: u32) -> Duration {
    Duration::from_secs_f64(samples as f64 / f64::from(rate.max(1)))
}

/// Adds a piece to the length of a sound, unless that becomes too long.
fn grow(total: &mut Duration, samples: &[i16], rate: u32) -> Result<()> {
    anyhow::ensure!(rate > 0, "speech worker returned an invalid sample rate");
    let longer = *total + length(samples.len(), rate);
    anyhow::ensure!(longer <= LONGEST, "audio exceeds output limit");
    *total = longer;
    Ok(())
}

/// The parts of a text, each as its voice made it.
#[derive(Default)]
pub struct Speech {
    parts: Vec<(Vec<i16>, u32)>,
    length: Duration,
}

impl Speech {
    pub fn add(&mut self, samples: Vec<i16>, rate: u32) -> Result<()> {
        grow(&mut self.length, &samples, rate)?;
        self.parts.push((samples, rate));
        Ok(())
    }

    /// The best rate of all its voices, so that none of them loses anything.
    pub fn rate(&self) -> u32 {
        let best = self.parts.iter().map(|(_, rate)| *rate).max();
        best.unwrap_or(RAW_RATE)
    }

    /// One sound, and how many samples of it belong to each part.
    pub fn join(self, rate: u32) -> (Vec<i16>, Vec<usize>) {
        let mut all = Vec::new();
        let mut counts = Vec::new();
        for (samples, from) in self.parts {
            let samples = resample(&samples, from, rate);
            counts.push(samples.len());
            all.extend_from_slice(&samples);
        }
        (all, counts)
    }
}

/// Speech for a program that hears it while it is made, always at `RAW_RATE`.
#[derive(Default)]
pub struct RawSpeech {
    resampler: Option<(u32, Resampler)>,
    length: Duration,
}

impl RawSpeech {
    pub fn add(&mut self, samples: &[i16], rate: u32) -> Result<Vec<u8>> {
        grow(&mut self.length, samples, rate)?;
        let mut before = Vec::new();
        if self.resampler.as_ref().is_none_or(|(of, _)| *of != rate) {
            before = self.finish();
            self.resampler = Some((rate, Resampler::new(rate, RAW_RATE)));
        }
        if let Some((_, resampler)) = &mut self.resampler {
            before.extend(raw(&resampler.process_i16(samples)));
        }
        Ok(before)
    }

    /// The last moment, which was held back until it was known what follows it.
    pub fn finish(&mut self) -> Vec<u8> {
        let rest = self.resampler.take();
        rest.map_or_else(Vec::new, |(_, mut rest)| raw(&rest.finish_i16()))
    }
}

pub fn raw(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|one| one.to_le_bytes()).collect()
}

pub fn write_wav(
    to: impl std::io::Write + std::io::Seek,
    samples: &[i16],
    rate: u32,
) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(to, spec)?;
    for &sample in samples {
        writer.write_sample(sample)?;
    }
    Ok(writer.finalize()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uncertain_chunk_keeps_the_page_language_and_route() {
        let mut page = AppConfig::default();
        page.speech.language = "ar".into();
        page.speech.selection.mode = SelectionMode::AutoDetect;
        let chunk = unit_route(&page, "123 🙂").unwrap();
        assert_eq!(chunk.speech.language, "ar");
        assert_eq!(chunk.speech.provider, page.speech.provider);
    }
    #[test]
    fn voices_of_different_rates_keep_the_best_one_and_their_length() {
        let mut speech = Speech::default();
        speech.add(vec![100; 4_410], 44_100).unwrap();
        speech.add(vec![200; 2_400], 24_000).unwrap();
        assert_eq!(speech.rate(), 44_100);
        let (samples, counts) = speech.join(44_100);
        assert_eq!(samples[..4_410], [100; 4_410]);
        assert_eq!(counts, [4_410, 4_410]);
        assert_eq!(samples.len(), 8_820);
        assert!((samples[6_600] - 200).abs() <= 1);
    }

    #[test]
    fn raw_speech_in_pieces_is_the_whole_text_at_one_rate() {
        let sound = |count| vec![1_000_i16; count];
        let mut stream = RawSpeech::default();
        let mut bytes = stream.add(&sound(22_050), 44_100).unwrap();
        bytes.extend(stream.add(&sound(22_050), 44_100).unwrap());
        bytes.extend(stream.add(&sound(12_000), 24_000).unwrap());
        bytes.extend(stream.finish());
        assert_eq!(bytes.len(), 2 * (24_000 + 12_000));
    }

    #[test]
    fn speech_that_is_too_long_ends_with_an_error() {
        let minutes = |count: usize| vec![0; count * 60 * 8_000];
        let mut speech = Speech::default();
        speech.add(minutes(4), 8_000).unwrap();
        assert!(speech.add(minutes(2), 8_000).is_err());
        speech.add(minutes(1), 8_000).unwrap();
        assert!(speech.add(vec![], 0).is_err());
    }
}
