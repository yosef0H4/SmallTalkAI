//! Short messages for the user.
use super::*;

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
            overlay.notify_warning(
                smalltalkai::localization::format(id, &[("seconds", &seconds.to_string())]),
                Duration::from_secs(2),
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
