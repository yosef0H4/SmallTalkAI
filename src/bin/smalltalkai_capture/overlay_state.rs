//! What the small window shows next.
use super::*;

pub(crate) fn restore_overlay_after_success(
    overlay: &OverlayHandle,
    active_recording: bool,
    has_pending_transcript: bool,
    delivery_mode: smalltalkai::config::TextDeliveryMode,
) {
    if active_recording {
        overlay.set_primary(OverlayPrimary::Recording);
    } else if has_pending_transcript {
        overlay.set_primary(
            if delivery_mode == smalltalkai::config::TextDeliveryMode::Type {
                OverlayPrimary::Typing
            } else {
                OverlayPrimary::Pasting
            },
        );
    } else {
        overlay.hide();
    }
}

pub(crate) fn overlay_primary_for_work(
    active_recording: bool,
    has_pending_transcript: bool,
) -> OverlayPrimary {
    if active_recording {
        OverlayPrimary::Recording
    } else if has_pending_transcript {
        OverlayPrimary::Transcribing
    } else {
        OverlayPrimary::Hidden
    }
}

pub(crate) fn begin_delivery_session(
    session_id: u64,
    delivering: &mut HashSet<u64>,
    busy: bool,
) -> bool {
    if busy || delivering.iter().any(|current| *current > session_id) {
        return false;
    }
    delivering.clear();
    delivering.insert(session_id);
    true
}

pub(crate) fn restore_overlay_work_state(
    overlay: &OverlayHandle,
    active_recording: bool,
    has_pending_transcript: bool,
) {
    overlay.set_primary(overlay_primary_for_work(
        active_recording,
        has_pending_transcript,
    ));
}

pub(crate) fn push_transcript_event(events: &mut EventBuffer, session_id: u64, text: String) {
    let mut event = ServiceEvent::simple("transcript");
    event.session_id = Some(session_id);
    event.text = text;
    tracing::info!(target: "smalltalkai_privacy",
        session_id,
        transcript_chars = event.text.chars().count(),
        "transcript ready"
    );
    events.push(event);
}
