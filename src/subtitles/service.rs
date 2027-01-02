//! Runs the subtitles, and live talking, inside the background service.
use super::board::CAPTIONS;
use super::live::{Caption, Live};
use super::panel::{Look, Touched};
use super::speaker::{self, Speaker};
use super::window::Window;
use super::Words;
use crate::capture::computer_sound::{self, SoundHandle};
use crate::capture::inference_supervisor::{nonzero_pid, WorkerConfig, WorkerSupervisor};
use crate::capture::process::force_terminate_pid;
use crate::config::{AppConfig, SubtitlesConfig};
use crate::localization::tr;
use anyhow::{Context, Result};
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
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
    /// Live talking can be used now.
    Ready,
    /// The user pressed the lock on the subtitles.
    Locked,
    /// The subtitles ended by themselves.
    Failed(String),
    /// Whether the model is in memory now.
    InMemory(bool),
}

/// The window with the words. There is none while the user does not want to see their own.
struct Screen {
    words: Words,
    window: Mutex<Option<Window>>,
    news: Box<dyn Fn(News) + Send + Sync>,
}
impl Screen {
    fn window(&self) -> std::sync::MutexGuard<'_, Option<Window>> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn show(&self, caption: &Caption) {
        if let Some(window) = &*self.window() {
            window.show(caption.clone());
        }
        CAPTIONS.show(self.words, caption);
    }
    fn configure(self: &Arc<Self>, config: &AppConfig) -> Result<()> {
        let look = Look::new(self.words.of(config), &tr("subtitles.move"));
        let mut window = self.window();
        if !self.words.shown(config) {
            *window = None;
        } else if let Some(window) = &*window {
            window.set_look(look);
        } else {
            let screen = Arc::downgrade(self);
            let words = self.words;
            *window = Some(Window::spawn(look, move |touched| {
                save(words, touched);
                if let (Touched::Locked, Some(screen)) = (touched, screen.upgrade()) {
                    (screen.news)(News::Locked);
                }
            })?);
        }
        Ok(())
    }
}
/// The file is the only place this is kept. The service hears about the change.
fn save(words: Words, touched: Touched) {
    let saved = AppConfig::update(|config| {
        let subtitles = words.of_mut(config);
        match touched {
            Touched::Moved(place, lines) => {
                (subtitles.x, subtitles.y, subtitles.width) = (place.x, place.y, place.width);
                subtitles.lines = lines as u32;
            }
            Touched::Locked => subtitles.locked = true,
        }
        Ok(())
    });
    if let Err(error) = saved {
        tracing::warn!(%error, "saving where the subtitles are");
    }
}

/// What is on now.
#[derive(Default)]
pub struct Listening([Option<Subtitles>; 2]);
impl Listening {
    pub fn slot(&mut self, words: Words) -> &mut Option<Subtitles> {
        &mut self.0[words as usize]
    }
    pub fn is_on(&self, words: Words) -> bool {
        self.0[words as usize].is_some()
    }
    /// "off" or "on", as the shells and Settings know it.
    pub fn state(&self, words: Words) -> &'static str {
        if self.is_on(words) {
            "on"
        } else {
            "off"
        }
    }
    pub fn running(&self) -> impl Iterator<Item = &Subtitles> {
        self.0.iter().flatten()
    }
}

pub struct Subtitles {
    commands: Option<Sender<Command>>,
    screen: Arc<Screen>,
    worker_pid: Arc<AtomicU32>,
    finished: Receiver<()>,
    /// Ending one makes its model and voice fail. That is no news, and must not end the next one.
    ended: Arc<AtomicBool>,
}
impl Subtitles {
    pub fn start(
        words: Words,
        config: &AppConfig,
        news: impl Fn(News) + Clone + Send + Sync + 'static,
    ) -> Result<Self> {
        let ended = Arc::new(AtomicBool::new(false));
        let over = Arc::clone(&ended);
        // Also after the end, or the app would think that the model is still there.
        let memory = news.clone();
        let news = move |told| {
            if !over.load(Ordering::Acquire) {
                news(told);
            }
        };
        let mut worker = WorkerSupervisor::new(worker_config(words, config)?);
        worker.when_loaded(move |loaded| memory(News::InMemory(loaded)));
        let worker_pid = worker.pid_tracker();
        let screen = Arc::new(Screen {
            words,
            window: Mutex::new(None),
            news: Box::new(news.clone()),
        });
        screen.configure(config)?;
        let (commands, receiver) = unbounded();
        let (finished_tx, finished) = bounded(1);
        let running = Running {
            config: Box::new(config.clone()),
            worker,
            screen: Arc::clone(&screen),
            live: live(words, config),
            speaker: None,
            words,
            shown: Caption::default(),
            session: 0,
            missing: std::cell::Cell::new(false),
            unheard: std::cell::Cell::new(0),
        };
        std::thread::Builder::new()
            .name("subtitles".into())
            .spawn(move || {
                if let Err(error) = running.run(&receiver, &news) {
                    tracing::warn!(error = %format!("{error:#}"), ?words, "subtitles ended");
                    // The outermost one is for people. What is below it is in the log.
                    news(News::Failed(error.to_string()));
                }
                let _ = finished_tx.send(());
            })?;
        Ok(Self {
            commands: Some(commands),
            screen,
            worker_pid,
            finished,
            ended,
        })
    }

    pub fn configure(&self, config: &AppConfig) {
        if let Err(error) = self.screen.configure(config) {
            tracing::warn!(%error, "the window of the subtitles");
        }
        self.send(Command::Config(Box::new(config.clone())));
    }
    /// The output device or the microphone changed.
    pub fn sound_changed(&self) {
        self.send(Command::SoundChanged);
    }
    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }
}
impl Drop for Subtitles {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        // Goes away even if the pointer is on it.
        if let Some(window) = self.screen.window().take() {
            window.set_look(Look {
                locked: true,
                ..Default::default()
            });
            window.show(Caption::default());
        }
        CAPTIONS.off(self.screen.words);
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

fn worker_config(words: Words, config: &AppConfig) -> Result<WorkerConfig> {
    let subtitles = words.of(config);
    let (path, device, threads) =
        super::choice(config, subtitles).with_context(|| words.text("missing"))?;
    let mut worker = WorkerConfig::for_model(config, &subtitles.language, path)?;
    worker.inference_device = device;
    if let Some((folder, card)) = crate::modules::subtitles_runtime(config, subtitles) {
        (worker.runtime_dir, worker.vulkan_adapter) = (folder, card);
    }
    worker.threads = threads;
    // Subtitles run for hours, often beside a game.
    worker.urgent = false;
    Ok(worker)
}

fn live(words: Words, config: &AppConfig) -> Live {
    let model = config.model_dir_path().join(super::model(words.of(config)));
    let streams = crate::models::streams(&model);
    match words {
        Words::Others => Live::new(streams),
        Words::Own => Live::telling(streams),
    }
}

/// What needs another recording when it changes.
fn sound(words: Words, config: &AppConfig) -> (&SubtitlesConfig, &str) {
    (words.of(config), &config.audio.preferred_device_id)
}

struct Running {
    config: Box<AppConfig>,
    worker: WorkerSupervisor,
    words: Words,
    screen: Arc<Screen>,
    live: Live,
    /// Only live talking has one.
    speaker: Option<Speaker>,
    shown: Caption,
    session: u64,
    /// Whether the user knows that the chosen microphone is gone.
    missing: std::cell::Cell<bool>,
    /// Failed tries in a row to open the sound.
    unheard: std::cell::Cell<u8>,
}
impl Running {
    fn show(&mut self, caption: Caption) {
        self.screen.show(&caption);
        self.shown = caption;
    }
    fn run(
        mut self,
        commands: &Receiver<Command>,
        news: &(impl Fn(News) + Clone + Send + 'static),
    ) -> Result<()> {
        // The voice loads beside the model.
        self.speak_from_now(news)?;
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
            } else if self.live.pending()
                || status_until.is_some()
                || self.speaker.as_ref().is_some_and(Speaker::waits)
            {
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
                            let ((old, old_microphone), (new, microphone)) =
                                (sound(self.words, &self.config), sound(self.words, &next));
                            (old.source, &old.app, old_microphone) != (new.source, &new.app, microphone)
                        };
                        let heard = |config| {
                            let subtitles = self.words.of(config);
                            (super::model(subtitles).to_owned(), subtitles.language.clone())
                        };
                        let changed = heard(&next) != heard(&self.config);
                        let speaks = self.speaker.is_some() && speaker::differs(&self.config, &next);
                        self.config = next;
                        // An unchanged configuration leaves the running worker alone.
                        self.worker.replace_config(worker_config(self.words, &self.config)?)?;
                        if listen {
                            // The old recording ends first: some devices allow only one.
                            drop(handle.take());
                            (handle, samples) = self.listen();
                        }
                        if speaks {
                            self.speak_from_now(news)?;
                        }
                        if changed {
                            self.live = live(self.words, &self.config);
                            status_until = Some(self.load()?);
                            // Nobody wants to read what was said meanwhile.
                            samples.try_iter().for_each(drop);
                        } else if listen {
                            self.live = live(self.words, &self.config);
                        }
                    }
                    Ok(Command::SoundChanged) => {
                        // Windows moves computer sound along by itself.
                        if cfg!(target_os = "linux") || self.words.of(&self.config).source == crate::config::SubtitleSource::Microphone {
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
                    return Err(error).context(self.words.text("model_failed"));
                }
                tracing::warn!(%error, "subtitle pass failed");
                self.live.failed();
            }
            if self.live.take_behind() && !std::mem::replace(&mut warned, true) {
                news(News::Warning(self.words.text("slow")));
            }
            if let Some(speaker) = &mut self.speaker {
                speaker.hear(self.live.take_fresh(), self.live.quiet());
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

    /// Starts the voice of live talking, or starts it again with other settings.
    fn speak_from_now(&mut self, news: &(impl Fn(News) + Clone + Send + 'static)) -> Result<()> {
        if self.words == Words::Own {
            self.speaker = None;
            self.speaker = Some(Speaker::start(news.clone())?);
        }
        Ok(())
    }

    /// Gets the chosen model ready, and tells until when to show that it is.
    fn load(&mut self) -> Result<Instant> {
        self.status(&tr("subtitles.loading"));
        let words = self.words;
        let mut load = || {
            self.worker.warm_up(|| {})?;
            if self.live.streams() {
                // The first piece on a graphics card takes seconds, so nobody waits for this one.
                self.worker.stream_pcm(0, &[0; 32_000], true)?;
            }
            anyhow::Ok(())
        };
        load().with_context(|| words.text("model_failed"))?;
        let (hint, seconds) = if self.words.of(&self.config).locked {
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
        let (subtitles, microphone) = sound(self.words, &self.config);
        let source = match self.words {
            Words::Others => subtitles.source,
            Words::Own => crate::config::SubtitleSource::Microphone,
        };
        match computer_sound::start(source, &subtitles.app, microphone, tx) {
            // Everybody would hear what another microphone hears.
            Ok(handle) if self.words == Words::Own && handle.is_replacement() => {
                if !self.missing.replace(true) {
                    (self.screen.news)(News::Warning(tr("live_talk.no_microphone")));
                }
                (None, crossbeam_channel::never())
            }
            Ok(handle) => {
                self.missing.set(false);
                self.unheard.set(0);
                (Some(handle), rx)
            }
            Err(error) => {
                tracing::debug!(%error, "nothing to listen to yet");
                let failures = self.unheard.get().saturating_add(1);
                self.unheard.set(failures);
                // Once may be a device that is just changing.
                if failures == 2 {
                    tracing::warn!(%error, ?source, "no sound to listen to");
                    (self.screen.news)(News::Warning(tr("subtitles.no_sound")));
                }
                (None, crossbeam_channel::never())
            }
        }
    }
}
