//! Talks to the background service: dictation, and the captions of the live subtitles.
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, TryRecvError};
use smalltalkai::common::service_client::ServiceClient;
use smalltalkai::common::shell_protocol::{NoticeLevel, ServiceEvent, ShellCommand, ShellResponse};
use smalltalkai::common::text_transform::transform_transcript;
use smalltalkai::config::AppConfig;
use smalltalkai::localization::tr;
use smalltalkai::subtitles::live::Caption;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Say {
    /// Writes what was said last once more.
    Repeat,
    Start,
    Stop,
    Cancel,
}
/// What the service told.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// The moving bars while listening.
    Waveform(String),
    Writing,
    Text(String),
    /// Dictation ended, perhaps with something to tell the user.
    Ended(String),
    /// Something else did not work.
    Problem(String),
    /// Whether the subtitles are on, what they show, and the user's own words in live talking.
    Caption(bool, Caption, Caption),
    /// The settings file was saved.
    Settings,
}

fn connect() -> Result<ServiceClient> {
    ServiceClient::connect(
        &AppConfig::service_state_path(),
        // Only set by scripts/vr-test.py, which brings its own service.
        std::env::var("SMALLTALKAI_TEST_TOKEN").ok(),
        Duration::from_secs(35),
    )
    .with_context(|| tr("vr.not_running"))
}
fn checked(response: ShellResponse) -> Result<ShellResponse> {
    anyhow::ensure!(response.ok, "{}", response.message);
    Ok(response)
}

/// Shows an error in the tooltip on the desktop.
pub fn tell_desktop(text: String) {
    let level = NoticeLevel::Error;
    let told = connect().and_then(|mut service| {
        checked(service.request(ShellCommand::ShowNotice { level, text })?)
    });
    if let Err(error) = told {
        tracing::warn!(%error, "the desktop could not be told");
    }
}

/// Turns subtitles on or off.
pub fn toggle_subtitles(tell: Sender<Heard>) {
    std::thread::spawn(move || {
        let answer = connect().and_then(|mut service| {
            checked(service.request(ShellCommand::Subtitles { on: None })?)
        });
        if let Err(error) = answer {
            tracing::warn!(%error, "subtitles were not changed");
            let _ = tell.send(Heard::Problem(error.to_string()));
        }
    });
}

/// How a dictation ended, or that it goes on.
fn outcome(event: &ServiceEvent, session: u64) -> Option<Result<String, String>> {
    let ours = event.session_id == Some(session);
    let is = |name: &str, value: &str| event.values.get(name).is_some_and(|v| v == value);
    if ours && event.kind == "transcript" {
        return Some(Ok(event.text.clone()));
    }
    // A cancel is for everything, so it names no session.
    let cancelled = event.session_id.is_none() && is("message_id", "notice.cancelled");
    if cancelled || is("message_id", "notice.superseded") && ours {
        return Some(Err(String::new()));
    }
    (ours && is("terminal", "true")).then(|| Err(event.text.clone()))
}

/// Without a model the service records nothing, and says so only on the desktop.
fn ensure_listening(started: &ShellResponse) -> Result<()> {
    let skipped = started
        .values
        .get("recording")
        .is_some_and(|it| it == "skipped");
    anyhow::ensure!(!skipped, tr("error.noModel"));
    Ok(())
}

struct Dictation {
    service: ServiceClient,
    session: u64,
    after: u64,
}
impl Dictation {
    fn start() -> Result<Self> {
        let mut service = connect()?;
        let events = service.request(ShellCommand::PollEvents {
            after_seq: u64::MAX,
            wait_ms: 0,
        })?;
        let after = events
            .values
            .get("latest_seq")
            .and_then(|seq| seq.parse().ok())
            .unwrap_or(0);
        // The other shells count up from 1, and leave what they did not start alone.
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as u64);
        let session = 1 << 50 | clock;
        let started = checked(service.request(ShellCommand::StartRecording {
            session_id: session,
            target_window: None,
            preview_language: None,
        })?)?;
        ensure_listening(&started)?;
        Ok(Self {
            service,
            session,
            after,
        })
    }
    fn news(&mut self, wait: Duration) -> Result<Option<Result<String, String>>> {
        let response = self.service.request(ShellCommand::PollEvents {
            after_seq: self.after,
            wait_ms: wait.as_millis() as u64,
        })?;
        for event in &response.events {
            self.after = self.after.max(event.seq);
            if let Some(end) = outcome(event, self.session) {
                return Ok(Some(end));
            }
        }
        Ok(None)
    }
    /// Until it ends. `Err` holds what to tell the user, which may be nothing.
    fn run(&mut self, say: &Receiver<Say>, tell: &Sender<Heard>) -> Result<Result<String, String>> {
        let mut listening = true;
        loop {
            match say.try_recv() {
                Ok(Say::Stop) if listening => {
                    listening = false;
                    let session_id = self.session;
                    checked(
                        self.service
                            .request(ShellCommand::StopRecording { session_id })?,
                    )?;
                    let _ = tell.send(Heard::Writing);
                }
                Ok(Say::Cancel) | Err(TryRecvError::Disconnected) => {
                    self.service.request(ShellCommand::Cancel)?;
                    return Ok(Err(String::new()));
                }
                _ => {}
            }
            // The service answers sooner when something happens.
            let wait = Duration::from_millis(if listening { 60 } else { 150 });
            if let Some(end) = self.news(wait)? {
                return Ok(end);
            }
            if listening {
                let session_id = self.session;
                let bars = self
                    .service
                    .request(ShellCommand::RecordingPreviewWaveform { session_id })?;
                if let Some(bars) = bars.values.get("waveform") {
                    let _ = tell.send(Heard::Waveform(bars.clone()));
                }
            }
        }
    }
    fn deliver(&mut self, text: &str) -> Result<String> {
        let output = AppConfig::load()?.output;
        let text = transform_transcript(
            text,
            output.remove_punctuation,
            output.lowercase,
            output.capitalize_i,
        );
        let session_id = self.session;
        self.service.request(ShellCommand::RememberDelivery {
            session_id,
            text: text.clone(),
        })?;
        self.service
            .request(ShellCommand::DeliveryComplete { session_id })?;
        Ok(text)
    }
}

/// What was said last, here or at the desk. The service remembers it for all of them.
fn last() -> Result<Option<String>> {
    let mut answer = checked(connect()?.request(ShellCommand::LastDelivery)?)?;
    Ok(answer.values.remove("text"))
}

/// Dictates whenever it is told to, on its own thread.
pub fn dictation(tell: Sender<Heard>) -> Sender<Say> {
    let (orders, say) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        while let Ok(order) = say.recv() {
            if order == Say::Repeat {
                match last() {
                    Ok(Some(text)) => _ = tell.send(Heard::Text(text)),
                    Ok(None) => _ = tell.send(Heard::Ended(tr("vr.nothing_said"))),
                    Err(error) => _ = tell.send(Heard::Ended(format!("{error}"))),
                }
            }
            if order != Say::Start {
                continue;
            }
            let end = Dictation::start().and_then(|mut dictation| {
                Ok(match dictation.run(&say, &tell)? {
                    Ok(text) => Ok(dictation.deliver(&text)?),
                    Err(note) => Err(note),
                })
            });
            let news = match end {
                Ok(Ok(text)) => {
                    let _ = tell.send(Heard::Text(text));
                    Heard::Ended(String::new())
                }
                Ok(Err(note)) => Heard::Ended(note),
                Err(error) => Heard::Ended(format!("{error}")),
            };
            if tell.send(news).is_err() {
                return;
            }
        }
    });
    orders
}

/// Follows the subtitles as long as somebody listens. The service answers when they change.
pub fn captions(tell: Sender<Heard>) {
    std::thread::spawn(move || {
        let mut service = None;
        let mut after = 0;
        loop {
            let started = Instant::now();
            let answer = match &mut service {
                Some(service) => ServiceClient::request(
                    service,
                    ShellCommand::Captions {
                        after,
                        wait_ms: 20_000,
                    },
                ),
                None => connect().and_then(|mut new| {
                    let answer = new.request(ShellCommand::Captions {
                        after: 0,
                        wait_ms: 0,
                    });
                    service = Some(new);
                    answer
                }),
            };
            let told = match answer {
                Ok(response) => {
                    let value = |name: &str| response.values.get(name).cloned().unwrap_or_default();
                    after = value("count").parse().unwrap_or(0);
                    let caption = |settled, unsure| Caption {
                        settled: value(settled),
                        unsure: value(unsure),
                    };
                    tell.send(Heard::Caption(
                        value("on") == "true",
                        caption("settled", "unsure"),
                        caption("own_settled", "own_unsure"),
                    ))
                }
                Err(_) => {
                    // The app was closed or is starting again.
                    service = None;
                    let told = tell.send(Heard::Caption(
                        false,
                        Caption::default(),
                        Caption::default(),
                    ));
                    std::thread::sleep(Duration::from_secs(3).saturating_sub(started.elapsed()));
                    told
                }
            };
            if told.is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, session: Option<u64>, values: &[(&str, &str)]) -> ServiceEvent {
        let mut event = ServiceEvent::simple(kind);
        event.session_id = session;
        event.text = "text".into();
        for (name, value) in values {
            event.values.insert((*name).into(), (*value).into());
        }
        event
    }

    #[test]
    fn a_recording_that_was_skipped_is_not_listening() {
        let mut answer = ShellResponse::ok("");
        assert!(ensure_listening(&answer).is_ok());
        answer.values.insert("recording".into(), "skipped".into());
        let told = ensure_listening(&answer).unwrap_err().to_string();
        assert_eq!(told, tr("error.noModel"));
    }

    #[test]
    fn only_our_own_dictation_ends_ours_except_for_cancelling_all() {
        let ours = Some(7);
        assert_eq!(
            outcome(&event("transcript", ours, &[]), 7),
            Some(Ok("text".into()))
        );
        assert_eq!(outcome(&event("transcript", Some(8), &[]), 7), None);
        assert_eq!(outcome(&event("notice", ours, &[]), 7), None);
        assert_eq!(
            outcome(&event("notice", ours, &[("terminal", "true")]), 7),
            Some(Err("text".into()))
        );
        let cancel = [("message_id", "notice.cancelled")];
        assert_eq!(
            outcome(&event("notice", None, &cancel), 7),
            Some(Err(String::new()))
        );
    }
}
