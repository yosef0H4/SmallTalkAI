//! The caption being shown now, for programs that show it somewhere else, such as in a headset.
use super::live::Caption;
use super::Words;
use crate::common::shell_protocol::ShellResponse;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// The longest a program may wait for the next caption.
const LONGEST: Duration = Duration::from_secs(20);

#[derive(Default)]
struct State {
    /// Grows with each change.
    count: u64,
    /// None while they are off.
    others: Option<Caption>,
    /// What the user said, while live talking is on.
    own: Option<Caption>,
}
pub struct CaptionBoard {
    state: Mutex<State>,
    changed: Condvar,
}
/// One for the service, with the subtitles and the words of live talking.
pub static CAPTIONS: CaptionBoard = CaptionBoard::new();

impl CaptionBoard {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                count: 1,
                others: None,
                own: None,
            }),
            changed: Condvar::new(),
        }
    }
    fn change(&self, words: Words, caption: Option<&Caption>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let State { count, others, own } = &mut *state;
        let there = match words {
            Words::Others => others,
            Words::Own => own,
        };
        if there.as_ref() == caption {
            return;
        }
        *count += 1;
        *there = caption.cloned();
        self.changed.notify_all();
    }
    pub(super) fn show(&self, words: Words, caption: &Caption) {
        self.change(words, Some(caption));
    }
    pub(super) fn off(&self, words: Words) {
        self.change(words, None);
    }
    /// Answers at once when there is something newer than `after`, or else when it comes.
    pub fn wait(&self, after: u64, longest: Duration) -> ShellResponse {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = self
            .changed
            // A different number, not a larger one: the service may have started again.
            .wait_timeout_while(state, longest.min(LONGEST), |state| state.count == after)
            .unwrap_or_else(|e| e.into_inner());
        let mut response = ShellResponse::ok("captions");
        let (others, own) = (state.others.clone(), state.own.clone());
        let (on, others) = (others.is_some(), others.unwrap_or_default());
        let own = own.unwrap_or_default();
        for (name, value) in [
            ("count", state.count.to_string()),
            ("on", on.to_string()),
            ("settled", others.settled),
            ("unsure", others.unsure),
            ("own_settled", own.settled),
            ("own_unsure", own.unsure),
        ] {
            response.values.insert(name.into(), value);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_program_gets_the_next_caption_at_once() {
        let board = CaptionBoard::new();
        let first = board.wait(0, Duration::ZERO);
        assert_eq!(first.values["on"], "false");
        let seen = first.values["count"].parse().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| board.wait(seen, Duration::from_secs(10)));
            std::thread::sleep(Duration::from_millis(20));
            let started = std::time::Instant::now();
            board.show(
                Words::Others,
                &Caption {
                    settled: "hello ".into(),
                    unsure: "there".into(),
                },
            );
            let answer = waiting.join().unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
            assert_eq!(answer.values["settled"], "hello ");
            assert_eq!(answer.values["unsure"], "there");
        });
        // The same caption again is no news.
        let seen = board.wait(0, Duration::ZERO).values["count"].clone();
        board.show(
            Words::Others,
            &Caption {
                settled: "hello ".into(),
                unsure: "there".into(),
            },
        );
        assert_eq!(board.wait(0, Duration::ZERO).values["count"], seen);
        let own = Caption {
            settled: "me".into(),
            unsure: String::new(),
        };
        board.show(Words::Own, &own);
        let both = board.wait(0, Duration::ZERO).values;
        assert_eq!((&*both["settled"], &*both["own_settled"]), ("hello ", "me"));
        board.off(Words::Others);
        let one = board.wait(0, Duration::ZERO).values;
        assert_eq!((&*one["settled"], &*one["own_settled"]), ("", "me"));
        assert_eq!(one["on"], "false");
    }
}
