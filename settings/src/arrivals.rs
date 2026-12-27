//! What other parts of the app bring into the window: on a phone, a file that was picked or that
//! another app shared, once Android has turned it into text.
use crate::pages::area_key;
use crate::state::{App, Opening, Post};
use crate::words::t;
use rune::Tx;
use smalltalkai::transcript::Transcript;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};

pub enum Arrival {
    /// The first page, for somebody who wants to see the text.
    Show,
    /// The keyboard's page, from its settings key.
    Keyboard,
    /// A tab of the models, for somebody who wants to use something and has not chosen one.
    Models(usize),
    /// The pages of Type to talk, from its window.
    Talk,
    Sentences,
    Opening,
    /// How much of the recording is text by now, in percent.
    Progress(u32),
    /// `aloud` is `None` when the setting for opened files decides.
    Text {
        name: String,
        said: Transcript,
        aloud: Option<bool>,
    },
    Problem(String),
    /// A permission or something else outside of this window changed.
    Changed,
}

struct Door {
    window: Option<Post>,
    waiting: Vec<Arrival>,
}
static DOOR: Mutex<Door> = Mutex::new(Door {
    window: None,
    waiting: Vec::new(),
});

/// Hands it to the window, now or as soon as there is one.
pub fn bring(arrival: Arrival) {
    let mut door = DOOR.lock().unwrap_or_else(PoisonError::into_inner);
    door.waiting.push(arrival);
    if let Some(window) = &door.window {
        window.send(receive);
    }
}
pub(crate) fn open(window: Post) {
    window.send(receive);
    DOOR.lock().unwrap_or_else(PoisonError::into_inner).window = Some(window);
}

fn receive(s: &mut App, tx: &mut Tx) {
    let waiting = std::mem::take(&mut DOOR.lock().unwrap_or_else(PoisonError::into_inner).waiting);
    for arrival in waiting {
        match arrival {
            Arrival::Show => s.visit("win.text_and_files"),
            Arrival::Keyboard => s.visit("win.keyboard"),
            Arrival::Models(tab) => s.go(4, Some(tab)),
            Arrival::Talk => s.visit("win.say"),
            Arrival::Sentences => {
                s.visit("win.say");
                tx.scroll_into_view(area_key("win.sentences"));
            }
            Arrival::Opening => {
                s.visit("win.text_and_files");
                s.busy.insert("open");
                s.opening = Some(Opening::default());
            }
            Arrival::Progress(done) => {
                if let Some(opening) = &s.opening {
                    opening.done.store(done, Ordering::Relaxed);
                }
            }
            Arrival::Text { name, said, aloud } => {
                s.visit("win.text_and_files");
                s.opened(name, Ok(said), aloud);
            }
            Arrival::Problem(problem) => s.opened(String::new(), Err(problem), None),
            Arrival::Changed => {
                s.load();
                s.refresh();
                s.refresh_subtitles();
                if s.on_tab("win.live_talk") {
                    s.refresh_live_talk();
                }
            }
        }
    }
}

impl App {
    /// Puts the text of a file on the first page. An empty problem means nothing was chosen.
    pub(crate) fn opened(
        &mut self,
        name: String,
        said: Result<Transcript, String>,
        aloud: Option<bool>,
    ) {
        self.busy.remove("open");
        self.opening = None;
        match said {
            Ok(said) if said.text.trim().is_empty() => self.fail(t("reader.no_text")),
            Ok(said) => {
                self.text_name = name;
                self.show_transcript(said);
                if aloud.unwrap_or_else(|| self.flag("general.read_on_open")) {
                    crate::pages::speak(self);
                }
            }
            Err(problem) if problem.is_empty() => {}
            Err(problem) => self.fail(problem),
        }
    }
}
