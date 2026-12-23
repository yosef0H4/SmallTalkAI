use anyhow::{Context, Result};

pub const SAMPLE_RATE: u32 = 16_000;
pub const MAX_CHUNK_SECONDS: u64 = 35;
const TARGET_SECONDS: u64 = 25;
const SEARCH_SECONDS: u64 = 5;
const RATE: u64 = SAMPLE_RATE as u64;
const WINDOW: u64 = RATE / 10;
const MAX_SAMPLES: u64 = RATE * MAX_CHUNK_SECONDS;

/// Return the next exclusive cut without dropping or repeating any audio.
/// The callback supplies the amplitude sum of a 100 ms PCM window.
pub fn next_chunk_end(
    start: u64,
    sample_count: u64,
    mut energy: impl FnMut(u64, u64) -> Result<u64>,
) -> Result<u64> {
    if sample_count - start <= MAX_SAMPLES {
        return Ok(sample_count);
    }
    let low = start + RATE * (TARGET_SECONDS - SEARCH_SECONDS);
    let high = start + RATE * (TARGET_SECONDS + SEARCH_SECONDS);
    let mut best = start + RATE * TARGET_SECONDS;
    let mut best_energy = u64::MAX;
    let mut cursor = low / WINDOW * WINDOW;
    while cursor + WINDOW <= high {
        let level = energy(cursor, WINDOW)?;
        if level < best_energy {
            best_energy = level;
            best = cursor + WINDOW / 2;
        }
        cursor += WINDOW;
    }
    Ok(best)
}

pub fn pcm_energy(samples: impl Iterator<Item = i16>) -> u64 {
    samples.map(|sample| u64::from(sample.unsigned_abs())).sum()
}

/// Whether the speaker has clearly finished: the last quarter second is as quiet as the
/// pauses in this recording and far below the speech in it. Steady sound, such as music or
/// a recording without a pause, never counts as finished.
pub fn speech_has_ended(samples: &[i16]) -> bool {
    const FRAME: usize = SAMPLE_RATE as usize / 50;
    const QUIET_FRAMES: usize = 12;
    const RECENT_FRAMES: usize = 500;
    let recent = &samples[samples.len().saturating_sub(FRAME * RECENT_FRAMES)..];
    let levels: Vec<f64> = recent
        .rchunks_exact(FRAME)
        .map(|frame| {
            let mean = frame.iter().map(|&s| f64::from(s)).sum::<f64>() / FRAME as f64;
            let power = frame
                .iter()
                .map(|&s| (f64::from(s) - mean).powi(2))
                .sum::<f64>();
            (power / FRAME as f64).sqrt()
        })
        .collect();
    if levels.len() < QUIET_FRAMES * 2 {
        return false;
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f64::total_cmp);
    let pause = sorted[levels.len() / 10];
    let speech = sorted[levels.len() * 19 / 20];
    // Newest first. The floor allows for microphones that send digital silence.
    let limit = (pause * 1.8).max(12.0).min(speech * 0.1);
    speech > 0.0 && levels[..QUIET_FRAMES].iter().all(|&level| level <= limit)
}

/// One round of silence after a model loads, so the first dictation does not pay for it.
/// Returns whether the next round is worth running.
///
/// A GPU driver translates each program the first time it runs, and longer recordings use
/// other programs. When the first round is slow, the driver had none of them saved, and each
/// of the lengths here would otherwise hold up a dictation once. The text is not affected.
pub fn warm_up(round: usize, transcribe: impl FnOnce(&[i16]) -> Result<String>) -> Result<bool> {
    const MILLISECONDS: [usize; 4] = [100, 1_000, 4_000, 8_000];
    let Some(milliseconds) = MILLISECONDS.get(round) else {
        return Ok(false);
    };
    let started = std::time::Instant::now();
    transcribe(&vec![0; milliseconds * SAMPLE_RATE as usize / 1000])?;
    let slow = started.elapsed() > std::time::Duration::from_secs(1);
    Ok((round > 0 || slow) && round + 1 < MILLISECONDS.len())
}

pub fn next_pcm_chunk_len(samples: &[i16], start: u64) -> usize {
    next_chunk_end(start, start + samples.len() as u64, |offset, count| {
        let offset = (offset - start) as usize;
        Ok(pcm_energy(
            samples[offset..offset + count as usize].iter().copied(),
        ))
    })
    .expect("measuring PCM already in memory is infallible") as usize
        - start as usize
}

pub fn append_chunk_text(transcript: &mut String, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        if !transcript.is_empty() {
            transcript.push(' ');
        }
        transcript.push_str(text);
    }
}

/// Keep the most recent words visible without growing the overlay with the recording.
pub fn recording_excerpt(text: &str) -> String {
    const MAX_CHARACTERS: usize = 140;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((index, previous)) = text.char_indices().rev().nth(MAX_CHARACTERS) else {
        return text;
    };
    let tail = &text[index + previous.len_utf8()..];
    let words = if previous == ' ' {
        tail
    } else {
        tail.split_once(' ').map_or(tail, |(_, words)| words)
    };
    format!("…{words}")
}

/// Transcribe bounded chunks in one worker and publish only the complete result.
pub fn transcribe_pcm_chunks(
    samples: &[i16],
    mut transcribe: impl FnMut(&[i16]) -> Result<String>,
) -> Result<String> {
    if samples.len() as u64 <= MAX_SAMPLES {
        return transcribe(samples);
    }

    let mut transcript = String::new();
    transcribe_remaining(samples, 0, &mut transcript, transcribe)?;
    Ok(transcript)
}

pub fn transcribe_remaining(
    mut samples: &[i16],
    mut start: u64,
    transcript: &mut String,
    mut transcribe: impl FnMut(&[i16]) -> Result<String>,
) -> Result<()> {
    while !samples.is_empty() {
        let len = next_pcm_chunk_len(samples, start);
        let text = transcribe(&samples[..len])
            .with_context(|| format!("transcribing chunk at {:.1}s", start as f64 / RATE as f64))?;
        append_chunk_text(transcript, &text);
        samples = &samples[len..];
        start += len as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_first_round_ends_the_warm_up() {
        let mut heard = 0;
        let mut round = |number| {
            warm_up(number, |samples| {
                heard = samples.len();
                Ok(String::new())
            })
            .unwrap()
        };
        assert!(!round(0));
        assert!(round(1));
        assert!(!round(3));
        assert!(!round(4));
        assert_eq!(heard, 128_000);
        assert!(warm_up(0, |_| anyhow::bail!("engine failed")).is_err());
    }

    /// Alternating samples, so the level equals the amplitude.
    fn sound(amplitude: i16, milliseconds: usize) -> Vec<i16> {
        (0..milliseconds * 16)
            .map(|index| {
                if index % 2 == 0 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect()
    }

    #[test]
    fn speech_ends_only_after_a_real_pause() {
        let recording = |tail: Vec<i16>| [sound(30, 300), sound(3000, 1500), tail].concat();
        assert!(speech_has_ended(&recording(sound(30, 260))));
        assert!(speech_has_ended(&recording(vec![0; 260 * 16])));
        // The gap before a final consonant, a quiet ending, and a voice still speaking.
        assert!(!speech_has_ended(&recording(sound(30, 120))));
        assert!(!speech_has_ended(&recording(sound(400, 260))));
        assert!(!speech_has_ended(&recording(Vec::new())));
        // Steady sound, nothing but silence, and too little to judge.
        assert!(!speech_has_ended(&sound(3000, 3000)));
        assert!(!speech_has_ended(&vec![0; 48_000]));
        assert!(!speech_has_ended(&sound(30, 300)));
        assert!(!speech_has_ended(&[]));
    }

    #[test]
    fn short_recording_is_forwarded_unchanged() {
        let samples = [1, -1, 2, 3];
        let transcript = transcribe_pcm_chunks(&samples, |pcm| {
            assert_eq!(pcm, samples);
            Ok(" short result ".to_owned())
        })
        .unwrap();
        assert_eq!(transcript, " short result ");
    }

    #[test]
    fn long_recording_uses_quiet_cuts_and_preserves_the_tail() {
        let start_of_pause = (RATE * 24) as usize;
        let end_of_pause = start_of_pause + WINDOW as usize;
        let mut samples = vec![100; (RATE * 59) as usize + 3];
        samples[start_of_pause..end_of_pause].fill(0);
        samples[(RATE * 59) as usize..].copy_from_slice(&[7, 8, 9]);
        let mut consumed = 0;
        let transcript = transcribe_pcm_chunks(&samples, |chunk| {
            assert!(!chunk.is_empty());
            assert!(chunk.len() as u64 <= MAX_SAMPLES);
            assert_eq!(&samples[consumed..consumed + chunk.len()], chunk);
            if consumed == 0 {
                assert_eq!(chunk.len(), start_of_pause + WINDOW as usize / 2);
            }
            consumed += chunk.len();
            Ok(" repeated words ".to_owned())
        })
        .unwrap();
        assert_eq!(consumed, samples.len());
        assert_eq!(transcript, "repeated words repeated words");
    }
}
