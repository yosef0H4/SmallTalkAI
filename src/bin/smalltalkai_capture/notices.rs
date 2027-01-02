//! Short messages for the user.
use super::*;
use reader_core::trouble;
use smalltalkai::config::VrConfig;

pub(crate) fn cleanup_failure_notice(error: &str, timeout_ms: u64) -> String {
    smalltalkai::localization::format(
        smalltalkai::cleanup::failure_id(error),
        &[("seconds", &timeout_ms_seconds(timeout_ms))],
    )
}

pub(crate) fn timeout_ms_seconds(timeout_ms: u64) -> String {
    timeout_ms.div_ceil(1_000).to_string()
}

pub(crate) fn speech_lifecycle_notice(state: &str, language: &str) -> String {
    let locale = smalltalkai::localization::current();
    let primary = language.split(['-', '_']).next().unwrap_or("");
    let language_key = format!("reader.language.{primary}");
    let label = if smalltalkai::localization::contains(&language_key) {
        smalltalkai::localization::translate(locale, &language_key, &[])
    } else {
        // One model for every language.
        let id = match state {
            "loading" => "notice.modelLoading",
            "warming" => "notice.modelWarming",
            "ready" => "notice.modelReady",
            _ => "notice.modelUnloaded",
        };
        return smalltalkai::localization::translate(locale, id, &[]);
    };
    smalltalkai::localization::translate(
        locale,
        &format!("notice.speech.{state}"),
        &[("language", &label)],
    )
}

pub(crate) fn truncate_notice(text: &str, limit: usize) -> String {
    let mut value = text.chars().take(limit).collect::<String>();
    if text.chars().count() > limit {
        value.push('…');
    }
    value
}

/// Why a dictation gave no text, in words people know.
pub(crate) fn dictation_failure_id(error: &str) -> &'static str {
    let detail = error.to_ascii_lowercase();
    if let Some(reason) = trouble::of_the_computer(&detail) {
        return reason;
    }
    // With a server and a local model, the one that was tried last decides.
    if !detail.contains("remote stt") || detail.contains("local stt fallback failed") {
        return "notice.engineFailed";
    }
    trouble::of_a_server(&detail).unwrap_or("notice.serverFailed")
}

/// A refusal whose reason is in the tooltip already.
pub(crate) fn told_error(error: String) -> ShellResponse {
    let mut response = ShellResponse::error(error);
    response.values.insert("told".into(), "true".into());
    response
}

/// Why a dictation did not start. The answer says that the user knows, so that the shell, which
/// tells what the service cannot, stays quiet.
pub(crate) fn tell_refusal(told: bool, overlay: &OverlayHandle, response: &mut ShellResponse) {
    if response.ok {
        return;
    }
    if !told {
        tracing::error!(error = %response.message, "recording refused");
        let reason = if response.values.contains_key("message_id") {
            response.message.clone()
        } else {
            tr("notice.recordingRejected")
        };
        overlay.notify_error(reason, Duration::from_secs(6));
    }
    response.values.insert("told".into(), "true".into());
}

/// Starts the VR program when the settings want it, and tells when that does not work.
pub(crate) fn follow_vr(old: Option<&VrConfig>, new: &VrConfig, overlay: &OverlayHandle) {
    if let Err(error) = smalltalkai::vr::follow(old, new) {
        tracing::warn!("the VR program did not start: {error:#}");
        overlay.notify_error(tr("vr.stopped"), Duration::from_secs(6));
    }
}

/// The models that are in memory now, for the green dot in the tooltip and on the tray icon.
#[derive(Default)]
pub(crate) struct ModelsInMemory {
    /// The tray of Linux watches this file, so nobody has to ask again and again.
    file: Option<PathBuf>,
    /// Dictation, subtitles and live talking each have a program of their own.
    workers: usize,
    reader: bool,
}
impl ModelsInMemory {
    pub(crate) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            ..Default::default()
        }
    }
    pub(crate) fn any(&self) -> bool {
        self.workers > 0 || self.reader
    }
    pub(crate) fn worker(
        &mut self,
        loaded: bool,
        overlay: &OverlayHandle,
        events: &mut EventBuffer,
    ) {
        self.change(overlay, events, |now| {
            now.workers = if loaded {
                now.workers + 1
            } else {
                now.workers.saturating_sub(1)
            };
        });
    }
    pub(crate) fn reader(
        &mut self,
        loaded: bool,
        overlay: &OverlayHandle,
        events: &mut EventBuffer,
    ) {
        self.change(overlay, events, |now| now.reader = loaded);
    }
    fn change(
        &mut self,
        overlay: &OverlayHandle,
        events: &mut EventBuffer,
        change: impl FnOnce(&mut Self),
    ) {
        let before = self.any();
        change(self);
        if self.any() != before {
            overlay.set_model_loaded(self.any());
            if let Some(file) = &self.file {
                if let Err(error) = std::fs::write(file, self.any().to_string()) {
                    tracing::warn!(%error, "the tray does not learn about the model");
                }
            }
            let mut event = ServiceEvent::simple("model_memory");
            event.values.insert("loaded".into(), self.any().to_string());
            events.push(event);
        }
    }
}

/// Last seconds before the watchdog ends a stuck worker, so the person sees what is about to
/// happen. The overlay line refreshes each second and expires by itself.
pub(crate) fn show_watchdog_countdown(
    watchdog: &Watchdog,
    overlay: &OverlayHandle,
    shown: &mut Option<u64>,
) {
    let countdown = watchdog
        .snapshot()
        .and_then(|snapshot| Some((snapshot.phase, snapshot.countdown_seconds()?)));
    match countdown {
        Some((phase, seconds)) if *shown != Some(seconds) => {
            let id = match phase {
                WatchdogPhase::Loading => "notice.modelStuckCountdown",
                WatchdogPhase::Transcribing => "notice.workerStuckCountdown",
            };
            // No warning: it must not outlast a worker that answers after all.
            overlay.notify_info(
                smalltalkai::localization::format(id, &[("seconds", &seconds.to_string())]),
                Some(Duration::from_secs(2)),
            );
            *shown = Some(seconds);
        }
        None => *shown = None,
        Some(_) => {}
    }
}

/// Tells the person that a worker stopped answering and was closed, and why.
pub(crate) fn stuck_notice(
    overlay: &OverlayHandle,
    stuck: StuckError,
    session_id: Option<u64>,
) -> ServiceEvent {
    let id = match stuck.phase {
        WatchdogPhase::Loading => "notice.modelStuckStopped",
        WatchdogPhase::Transcribing => "notice.workerStuckStopped",
    };
    let seconds = stuck.seconds.to_string();
    let args = [("seconds", seconds.as_str())];
    let text = smalltalkai::localization::format(id, &args);
    overlay.notify_error(&text, Duration::from_secs(8));
    let mut event = notice_event(NoticeLevel::Error, &text);
    event.session_id = session_id;
    event
        .values
        .extend(smalltalkai::localization::message_values(id, &args));
    if session_id.is_some() {
        event.values.insert("terminal".into(), "true".into());
    }
    event
}

pub(crate) fn notice_event_for_session(
    level: NoticeLevel,
    text: &str,
    session_id: u64,
) -> ServiceEvent {
    let mut event = notice_event(level, text);
    event.session_id = Some(session_id);
    event
}

pub(crate) fn terminal_notice_event_for_session(
    level: NoticeLevel,
    text: &str,
    session_id: u64,
) -> ServiceEvent {
    let mut event = notice_event_for_session(level, text, session_id);
    event.values.insert("terminal".into(), "true".into());
    event
}

pub(crate) fn skipped_recording_response() -> ShellResponse {
    let mut response = message_response(true, "capture.skipped");
    response.values.insert("recording".into(), "skipped".into());
    response
}
