//! What other parts of the app bring into the window: on a phone, a file that was picked or that
//! another app shared, once Android has turned it into text.
use crate::state::{App, Post};
use crate::words::t;
use std::sync::{Mutex, PoisonError};

pub enum Arrival {
    /// The first page, for somebody who wants to see the text.
    Show,
    /// The keyboard's page, from its settings key.
    Keyboard,
    Opening,
    /// `aloud` is `None` when the setting for opened files decides.
    Text {
        name: String,
        text: String,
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
        window.send(|s, _| receive(s));
    }
}
pub(crate) fn open(window: Post) {
    window.send(|s, _| receive(s));
    DOOR.lock().unwrap_or_else(PoisonError::into_inner).window = Some(window);
}

fn receive(s: &mut App) {
    let waiting = std::mem::take(&mut DOOR.lock().unwrap_or_else(PoisonError::into_inner).waiting);
    for arrival in waiting {
        match arrival {
            Arrival::Show => s.go(0, Some(0)),
            Arrival::Keyboard => s.go(0, Some(2)),
            Arrival::Opening => {
                s.go(0, Some(0));
                s.busy.insert("open");
            }
            Arrival::Text { name, text, aloud } => {
                s.go(0, Some(0));
                s.opened(name, Ok(text), aloud);
            }
            Arrival::Problem(problem) => s.opened(String::new(), Err(problem), None),
            Arrival::Changed => {
                s.load();
                s.refresh();
                s.refresh_subtitles();
            }
        }
    }
}

impl App {
    /// Puts the text of a file on the first page. An empty problem means nothing was chosen.
    pub(crate) fn opened(
        &mut self,
        name: String,
        text: Result<String, String>,
        aloud: Option<bool>,
    ) {
        self.busy.remove("open");
        match text {
            Ok(text) if text.trim().is_empty() => self.fail(t("reader.no_text")),
            Ok(text) => {
                self.text_name = name;
                self.write(text);
                if aloud.unwrap_or_else(|| self.flag("general.read_on_open")) {
                    crate::pages::speak(self);
                }
            }
            Err(problem) if problem.is_empty() => {}
            Err(problem) => self.fail(problem),
        }
    }
}
