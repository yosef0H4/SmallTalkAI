//! The sound of the typing box's own sentences, kept so that they are heard at once. A sentence
//! is made once with the voice that is chosen; what another voice made is deleted.
use crate::AppConfig;
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Written last, so a sentence that was only half made does not count.
const WHOLE: &str = "whole";

fn name(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    let hash = hash.finalize();
    hash.iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn voice(config: &AppConfig) -> String {
    serde_json::to_string(&config.speech).expect("speech settings are plain data")
}
/// The folder in the reader's own data.
pub fn root(data: &Path) -> PathBuf {
    data.join("phrases")
}

/// The sentences as one choice of voice says them.
pub struct Phrases {
    root: PathBuf,
    voice: String,
}
impl Phrases {
    pub fn new(root: PathBuf, config: &AppConfig) -> Self {
        let voice = name(&[&voice(&config.clone().for_say())]);
        Self { root, voice }
    }
    pub fn of(&self, phrase: &str) -> Phrase {
        Phrase(self.root.join(&self.voice).join(name(&[phrase.trim()])))
    }
    /// Deletes what is neither one of `phrases` nor made with this voice.
    pub fn keep_only(&self, phrases: &[String]) {
        let Ok(all) = std::fs::read_dir(&self.root) else {
            return;
        };
        for old in all.flatten().filter(|one| *one.file_name() != *self.voice) {
            let _ = std::fs::remove_dir_all(old.path());
        }
        let wanted: BTreeSet<PathBuf> = phrases.iter().map(|one| self.of(one).0).collect();
        let here = std::fs::read_dir(self.root.join(&self.voice));
        for one in here.into_iter().flatten().flatten() {
            if !wanted.contains(&one.path()) {
                let _ = std::fs::remove_dir_all(one.path());
            }
        }
    }
}

/// The folder of one sentence, with one file for each part it is spoken in.
#[derive(Debug, Clone)]
pub struct Phrase(PathBuf);
impl Phrase {
    pub fn ready(&self) -> bool {
        self.0.join(WHOLE).is_file()
    }
    pub fn begin(&self) -> Result<()> {
        std::fs::create_dir_all(&self.0).context("making a place for a sentence")
    }
    /// `config` is the voice this part gets, which can differ between languages.
    pub fn part(&self, config: &AppConfig, text: &str) -> PathBuf {
        self.0.join(name(&[&voice(config), text]))
    }
    pub fn finish(&self) -> Result<()> {
        Ok(std::fs::write(self.0.join(WHOLE), [])?)
    }
}

/// The samples and their rate.
pub fn load(part: &Path) -> Option<(Vec<i16>, u32)> {
    let bytes = std::fs::read(part).ok()?;
    let (rate, samples) = bytes.split_first_chunk::<4>()?;
    let samples = samples.as_chunks::<2>().0;
    Some((
        samples.iter().map(|two| i16::from_le_bytes(*two)).collect(),
        u32::from_le_bytes(*rate),
    ))
    .filter(|(_, rate)| *rate > 0)
}
/// Fails when the folder is gone, which means that the voice was changed meanwhile.
pub fn store(part: &Path, samples: &[i16], rate: u32) -> Result<()> {
    let mut bytes = rate.to_le_bytes().to_vec();
    bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    let unfinished = part.with_extension("part");
    std::fs::write(&unfinished, bytes)?;
    Ok(std::fs::rename(unfinished, part)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_is_kept_until_its_voice_or_words_change() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("phrases");
        let mut config = AppConfig::default();
        let list = ["One moment.".to_owned(), "Yes".to_owned()];
        let phrases = Phrases::new(root.clone(), &config);
        // Nothing was made yet.
        phrases.keep_only(&list);
        for text in &list {
            let phrase = phrases.of(text);
            assert!(!phrase.ready());
            phrase.begin().unwrap();
            let part = phrase.part(&config, text);
            store(&part, &[1, -2, 300], 24_000).unwrap();
            assert!(!phrase.ready(), "only half made");
            phrase.finish().unwrap();
            assert_eq!(load(&part), Some((vec![1, -2, 300], 24_000)));
        }
        // What does not change the sound keeps it.
        config.say.second_output_device = None;
        config.say.output_device = Some("cable".into());
        let same = Phrases::new(root.clone(), &config);
        same.keep_only(&list);
        assert!(same.of(" Yes ").ready() && same.of("One moment.").ready());
        same.keep_only(&list[..1]);
        assert!(!same.of("Yes").ready() && same.of("One moment.").ready());

        let mut own = config.speech.selection.clone();
        own.single.voice = Some("af_bella".into());
        config.say.selection = Some(own);
        let other = Phrases::new(root.clone(), &config);
        assert!(!other.of("One moment.").ready());
        other.keep_only(&list);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        // Whoever was still making it with the old voice cannot bring it back.
        let late = same.of("One moment.");
        assert!(store(&late.part(&config, "x"), &[1], 24_000).is_err() && late.finish().is_err());
    }
}
