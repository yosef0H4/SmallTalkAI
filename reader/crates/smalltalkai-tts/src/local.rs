//! The voice that is loaded in this program, whichever engine speaks it.
use crate::phonon::Phonon;
use crate::sherpa::NativeTts;
use crate::{emit, Args, Job};
use anyhow::{Context, Result};
use reader_core::own::{Kind, Voice};
use reader_core::wire::WorkerEvent;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 4096;

pub fn speaks(provider: &str) -> bool {
    matches!(provider, "local_kokoro" | "local_supertonic")
}

pub struct Request<'a> {
    pub text: &'a str,
    pub voice: &'a str,
    pub language: &'a str,
    pub speed: f32,
    pub steps: Option<u32>,
    pub device: &'a str,
}

enum Engine {
    Sherpa(NativeTts),
    Phonon(Box<Phonon>),
}

#[derive(Default)]
pub struct EngineState {
    engine: Option<Engine>,
    /// The file of the voice, for a model that has one for each. Empty for all others.
    file: String,
    provider: String,
    cuda_proven: bool,
    device: String,
}

/// mesm-tts has a file for each voice, chosen by its name.
fn file_of(args: &Args, voice: &str) -> Option<String> {
    let file = format!("{voice}.onnx");
    let named = args.own_voice && !voice.is_empty() && !voice.contains(['/', '\\', ':']);
    (named && args.model_dir.join(&file).is_file()).then_some(file)
}

pub fn label(args: &Args, state: Option<&EngineState>) -> &'static str {
    let engine = state.and_then(|state| state.engine.as_ref());
    if matches!(engine, Some(Engine::Phonon(_))) {
        "phonon-ptts-0.10.2"
    } else if args.own_voice {
        "sherpa-onnx-own-v1.13.8"
    } else if args.provider == "local_supertonic" {
        "sherpa-onnx-supertonic-v1.13.8"
    } else {
        "sherpa-onnx-kokoro-v1.13.8"
    }
}

impl EngineState {
    pub fn loaded(&self) -> bool {
        self.engine.is_some()
    }

    /// Whether what is loaded can speak with the voice in `file`.
    fn fits(&self, file: Option<&str>) -> bool {
        self.loaded() && file.is_none_or(|file| file == self.file)
    }

    fn ready(&self, args: &Args, incarnation: &str) -> Result<()> {
        emit(&WorkerEvent::Ready {
            incarnation: incarnation.into(),
            engine: label(args, Some(self)).into(),
            device: self.device.clone(),
        })
    }

    pub fn prepare(&mut self, args: &Args, device: &str, voice: &str) -> Result<()> {
        if !speaks(&args.provider) {
            return emit(&WorkerEvent::Ready {
                incarnation: "prepared".into(),
                engine: "OpenAI-compatible speech".into(),
                device: "Remote route configured; provider contact occurs on request".into(),
            });
        }
        let file = file_of(args, voice);
        if !self.fits(file.as_deref()) {
            self.load(args, device, file.as_deref())?;
        }
        if let Some(Engine::Phonon(engine)) = &mut self.engine {
            engine.prepare(voice)?;
        }
        self.ready(args, "prepared")
    }

    /// Speaks one word and drops the sound. The graphics driver compiles its programs for a
    /// voice at the first use, which takes longer than speaking a sentence.
    pub fn warm_up(&self) -> Result<()> {
        let Some(Engine::Sherpa(engine)) = self.engine.as_ref() else {
            return Ok(());
        };
        if self.provider != "webgpu" {
            return Ok(());
        }
        let voice = engine.usual_voice();
        engine
            .synthesize("Ready.", voice, 1.0, "en", None, &AtomicBool::new(false))
            .map(|_| ())
    }

    fn load(&mut self, args: &Args, device: &str, file: Option<&str>) -> Result<()> {
        // The old one goes first, so that two are never in memory.
        *self = Self::default();
        let own = args
            .own_voice
            .then(|| Voice::find(&args.model_dir, file))
            .transpose()?;
        let phonon = own.as_ref().is_some_and(|own| own.kind == Kind::Phonon);
        if let Some(own) = own.as_ref().filter(|_| phonon) {
            let speakers = own.speakers.clone();
            let engine = Phonon::load(&args.model_dir, speakers, args.threads)?;
            self.engine = Some(Engine::Phonon(Box::new(engine)));
            self.provider = "cpu".into();
            self.device = "CPU model loaded".into();
            return Ok(());
        }
        let (provider, ready) = match (args.webgpu, device) {
            (true, "cpu") | (false, "cpu") => ("cpu", "CPU model loaded"),
            (true, _) => ("webgpu", "Dawn"),
            (false, "gpu") => ("cuda", "Model loaded · CUDA inference pending"),
            _ => ("cpu", "CPU model loaded"),
        };
        let engine = NativeTts::load(args, provider, own);
        self.engine = Some(Engine::Sherpa(match provider {
            "webgpu" => engine.context("gpu_unavailable: Dawn speech could not initialize")?,
            "cuda" => engine.context("gpu_unavailable: CUDA speech could not initialize")?,
            _ => engine?,
        }));
        self.file = file.unwrap_or_default().to_owned();
        self.provider = provider.into();
        self.device = ready.into();
        Ok(())
    }

    /// Sends the sound of the text. `fallback` is what to call this voice when it stands in for
    /// an online one. The caller looks at `job.cancelled` afterwards.
    pub fn speak(
        &mut self,
        args: &Args,
        request: &Request<'_>,
        job: &Job<'_>,
        fallback: Option<&str>,
    ) -> Result<()> {
        let file = file_of(args, request.voice);
        if !self.fits(file.as_deref()) {
            self.load(args, request.device, file.as_deref())?;
            if fallback.is_none() {
                self.ready(args, "prepared")?;
            }
        }
        let announce = |state: &Self| match fallback {
            None => state.ready(args, job.id),
            Some(device) => emit(&WorkerEvent::Ready {
                incarnation: job.id.into(),
                engine: format!("{} (local fallback)", label(args, Some(state))),
                device: device.into(),
            }),
        };
        let Some(Engine::Phonon(_)) = &self.engine else {
            let Some(Engine::Sherpa(engine)) = &self.engine else {
                anyhow::bail!("no voice is loaded");
            };
            let text = if file.is_some() {
                crate::sherpa::spell_out(request.text)
            } else {
                request.text.to_owned()
            };
            let samples = engine.synthesize(
                &text,
                request.voice,
                request.speed,
                request.language,
                request.steps,
                job.cancelled,
            )?;
            let rate = engine.sample_rate;
            let Some(samples) = samples else {
                return Ok(());
            };
            self.verify_cuda()?;
            announce(self)?;
            let mut sound = Sound::new(job, rate);
            sound.push(&samples)?;
            return sound.finish();
        };
        announce(self)?;
        let Some(Engine::Phonon(engine)) = &mut self.engine else {
            unreachable!("looked at above");
        };
        let mut sound = Sound::new(job, engine.sample_rate());
        let whole = engine.speak(
            request.text,
            request.voice,
            request.speed,
            request.language,
            job.cancelled,
            &mut |piece| {
                let piece: Vec<i16> = piece.iter().map(|sample| loudness(*sample)).collect();
                sound.push(&piece)
            },
        )?;
        if whole {
            sound.finish()?;
        }
        Ok(())
    }

    /// A CUDA choice that quietly ran on the processor is an error, not a slower success.
    fn verify_cuda(&mut self) -> Result<()> {
        if self.provider != "cuda" || self.cuda_proven {
            return Ok(());
        }
        anyhow::ensure!(
            reader_core::cuda::onnx_cuda_verified(),
            "gpu_unavailable: CUDA was requested but this worker could not prove its own NVIDIA allocation after inference"
        );
        self.cuda_proven = true;
        self.device = "CUDA verified · Sherpa provider + NVIDIA allocation".into();
        Ok(())
    }
}

pub fn loudness(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

/// Sends sound in pieces. One is kept back, because the last must be marked as such.
struct Sound<'a> {
    job: &'a Job<'a>,
    rate: u32,
    sent: u64,
    waiting: Vec<i16>,
}
impl<'a> Sound<'a> {
    fn new(job: &'a Job<'a>, rate: u32) -> Self {
        Self {
            job,
            rate,
            sent: 0,
            waiting: Vec::new(),
        }
    }
    fn push(&mut self, samples: &[i16]) -> Result<()> {
        for piece in samples.chunks(CHUNK) {
            self.send(false)?;
            self.waiting = piece.to_vec();
        }
        Ok(())
    }
    fn finish(mut self) -> Result<()> {
        anyhow::ensure!(
            self.sent > 0 || !self.waiting.is_empty(),
            "The voice returned no sound"
        );
        self.send(true)
    }
    fn send(&mut self, last: bool) -> Result<()> {
        if self.waiting.is_empty() || self.job.cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        self.job.send(&self.waiting, self.rate, self.sent, last)?;
        self.sent += self.waiting.len() as u64;
        Ok(())
    }
}
