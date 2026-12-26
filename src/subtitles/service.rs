//! Runs the subtitles inside the background service.
use super::board::CAPTIONS;
use super::live::{Caption, Live};
use super::panel::{Look, Touched};
use super::window::Window;
use crate::capture::computer_sound::{self, SoundHandle};
use crate::capture::inference_supervisor::{nonzero_pid, WorkerConfig, WorkerSupervisor};
use crate::capture::process::force_terminate_pid;
use crate::config::{AppConfig, SubtitlesConfig};
use crate::localization::tr;
use anyhow::{Context, Result};
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender};
use std::sync::{atomic::AtomicU32, Arc};
use std::time::{Duration, Instant};

const SAMPLES_PER_MS: usize = 16;
/// Without a packet for this long, the sound has stopped rather than paused between packets.
const SOUND_STOPPED: Duration = Duration::from_millis(250);
const TRY_AGAIN: Duration = Duration::from_secs(3);

enum Command {
    Config(Box<AppConfig>),
    SoundChanged,
}
/// What the service shows in its tooltip.
#[derive(Debug)]
pub enum News {
    Warning(String),
    /// The user pressed the lock on the subtitles.
    Locked,
    /// The subtitles ended by themselves.
    Failed(String),
}

pub struct Subtitles {
    commands: Option<Sender<Command>>,
    window: Arc<Window>,
    worker_pid: Arc<AtomicU32>,
    finished: Receiver<()>,
}
impl Subtitles {
    pub fn start(config: &AppConfig, news: impl Fn(News) + Clone + Send + 'static) -> Result<Self> {
        let worker = WorkerSupervisor::new(worker_config(config)?);
        let worker_pid = worker.pid_tracker();
        let window_news = news.clone();
        let window = Arc::new(Window::spawn(look(config), move |touched| {
            // The file is the only place this is kept. The service hears about the change.
            let saved = AppConfig::update(|config| {
                let subtitles = &mut config.subtitles;
                match touched {
                    Touched::Moved(place, lines) => {
                        (subtitles.x, subtitles.y, subtitles.width) =
                            (place.x, place.y, place.width);
                        subtitles.lines = lines as u32;
                    }
                    Touched::Locked => subtitles.locked = true,
                }
                Ok(())
            });
            if let Err(error) = saved {
                tracing::warn!(%error, "saving where the subtitles are");
            }
            if touched == Touched::Locked {
                window_news(News::Locked);
            }
        })?);
        let (commands, receiver) = unbounded();
        let (finished_tx, finished) = bounded(1);
        let running = Running {
            config: Box::new(config.clone()),
            worker,
            window: Arc::clone(&window),
            live: Live::new(streams(config)),
            shown: Caption::default(),
            session: 0,
        };
        std::thread::Builder::new()
            .name("subtitles".into())
            .spawn(move || {
                if let Err(error) = running.run(&receiver, &news) {
                    tracing::warn!(%error, "subtitles ended");
                    news(News::Failed(format!("{error:#}")));
                }
                let _ = finished_tx.send(());
            })?;
        Ok(Self {
            commands: Some(commands),
            window,
            worker_pid,
            finished,
        })
    }

    pub fn configure(&self, config: &AppConfig) {
        self.window.set_look(look(config));
        self.send(Command::Config(Box::new(config.clone())));
    }
    /// The output device or the microphone changed.
    pub fn sound_changed(&self) {
        self.send(Command::SoundChanged);
    }
    /// "off" or "on", as the shells and Settings know it.
    pub fn state(running: Option<&Self>) -> &'static str {
        if running.is_some() {
            "on"
        } else {
            "off"
        }
    }
    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }
}
impl Drop for Subtitles {
    fn drop(&mut self) {
        // Goes away even if the pointer is on it.
        self.window.set_look(Look {
            locked: true,
            ..Default::default()
        });
        self.window.show(Caption::default());
        CAPTIONS.off();
        self.commands = None;
        // The thread may be waiting for a model that is loading or stuck.
        if self
            .finished
            .recv_timeout(Duration::from_millis(300))
            .is_err()
        {
            if let Some(pid) = nonzero_pid(&self.worker_pid) {
                let _ = force_terminate_pid(pid, Duration::from_secs(1));
            }
            let _ = self.finished.recv_timeout(Duration::from_secs(2));
        }
    }
}

fn look(config: &AppConfig) -> Look {
    Look::new(&config.subtitles, &tr("subtitles.move"))
}

fn worker_config(config: &AppConfig) -> Result<WorkerConfig> {
    let (path, device, threads) = super::choice(config)?;
    let mut worker = WorkerConfig::for_model(config, &config.subtitles.language, path)?;
    worker.inference_device = device;
    if let Some((folder, card)) = crate::modules::subtitles_runtime(config, super::model(config)) {
        (worker.runtime_dir, worker.vulkan_adapter) = (folder, card);
    }
    worker.threads = threads;
    Ok(worker)
}

fn streams(config: &AppConfig) -> bool {
    crate::models::streams(&config.model_dir_path().join(super::model(config)))
}

/// What needs another recording when it changes.
fn sound(config: &AppConfig) -> (&SubtitlesConfig, &str) {
    (&config.subtitles, &config.audio.preferred_device_id)
}

struct Running {
    config: Box<AppConfig>,
    worker: WorkerSupervisor,
    window: Arc<Window>,
    live: Live,
    shown: Caption,
    session: u64,
}
impl Running {
    fn show(&mut self, caption: Caption) {
        self.window.show(caption.clone());
        CAPTIONS.show(caption.clone());
        self.shown = caption;
    }
    fn run(mut self, commands: &Receiver<Command>, news: &impl Fn(News)) -> Result<()> {
        CAPTIONS.show(Caption::default());
        let mut status_until = Some(self.load()?);

        let (mut handle, mut samples) = self.listen();
        let mut tried = Instant::now();
        let mut last_sound = Instant::now();
        let mut warned = false;
        let mut failures = 0;
        loop {
            // Asleep while it is quiet, except to put away the model and old text.
            let wait = if handle.is_none() {
                TRY_AGAIN
            } else if self.live.pending() || status_until.is_some() {
                Duration::from_millis(100)
            } else if nonzero_pid(&self.worker.pid_tracker()).is_some() {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(3600)
            };
            select! {
                recv(commands) -> command => match command {
                    Ok(Command::Config(next)) => {
                        let listen = {
                            let ((old, old_microphone), (new, microphone)) = (sound(&self.config), sound(&next));
                            (old.source, &old.app, old_microphone) != (new.source, &new.app, microphone)
                        };
                        let heard = |config: &AppConfig| {
                            (super::model(config).to_owned(), config.subtitles.language.clone())
                        };
                        let changed = heard(&next) != heard(&self.config);
                        self.config = next;
                        // An unchanged configuration leaves the running worker alone.
                        self.worker.replace_config(worker_config(&self.config)?)?;
                        if listen {
                            // The old recording ends first: some devices allow only one.
                            drop(handle.take());
                            (handle, samples) = self.listen();
                        }
                        if changed {
                            self.live = Live::new(streams(&self.config));
                            status_until = Some(self.load()?);
                            // Nobody wants to read what was said meanwhile.
                            samples.try_iter().for_each(drop);
                        } else if listen {
                            self.live = Live::new(streams(&self.config));
                        }
                    }
                    Ok(Command::SoundChanged) => {
                        // Windows moves computer sound along by itself.
                        if cfg!(target_os = "linux") || self.config.subtitles.source == crate::config::SubtitleSource::Microphone {
                            drop(handle.take());
                            (handle, samples) = self.listen();
                        }
                    }
                    Err(_) => return self.worker.shutdown_now(),
                },
                recv(samples) -> packet => match packet {
                    Ok(packet) => {
                        self.live.push(&packet);
                        for packet in samples.try_iter() {
                            self.live.push(&packet);
                        }
                        last_sound = Instant::now();
                    }
                    Err(_) => {
                        // The app or the device went away. Look again in a moment.
                        handle = None;
                        samples = crossbeam_channel::never();
                        tried = Instant::now();
                    }
                },
                default(wait) => {}
            }
            if handle.is_none() && tried.elapsed() >= TRY_AGAIN {
                tried = Instant::now();
                (handle, samples) = self.listen();
            }
            if self.live.pending() && last_sound.elapsed() >= SOUND_STOPPED {
                // Some devices send nothing instead of silence.
                let missing = last_sound.elapsed().as_millis() as usize * SAMPLES_PER_MS;
                self.live.push(&vec![0; missing.min(16_000 * 5)]);
                last_sound = Instant::now();
            }
            let mut failed = None;
            if self.live.streams() {
                while let Some((pcm, ends)) = self.live.take_piece() {
                    self.session += 1;
                    match self.worker.stream_pcm(self.session, &pcm, ends) {
                        Ok(text) => {
                            failures = 0;
                            self.live.wrote(&text);
                        }
                        Err(error) => {
                            failed = Some(error);
                            break;
                        }
                    }
                }
            } else if let Some(pcm) = self.live.take_pass() {
                self.session += 1;
                // The time to load a model again says nothing about its speed.
                let loaded = nonzero_pid(&self.worker.pid_tracker()).is_some();
                let started = Instant::now();
                match self.worker.transcribe_pcm(self.session, &pcm) {
                    Ok(text) => {
                        failures = 0;
                        let took = if loaded {
                            started.elapsed()
                        } else {
                            Duration::ZERO
                        };
                        self.live.heard(&text, took);
                        tracing::debug!(
                            samples = pcm.len(),
                            took_ms = started.elapsed().as_millis() as u64,
                            "subtitle pass"
                        );
                    }
                    Err(error) => failed = Some(error),
                }
            }
            if let Some(error) = failed {
                failures += 1;
                if failures == 3 {
                    return Err(error).context(tr("subtitles.model_failed"));
                }
                tracing::warn!(%error, "subtitle pass failed");
                self.live.failed();
            }
            if self.live.take_behind() && !std::mem::replace(&mut warned, true) {
                news(News::Warning(tr("subtitles.slow")));
            }
            let caption = self.live.caption();
            if status_until.is_some_and(|until| Instant::now() >= until || !caption.is_empty()) {
                status_until = None;
            }
            if status_until.is_none() && caption != self.shown {
                self.show(caption);
            }
            self.worker.shutdown_if_idle(false)?;
        }
    }

    /// Gets the chosen model ready, and tells until when to show that it is.
    fn load(&mut self) -> Result<Instant> {
        self.status(&tr("subtitles.loading"));
        let mut load = || {
            self.worker.warm_up(|| {})?;
            if self.live.streams() {
                // The first piece on a graphics card takes seconds, so nobody waits for this one.
                self.worker.stream_pcm(0, &[0; 32_000], true)?;
            }
            anyhow::Ok(())
        };
        load().with_context(|| tr("subtitles.model_failed"))?;
        let (hint, seconds) = if self.config.subtitles.locked {
            ("subtitles.listening", 2)
        } else {
            ("subtitles.move", 5)
        };
        self.status(&tr(hint));
        Ok(Instant::now() + Duration::from_secs(seconds))
    }

    fn status(&mut self, text: &str) {
        let caption = Caption {
            settled: String::new(),
            unsure: text.to_owned(),
        };
        self.show(caption);
    }

    fn listen(&self) -> (Option<SoundHandle>, Receiver<Vec<i16>>) {
        // Holds what arrives during a pass, up to a few minutes.
        let (tx, rx) = bounded(4096);
        let (subtitles, microphone) = sound(&self.config);
        match computer_sound::start(subtitles.source, &subtitles.app, microphone, tx) {
            Ok(handle) => (Some(handle), rx),
            Err(error) => {
                tracing::debug!(%error, "nothing to listen to yet");
                (None, crossbeam_channel::never())
            }
        }
    }
}
