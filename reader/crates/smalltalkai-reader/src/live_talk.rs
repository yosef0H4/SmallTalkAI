//! Live talking: a third reader that says pieces of speech while the user goes on talking. One
//! long reading keeps the output open, and pieces stay text until just before they are needed, so
//! the voice can hurry, or skip what is too old, and stay with what is being said now.
use super::*;

/// The next piece is made while this much sound is left.
const AHEAD: Duration = Duration::from_millis(450);
const LOOK_AGAIN: Duration = Duration::from_millis(20);
/// About how fast a voice speaks, only for guessing how long a text takes.
const LETTERS_A_SECOND: f32 = 15.0;
/// Pieces that wait are said together up to this length: one sentence sounds better than parts.
const TOGETHER: usize = 90;
/// Seconds behind the user from which it speaks faster. Nobody notices the first step.
const HURRY: [(f32, f32); 2] = [(2.5, 1.2), (1.0, 1.1)];
/// Further behind than this, old words are left out until only this many seconds of them wait.
const TOO_FAR_BEHIND: f32 = 5.0;
const CAUGHT_UP: f32 = 2.0;
/// Fits in one message between the programs.
const LONGEST: usize = 4_000;

pub(crate) struct LiveTalker {
    app: App,
    line: Mutex<Line>,
    changed: Condvar,
}

#[derive(Default)]
struct Line {
    waiting: VecDeque<String>,
    /// The reading that says all of it. None while it is off.
    generation: Option<u64>,
    /// What went wrong since the last piece came.
    problem: Option<String>,
    /// Whether the user knows that one of the sound outputs is gone.
    told: bool,
}

fn seconds(text: &str) -> f32 {
    text.chars().count() as f32 / LETTERS_A_SECOND
}

impl Line {
    fn behind(&self) -> f32 {
        self.waiting.iter().map(|piece| seconds(piece)).sum()
    }
    /// What to say next and how much faster than usual, with `ahead` seconds of sound left.
    fn next(&mut self, ahead: f32) -> Option<(String, f32)> {
        if ahead + self.behind() > TOO_FAR_BEHIND {
            while self.waiting.len() > 1 && self.behind() > CAUGHT_UP {
                self.waiting.pop_front();
            }
        }
        let behind = ahead + self.behind();
        let faster = HURRY
            .iter()
            .find(|(from, _)| behind > *from)
            .map_or(1.0, |(_, faster)| *faster);
        let mut text = self.waiting.pop_front()?;
        while let Some(next) = self.waiting.front() {
            if text.ends_with(['.', '!', '?', '\u{61f}']) || text.len() + next.len() > TOGETHER {
                break;
            }
            text.push(' ');
            text.push_str(next);
            self.waiting.pop_front();
        }
        Some((text, faster))
    }
}

impl App {
    /// Loads the voice and opens the output, so a missing one is told now and the first words come
    /// at once. The voice stays loaded while the program `window` runs.
    pub(crate) fn live_talk_start(&self, window: u32) -> Result<String> {
        let talker = self
            .inner
            .live_talker
            .get_or_init(|| {
                Arc::new(LiveTalker {
                    app: Self::second(self.inner.store.for_live_talk()),
                    line: Mutex::default(),
                    changed: Condvar::new(),
                })
            })
            .clone();
        let app = &talker.app;
        self.live_talk_stop()?;
        app.own_microphone();
        app.inner.tts.window.store(window, Ordering::Release);
        app.action_prepare()?;
        let generation = app.begin_read_intent()?;
        app.inner.audio.replace(generation);
        let playback = app.inner.store.load()?.playback;
        app.inner
            .audio
            .open(&playback, generation, &|| app.accepts(generation))?;
        *talker.line() = Line {
            generation: Some(generation),
            ..Line::default()
        };
        let told = talker.told_once().unwrap_or("Live talking is on");
        std::thread::Builder::new()
            .name("live-talk".into())
            .spawn(move || talker.run(generation))?;
        Ok(told.into())
    }

    /// Says a piece after those that wait. Fails when an earlier piece could not be said.
    pub(crate) fn live_talk(&self, text: &str) -> Result<String> {
        anyhow::ensure!(text.len() <= LONGEST, "the text is too long");
        let talker = self.inner.live_talker.get();
        let talker = talker.context("live talking is off")?;
        let mut line = talker.line();
        anyhow::ensure!(line.generation.is_some(), "live talking is off");
        if !text.trim().is_empty() {
            line.waiting.push_back(text.trim().to_owned());
            talker.changed.notify_all();
        }
        if let Some(problem) = line.problem.take() {
            bail!(problem);
        }
        drop(line);
        Ok(talker.told_once().unwrap_or("Speaking").into())
    }

    /// Silent at once. The voice goes when it was not needed for a while.
    pub(crate) fn live_talk_stop(&self) -> Result<String> {
        let Some(talker) = self.inner.live_talker.get() else {
            return Ok("Live talking is off".into());
        };
        let was_on = std::mem::take(&mut *talker.line()).generation.is_some();
        talker.changed.notify_all();
        let app = &talker.app;
        app.inner.tts.window.store(0, Ordering::Release);
        if was_on {
            app.begin_read_intent()?;
            *app.inner.session.lock().unwrap() = None;
            app.schedule_idle_lease_if_current();
        }
        Ok("Live talking is off".into())
    }

    fn accepts(&self, generation: u64) -> bool {
        self.inner.generation.accepts(generation)
    }
}

impl LiveTalker {
    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// What is wrong with the sound outputs, the first time that it is.
    fn told_once(&self) -> Option<&'static str> {
        let trouble = self.app.inner.audio.trouble();
        let told = std::mem::replace(&mut self.line().told, !trouble.is_empty());
        (!trouble.is_empty() && !told).then_some(trouble)
    }
    /// The sound that is still to be heard.
    fn ahead(&self) -> Duration {
        let audio = &self.app.inner.audio;
        Duration::from_secs_f32(audio.queued() as f32 / audio.output_rate().max(1) as f32)
    }

    fn run(&self, generation: u64) {
        while let Some((text, faster)) = self.wait(generation) {
            let started = Instant::now();
            if let Err(error) = self.speak(&text, faster, generation) {
                if self.app.accepts(generation) {
                    tracing::error!(%error, "a piece of live talking was not said");
                    self.line().problem = Some(error.to_string());
                }
            }
            tracing::debug!(
                letters = text.chars().count(),
                faster,
                took_ms = started.elapsed().as_millis() as u64,
                "live talking"
            );
        }
    }
    /// The next piece when it is time for it. None when live talking ended.
    fn wait(&self, generation: u64) -> Option<(String, f32)> {
        let mut line = self.line();
        while line.generation == Some(generation) {
            if !line.waiting.is_empty() {
                self.app.inner.audio.drop_silence_at_the_end();
            }
            let ahead = self.ahead();
            if ahead <= AHEAD {
                if let Some(next) = line.next(ahead.as_secs_f32()) {
                    return Some(next);
                }
            }
            line = if line.waiting.is_empty() {
                self.changed.wait(line)
            } else {
                self.changed
                    .wait_timeout(line, LOOK_AGAIN)
                    .map(|(line, _)| line)
                    .map_err(|error| std::sync::PoisonError::new(error.into_inner().0))
            }
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        None
    }
    fn speak(&self, text: &str, faster: f32, generation: u64) -> Result<()> {
        let app = &self.app;
        let saved = app.inner.store.load()?;
        let follows =
            saved.speech.selection.mode == reader_core::routing::SelectionMode::FollowKeyboard;
        let keyboard = follows.then(|| query_keyboard_language().ok()).flatten();
        let config = saved.routed_text(text, keyboard.as_deref())?;
        let units = plan_speech(text, config.speech.processing_mode)?;
        let session = Session {
            kept: None,
            options: Default::default(),
            job_id: Uuid::new_v4().to_string(),
            generation,
            source: "live_talk".into(),
            preparation: Arc::new(chunk_stream::Progress::new(units.len())),
            units,
        };
        // Stopping cancels what the voice is making for this one.
        *app.inner.session.lock().unwrap() = Some(session.clone());
        // Voices begin with silence, which is left out before every piece.
        app.inner
            .audio
            .inner
            .begun
            .store(u64::MAX, Ordering::Relaxed);
        for unit in &session.units {
            let mut config = media_routing::unit_route(&config, &unit.text)?;
            let spoken =
                reader_core::launch::prepare_speech_text(&config, &unit.text, unit.starts_in_code);
            if spoken.trim().is_empty() {
                continue;
            }
            config.speech.speed *= faster;
            app.inner
                .tts
                .synthesize(app, &config, &session, unit, |_, _| {})?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(pieces: &[&str]) -> Line {
        Line {
            waiting: pieces.iter().map(|piece| (*piece).to_owned()).collect(),
            ..Line::default()
        }
    }

    #[test]
    fn pieces_that_wait_are_said_together_up_to_the_end_of_a_sentence() {
        let mut one = line(&["well I", "think so.", "Bye"]);
        assert_eq!(one.next(0.0).unwrap().0, "well I think so.");
        assert_eq!(one.next(0.0).unwrap(), ("Bye".into(), 1.0));
        assert_eq!(one.next(0.0), None);
    }

    #[test]
    fn it_hurries_when_late_and_skips_the_oldest_when_too_late() {
        let second = "fifteen letters";
        assert_eq!(seconds(second), 1.0);
        assert_eq!(line(&[second]).next(0.4).unwrap().1, 1.1);
        assert_eq!(line(&[second, second]).next(0.7).unwrap().1, 1.2);
        // Nine seconds behind: the newest two are kept, and said without a pause.
        let pieces: Vec<String> = (1..=9).map(|n| format!("fifteen lette.{n}")).collect();
        let mut late = line(&pieces.iter().map(String::as_str).collect::<Vec<_>>());
        let (text, faster) = late.next(0.4).unwrap();
        assert_eq!(text, "fifteen lette.8 fifteen lette.9");
        assert_eq!(faster, 1.1);
        // One long piece is never dropped: nothing newer could take its place.
        let long = "word ".repeat(60);
        assert_eq!(line(&[&long]).next(0.0).unwrap().0, long);
    }

    #[test]
    fn it_costs_nothing_while_off_and_a_missing_voice_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.json");
        std::fs::write(&config, r#"{"reading":{}}"#).unwrap();
        let app = App::new(ConfigStore::new(config));
        app.inner.desktop_enabled.store(false, Ordering::Relaxed);
        app.live_talk_stop().unwrap();
        assert!(app.inner.live_talker.get().is_none());
        assert!(app.live_talk("hello").is_err());
        assert!(app.live_talk_start(std::process::id()).is_err());
        assert!(app.live_talk("hello").is_err(), "it did not start");
    }
}
