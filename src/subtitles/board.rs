//! The caption being shown now, for programs that show it somewhere else, such as in a headset.
use super::live::Caption;
use crate::common::shell_protocol::ShellResponse;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// The longest a program may wait for the next caption.
const LONGEST: Duration = Duration::from_secs(20);

#[derive(Default)]
struct State {
    /// Grows with each change.
    count: u64,
    on: bool,
    caption: Caption,
}
pub struct CaptionBoard {
    state: Mutex<State>,
    changed: Condvar,
}
/// One for the service, as there is one set of subtitles.
pub static CAPTIONS: CaptionBoard = CaptionBoard::new();

impl CaptionBoard {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                count: 1,
                on: false,
                caption: Caption {
                    settled: String::new(),
                    unsure: String::new(),
                },
            }),
            changed: Condvar::new(),
        }
    }
    fn change(&self, on: bool, caption: Caption) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if (state.on, &state.caption) == (on, &caption) {
            return;
        }
        state.count += 1;
        (state.on, state.caption) = (on, caption);
        self.changed.notify_all();
    }
    pub(super) fn show(&self, caption: Caption) {
        self.change(true, caption);
    }
    pub(super) fn off(&self) {
        self.change(false, Caption::default());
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
        for (name, value) in [
            ("count", state.count.to_string()),
            ("on", state.on.to_string()),
            ("settled", state.caption.settled.clone()),
            ("unsure", state.caption.unsure.clone()),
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
            board.show(Caption {
                settled: "hello ".into(),
                unsure: "there".into(),
            });
            let answer = waiting.join().unwrap();
            assert!(started.elapsed() < Duration::from_secs(5));
            assert_eq!(answer.values["settled"], "hello ");
            assert_eq!(answer.values["unsure"], "there");
        });
        // The same caption again is no news.
        let seen = board.wait(0, Duration::ZERO).values["count"].clone();
        board.show(Caption {
            settled: "hello ".into(),
            unsure: "there".into(),
        });
        assert_eq!(board.wait(0, Duration::ZERO).values["count"], seen);
        board.off();
        assert_eq!(board.wait(0, Duration::ZERO).values["settled"], "");
    }
}
