//! Shows in the app's one tooltip what is read aloud, for as long as there is something to show.
use super::overlay::{OverlayHandle, Reading};
use crate::common::dictation_waveform::{rms_dbfs, smoothed_level};
use crate::reader;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Asking goes on this long after the last thing to show, so the next one appears at once.
const LINGER: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Follower {
    None,
    Running,
    /// Asked for again since it started, so it may not stop yet.
    Wanted,
}
static FOLLOWER: Mutex<Follower> = Mutex::new(Follower::None);

/// Answers that may fail one after the other before the Reader counts as gone.
const MISSED: u8 = 3;

/// The Reader asks for this when it has something to show. Nothing runs before or after.
/// `in_memory` learns whether one of its models is loaded.
pub fn show(overlay: &OverlayHandle, in_memory: impl Fn(bool) + Send + Clone + 'static) {
    let mut follower = FOLLOWER.lock().unwrap_or_else(PoisonError::into_inner);
    if *follower != Follower::None {
        *follower = Follower::Wanted;
        return;
    }
    let overlay = overlay.clone();
    let started = std::thread::Builder::new()
        .name("reading-tooltip".into())
        .spawn(move || follow(&overlay, in_memory));
    match started {
        Ok(_) => *follower = Follower::Running,
        Err(error) => tracing::warn!(%error, "could not show what is read aloud"),
    }
}

/// Whether the thread may end. A request that came meanwhile keeps it.
fn may_stop() -> bool {
    let mut follower = FOLLOWER.lock().unwrap_or_else(PoisonError::into_inner);
    let stop = *follower != Follower::Wanted;
    *follower = if stop {
        Follower::None
    } else {
        Follower::Running
    };
    stop
}

/// A Reader that crashes cannot say that its models are gone.
fn watch(reader: u32, in_memory: impl Fn(bool) + Send + 'static) {
    static WATCHED: AtomicU32 = AtomicU32::new(0);
    if WATCHED.swap(reader, Ordering::AcqRel) == reader {
        return;
    }
    let watching = std::thread::Builder::new()
        .name("reader-end".into())
        .stack_size(64 * 1024)
        .spawn(move || match super::process::wait_for_end(reader) {
            // Another Reader may have started since, and speaks for itself.
            Ok(()) if WATCHED.load(Ordering::Acquire) == reader => in_memory(false),
            Ok(()) => {}
            Err(error) => tracing::warn!(%error, "the end of the Reader goes unnoticed"),
        });
    if let Err(error) = watching {
        tracing::warn!(%error, "the end of the Reader goes unnoticed");
    }
}

fn follow(overlay: &OverlayHandle, in_memory: impl Fn(bool) + Send + Clone + 'static) {
    let mut last = Instant::now();
    let mut shown: Option<Reading> = None;
    let mut loaded = None;
    let mut missed = 0;
    loop {
        // With the last question the Reader learns that it must ask for the tooltip again.
        let stopping = last.elapsed() > LINGER;
        let status = reader::tooltip_status(!stopping);
        let gone = status.is_none();
        if gone && shown.is_some() {
            missed += 1;
            if missed < MISSED {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            // It ended in the middle of something.
            tracing::error!("the Reader does not answer any more");
            overlay.notify_error(
                crate::localization::tr("reader.failed"),
                Duration::from_secs(6),
            );
        }
        missed = 0;
        let models = status
            .as_ref()
            .is_some_and(|status| status["models_loaded"] == true);
        if loaded.replace(models) != Some(models) {
            in_memory(models);
            let process = status
                .as_ref()
                .and_then(|status| status["process"].as_u64());
            if let (true, Some(process)) = (models, process) {
                watch(process as u32, in_memory.clone());
            }
        }
        let (reading, active) =
            status.map_or((None, false), |status| now_shown(&status, shown.as_ref()));
        if active {
            last = Instant::now();
        } else if (stopping || gone) && may_stop() {
            break;
        } else if stopping {
            last = Instant::now();
        }
        let speaking = reading.as_ref().is_some_and(|one| one.level.is_some());
        if reading != shown {
            overlay.set_reading(reading.clone());
            shown = reading;
        }
        std::thread::sleep(Duration::from_millis(if speaking { 40 } else { 150 }));
    }
    overlay.set_reading(None);
}

fn now_shown(status: &serde_json::Value, before: Option<&Reading>) -> (Option<Reading>, bool) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let (text, active) = reader::hud_text(status, crate::localization::current(), now_ms);
    // The bars of the voice, like those of the microphone in dictation.
    let level = reader::voice_loudness(status).map(|rms| {
        let before = before.and_then(|reading| reading.level);
        smoothed_level(rms_dbfs(rms), before.unwrap_or_default())
    });
    let reading = Reading {
        text,
        level,
        // Also when it was paused before its first sound.
        paused: level.is_none()
            && (status["state"] == "paused" || status["activity"]["phase"] == "paused"),
        reminders: reader::shortcut_hints_enabled(status, true),
    };
    let empty = reading.text.is_empty() && level.is_none();
    ((!empty).then_some(reading), active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_paused_reading_is_known_as_paused_even_before_its_first_sound() {
        let paused = |status| now_shown(&status, None).0.is_some_and(|one| one.paused);
        let activity = json!({"phase": "paused", "message_id": "reader.phase.paused"});
        assert!(paused(json!({"state": "paused", "chunk_text": "words"})));
        assert!(paused(json!({"state": "idle", "activity": activity})));
        assert!(!paused(json!({"state": "reading", "chunk_text": "words"})));
        assert_eq!(now_shown(&json!({"state": "idle"}), None), (None, false));
    }
}
