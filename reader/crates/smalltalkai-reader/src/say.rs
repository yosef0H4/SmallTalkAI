//! The typing box: a second reader with its own voice, output and queue. Everything between the
//! text and the sound is the code that reads aloud, so both split, prepare and speak the same way.
use super::*;
use reader_core::phrases::{self, Phrases};

const WAITING: usize = 50;
/// Fits in one message between the programs.
const LONGEST: usize = 20_000;

pub(crate) struct Talker {
    app: App,
    line: Mutex<Line>,
}

#[derive(Default)]
struct Line {
    /// The texts, and whether the sound of each is kept.
    waiting: VecDeque<(String, bool)>,
    /// The whole text that is being said, for showing where in it the voice is.
    now: String,
    speaking: bool,
    /// The reading of `now`, so that only this one is cut off.
    generation: Option<u64>,
    /// Counts the times that the text being said lost its turn, so one taken just before that is
    /// not said after it.
    turn: u64,
    /// Counts the stops, which also end the making of sentences.
    stops: u64,
    making: Option<Making>,
}

/// How far the sentences are that are made ahead.
#[derive(Clone, Default, serde::Serialize)]
struct Making {
    done: usize,
    total: usize,
    /// Set when it ended early.
    problem: Option<String>,
}

impl App {
    /// Made when the box is first used, so it costs nothing before.
    fn talker(&self) -> &Arc<Talker> {
        self.inner.talker.get_or_init(|| {
            Arc::new(Talker {
                app: Self::second(self.inner.store.for_say()),
                line: Mutex::default(),
            })
        })
    }

    /// Another reader beside the first one, with a voice, an output and a queue of its own.
    pub(crate) fn second(store: ConfigStore) -> App {
        let mut app = App::new(store);
        let inner = Arc::get_mut(&mut app.inner).expect("a new reader has one owner");
        inner.audio = Arc::new(AudioOutput::with_second());
        // The tooltip and the listeners belong to the first reader.
        inner.desktop_enabled = AtomicBool::new(false);
        app
    }

    /// Linux: the microphone may be gone since the sound server started again.
    pub(crate) fn own_microphone(&self) {
        #[cfg(target_os = "linux")]
        if self.inner.store.load().is_ok_and(|config| {
            let devices = config.playback.only_on.unwrap_or_default();
            devices
                .iter()
                .any(|id| id == reader_core::config::OWN_MICROPHONE)
        }) {
            if let Err(error) = reader_core::pulse::own_microphone(true) {
                tracing::error!(%error, "could not make the microphone");
            }
        }
    }

    /// Says `text` instead of what is being said, or after it if the user wants that. `keep` is for a sentence that is said often.
    pub(crate) fn say(&self, text: &str, keep: bool) -> Result<String> {
        let text = text.trim();
        anyhow::ensure!(!text.is_empty(), "there is nothing to say");
        anyhow::ensure!(text.len() <= LONGEST, "the text is too long");
        let talker = self.talker();
        let finish_first = self.inner.store.load()?.say.finish_first;
        let devices = talker.app.inner.store.load()?.playback.only_on;
        anyhow::ensure!(
            devices.is_none_or(|all| !all.is_empty()),
            playback::NO_OUTPUT
        );
        let replaced = {
            let mut line = talker.line();
            let replaced = line.add(text, keep, finish_first)?;
            if !std::mem::replace(&mut line.speaking, true) {
                let talker = Arc::clone(talker);
                std::thread::spawn(move || talker.speak_all());
            }
            replaced
        };
        if let Some(generation) = replaced {
            // It fails when that text has just ended by itself.
            let _ = talker
                .app
                .begin_read_intent_if_generation(false, Some(generation));
        }
        self.show_hud();
        Ok("Speaking".into())
    }

    /// Loads the voice, so the first words come at once. It stays loaded while `window`, the
    /// program of the box, runs: nobody waits for it again in the middle of a conversation.
    pub(crate) fn say_prepare(&self, window: u32) -> Result<String> {
        let talker = self.talker();
        talker.app.inner.tts.window.store(window, Ordering::Release);
        if talker.line().speaking {
            return Ok("The voice is ready".into());
        }
        self.own_microphone();
        talker.app.action_prepare()
    }

    /// Makes the sound of sentences that have none yet, one after the other.
    pub(crate) fn say_make(&self, texts: Vec<String>) -> Result<String> {
        let talker = Arc::clone(self.talker());
        let stops = {
            let mut line = talker.line();
            anyhow::ensure!(!line.is_making(), "the sentences are being made already");
            line.making = Some(Making {
                total: texts.len(),
                ..Making::default()
            });
            line.stops
        };
        std::thread::spawn(move || {
            let made = texts.iter().try_for_each(|text| {
                talker.make(text, stops)?;
                if let Some(making) = &mut talker.line().making {
                    making.done += 1;
                }
                anyhow::Ok(())
            });
            if let Err(error) = made {
                tracing::error!(%error, "could not make the sentences");
                if let Some(making) = &mut talker.line().making {
                    making.problem = Some(error.to_string());
                }
            }
            talker.app.schedule_idle_lease_if_current();
        });
        Ok("Making the sentences".into())
    }

    pub(crate) fn say_stop(&self) -> Result<String> {
        if let Some(talker) = self.inner.talker.get() {
            {
                let mut line = talker.line();
                line.waiting.clear();
                line.turn += 1;
                line.stops += 1;
            }
            talker.app.begin_read_intent()?;
        }
        Ok("Stopped".into())
    }

    /// Lets go of the voice, for "unload" and when the app closes.
    pub(crate) fn say_unload(&self) -> Result<()> {
        self.say_stop()?;
        match self.inner.talker.get() {
            Some(talker) => talker.app.inner.tts.shutdown(),
            None => Ok(()),
        }
    }

    /// The same words as the reader's own status, and how many texts wait.
    pub(crate) fn say_status(&self) -> serde_json::Value {
        let Some(talker) = self.inner.talker.get() else {
            return serde_json::Value::Null;
        };
        let (waiting, speaking, text, making) = {
            let line = talker.line();
            (
                line.waiting.len(),
                line.speaking,
                line.now.clone(),
                line.making.clone(),
            )
        };
        let mut status = talker.app.status();
        status["waiting"] = waiting.into();
        status["speaking"] = speaking.into();
        status["text"] = text.into();
        status["output_problem"] = talker.app.inner.audio.trouble().into();
        status["making"] = serde_json::json!(making);
        status
    }
}

impl Line {
    /// Returns the reading that must end for this text.
    fn add(&mut self, text: &str, keep: bool, finish_first: bool) -> Result<Option<u64>> {
        if !finish_first {
            self.waiting.clear();
            self.turn += 1;
        }
        anyhow::ensure!(self.waiting.len() < WAITING, "too many texts are waiting");
        self.waiting.push_back((text.to_owned(), keep));
        Ok(self.generation.filter(|_| !finish_first))
    }
    fn is_making(&self) -> bool {
        self.making
            .as_ref()
            .is_some_and(|making| making.problem.is_none() && making.done < making.total)
    }
}

impl Talker {
    fn phrase(&self, text: &str) -> Result<phrases::Phrase> {
        let config = self.app.inner.store.load()?;
        let phrase =
            Phrases::new(phrases::root(&reader_core::config::data_dir()), &config).of(text);
        phrase.begin()?;
        Ok(phrase)
    }

    /// Speaking goes first: what is typed meanwhile does not wait for all of this.
    fn make(&self, text: &str, stops: u64) -> Result<()> {
        let phrase = self.phrase(text)?;
        if phrase.ready() {
            return Ok(());
        }
        let saved = self.app.inner.store.load()?;
        let keyboard = self.app.inner.route_language.lock().unwrap().clone();
        let config = saved.routed_text(text, keyboard.as_deref())?;
        for unit in plan_speech(text, config.speech.processing_mode)? {
            let config = media_routing::unit_route(&config, &unit.text)?;
            let spoken =
                reader_core::launch::prepare_speech_text(&config, &unit.text, unit.starts_in_code);
            let part = phrase.part(&config, &spoken);
            if spoken.trim().is_empty() || part.is_file() {
                continue;
            }
            let mut config = config;
            config.speech.fallback_to_local = false;
            let (samples, rate) = self.app.inner.tts.collect(
                &config,
                &unit.text,
                SynthesisOptions {
                    priority: false,
                    starts_in_code: unit.starts_in_code,
                    voice: &config.speech.voice,
                    speed: config.speech.speed,
                    request_id: None,
                    lifetime: None,
                    current: &|| self.line().stops == stops,
                },
            )?;
            phrases::store(&part, &samples, rate)?;
        }
        phrase.finish()
    }

    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn speak_all(&self) {
        self.app.own_microphone();
        loop {
            let ((text, keep), turn) = {
                let mut line = self.line();
                line.generation = None;
                match line.waiting.pop_front() {
                    Some(next) => {
                        line.now.clone_from(&next.0);
                        (next, line.turn)
                    }
                    None => {
                        line.speaking = false;
                        return;
                    }
                }
            };
            let generation = match self.app.begin_read_intent() {
                Ok(generation) => generation,
                Err(error) => {
                    tracing::error!(%error, "could not start speaking");
                    continue;
                }
            };
            self.line().generation = Some(generation);
            match self
                .app
                .plan_text("say".into(), &text, generation, Default::default())
            {
                Ok((config, mut session, sentence)) => {
                    // Without a place for it, it is still said.
                    session.kept = keep
                        .then_some(&text)
                        .and_then(|text| self.phrase(text).ok());
                    if self.line().turn != turn {
                        let _ = self.app.begin_read_intent();
                        continue;
                    }
                    self.app.run_session(config, session, sentence)
                }
                Err(error) => self.app.report_intent_failure(
                    generation,
                    "Reading request failed",
                    &error,
                    false,
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(folder: &Path) -> App {
        let config = folder.join("config.json");
        // No voice is installed here, so every text ends with a problem instead of sound.
        std::fs::write(&config, r#"{"reading":{}}"#).unwrap();
        App::new(ConfigStore::new(config))
    }

    #[test]
    fn new_words_take_the_place_of_old_ones_unless_those_may_finish() {
        let mut line = Line {
            generation: Some(7),
            ..Line::default()
        };
        let waits = |line: &Line| {
            let texts = line.waiting.iter().map(|(text, _)| text.clone());
            texts.collect::<Vec<_>>()
        };
        assert_eq!(line.add("one", false, true).unwrap(), None);
        assert_eq!(line.add("two", false, true).unwrap(), None);
        assert_eq!(
            (waits(&line), line.turn),
            (vec!["one".into(), "two".into()], 0)
        );
        assert_eq!(line.add("yes", false, false).unwrap(), Some(7));
        assert_eq!((waits(&line), line.turn), (vec!["yes".to_owned()], 1));
        // Making the sentences ahead goes on.
        assert_eq!(line.stops, 0);
    }

    #[test]
    fn it_costs_nothing_until_used_and_never_touches_the_reader() {
        let folder = tempfile::tempdir().unwrap();
        let app = app(folder.path());
        app.inner.desktop_enabled.store(false, Ordering::Relaxed);
        assert!(app.say_status().is_null());
        app.say_stop().unwrap();
        assert!(app.say_status().is_null());

        let reading = app.begin_read_intent().unwrap();
        assert!(app.say("  ", false).is_err());
        app.say("hello", false).unwrap();
        app.say("again", false).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while app.say_status()["speaking"] == true {
            assert!(Instant::now() < until, "the queue never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
        let status = app.say_status();
        assert_eq!(status["waiting"], 0);
        assert_eq!(status["activity"]["phase"], "error");
        assert!(app.inner.generation.accepts(reading));
        assert_eq!(app.status()["activity"]["phase"], "idle");
    }
}
