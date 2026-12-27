//! Sends the pieces of live talking to the reader, which says them. On a thread of its own, so
//! hearing the next words never waits for the voice.
use super::pieces::Pieces;
use super::service::News;
use crate::config::AppConfig;
use crate::localization::tr;
use crate::reader;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The voice does not come back by itself after this many failures in a row.
const GIVE_UP: u32 = 3;
/// There is one live voice in the reader. The next one starts after the last one ended.
static VOICE: Mutex<()> = Mutex::new(());

pub(super) struct Speaker {
    /// Closed when this is dropped, which ends the voice.
    out: Sender<String>,
    pieces: Pieces,
}
impl Speaker {
    pub fn start(news: impl Fn(News) + Send + 'static) -> std::io::Result<Self> {
        let (out, pieces) = unbounded();
        std::thread::Builder::new()
            .name("live-talk".into())
            .spawn(move || {
                let _one = VOICE.lock().unwrap_or_else(PoisonError::into_inner);
                speak(&pieces, &news);
                if let Err(error) = reader::live_talk_stop() {
                    tracing::warn!(%error, "the live voice was not stopped");
                }
            })?;
        Ok(Self {
            out,
            pieces: Pieces::default(),
        })
    }
    /// Takes what was heard since the last time, and says what is ready.
    pub fn hear(&mut self, (words, ended): (String, bool), quiet: Duration) {
        let now = Instant::now();
        self.pieces.add(&words, now);
        while let Some(piece) = self.pieces.take(now, quiet, ended) {
            let _ = self.out.send(piece);
        }
    }
    /// Whether words wait to be said, so the time matters although nothing new is heard.
    pub fn waits(&self) -> bool {
        self.pieces.waits()
    }
}

fn speak(pieces: &Receiver<String>, news: &impl Fn(News)) {
    // Something about the sound outputs, which the user has to know: others may hear nothing.
    let tell = |known: Option<String>| {
        if let Some(known) = known {
            news(News::Warning(tr(&known)));
        }
    };
    match reader::live_talk_start() {
        Ok(known) => {
            news(News::Ready);
            tell(known);
        }
        Err(error) => {
            tracing::warn!(%error, "live talking has no voice");
            return news(News::Failed(tr(&error.to_string())));
        }
    }
    let mut failures = 0;
    while let Ok(piece) = pieces.recv() {
        let error = match reader::live_talk(&piece) {
            Ok(known) => {
                failures = 0;
                tell(known);
                continue;
            }
            Err(error) => error,
        };
        tracing::warn!(%error, "live talking could not say something");
        failures += 1;
        if failures == GIVE_UP {
            return news(News::Failed(tr(&error.to_string())));
        }
        if failures == 1 {
            let known = error.to_string();
            let about_outputs = known.starts_with("say.");
            news(News::Warning(tr(if about_outputs {
                &known
            } else {
                "live_talk.unsaid"
            })));
        }
    }
}

/// What needs a new start of the voice when it changes.
pub(super) fn differs(old: &AppConfig, new: &AppConfig) -> bool {
    let voice = |config: &AppConfig| {
        let reading = config.reading.clone().for_live_talk();
        (reading.speech, reading.playback)
    };
    voice(old) != voice(new)
}
