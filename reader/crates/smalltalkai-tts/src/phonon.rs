//! Phonon voices. They have an engine of their own, which runs on the processor and gives the
//! sound away piece by piece, so speech starts long before the sentence is finished.
use crate::stretch::Stretch;
use anyhow::{Context, Result};
use ptts::checkpoint::{Checkpoint, ResolveOptions};
use ptts::preprocess::{Lang, Normalize};
use ptts::synth::{DeviceKind, Quant, Session, SpeechOptions, Synth};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Phonon {
    synth: Synth,
    speakers: Vec<String>,
    /// The voice and language that spoke last, ready to go on without reading them again.
    ready: Option<(String, Session)>,
}

/// Its text rules for `language`, or none for a language they do not know.
fn rules(language: &str) -> Normalize {
    let code = reader_core::routing::primary(language);
    code.parse::<Lang>().map_or(Normalize::OFF, Normalize::from)
}

impl Phonon {
    pub fn load(directory: &Path, speakers: Vec<String>, threads: i32) -> Result<Self> {
        xn::set_num_threads(threads.clamp(1, 8) as usize);
        let options = ResolveOptions {
            quant: Quant::Q80,
            weights: None,
        };
        let checkpoint = Checkpoint::resolve(directory, options).context("opening Phonon")?;
        let mut synth = checkpoint
            .builder(Normalize::OFF)
            .device(DeviceKind::Cpu)
            .build()
            .context("loading Phonon")?;
        checkpoint.register_voices(&mut synth);
        Ok(Self {
            synth,
            speakers,
            ready: None,
        })
    }

    /// Reads the voice and says a word that nobody hears, which wakes up the rest.
    pub fn prepare(&mut self, voice: &str) -> Result<()> {
        let language = self.synth.languages().first().cloned();
        let language = language.unwrap_or_else(|| "en".into());
        let voice = if voice.is_empty() { "sid:0" } else { voice };
        let session = self.session(voice, &language)?;
        session.stream("Yes.")?.next().transpose()?;
        Ok(())
    }

    pub fn sample_rate(&self) -> u32 {
        self.synth.sample_rate()
    }

    fn session(&mut self, voice: &str, language: &str) -> Result<&Session> {
        let name = match voice.strip_prefix("sid:") {
            Some(number) => {
                let speaker = number.parse::<usize>().ok();
                let speaker = speaker.and_then(|number| self.speakers.get(number));
                speaker.with_context(|| format!("this model has no voice {voice}"))?
            }
            None => voice,
        };
        let rules = rules(language);
        let key = format!("{name}/{}", rules.as_str());
        if self.ready.as_ref().is_none_or(|(ready, _)| *ready != key) {
            let options = SpeechOptions::default().voice(name).normalize(rules);
            let session = self.synth.session_default(&options);
            let session = session.with_context(|| format!("preparing the voice {name}"))?;
            self.ready = Some((key, session));
        }
        Ok(&self.ready.as_ref().expect("just prepared").1)
    }

    /// Gives the sound to `heard` as it is made. `false` when it was cancelled.
    pub fn speak(
        &mut self,
        text: &str,
        voice: &str,
        speed: f32,
        language: &str,
        cancelled: &AtomicBool,
        heard: &mut dyn FnMut(&[f32]) -> Result<()>,
    ) -> Result<bool> {
        let rate = self.sample_rate();
        let mut stretch = Stretch::new(speed, rate);
        for piece in self.session(voice, language)?.stream(text)? {
            if cancelled.load(Ordering::Acquire) {
                return Ok(false);
            }
            heard(&stretch.push(&piece?))?;
        }
        heard(&stretch.finish())?;
        Ok(!cancelled.load(Ordering::Acquire))
    }
}
