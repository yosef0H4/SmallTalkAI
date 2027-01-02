//! Why something failed, as the id of a short sentence that people understand.
//! The full error belongs in the log.

fn says(detail: &str, parts: &[&str]) -> bool {
    parts.iter().any(|part| detail.contains(part))
}

/// What is wrong with the computer itself. `detail` is in small letters.
pub fn of_the_computer(detail: &str) -> Option<&'static str> {
    if says(detail, &["gpu_unavailable"]) {
        Some("notice.gpuUnavailable")
    } else if says(
        detail,
        &["out of memory", "failed to allocate", "bad_alloc"],
    ) {
        Some("notice.outOfMemory")
    } else {
        None
    }
}

/// What is wrong with a server. `detail` is in small letters.
pub fn of_a_server(detail: &str) -> Option<&'static str> {
    if says(detail, &["http 401", "http 403"]) {
        Some("notice.serverKey")
    } else if says(detail, &["http 429"]) {
        Some("notice.serverBusy")
    } else if says(
        detail,
        &["connect", "dns", "timed out", "timeout", "sending request"],
    ) {
        Some("notice.serverUnreachable")
    } else {
        None
    }
}

/// Why nothing was read aloud, or no text was taken from the screen. Nothing when the user
/// stopped it, which needs no message.
pub fn of_reading(error: &str) -> Option<&'static str> {
    let detail = error.to_lowercase();
    let says = |parts: &[&str]| says(&detail, parts);
    if let Some(reason) = of_the_computer(&detail) {
        return Some(reason);
    }
    if says(&["canceled", "cancelled", "superseded"]) {
        return None;
    }
    Some(
        if says(&[
            "no selected text",
            "no readable selected text",
            "selected text is missing",
        ]) {
            "reader.nothing_selected"
        } else if says(&["modifiers and retry"]) {
            "notice.retryRelease"
        } else if says(&[
            "lost focus",
            "focused window changed",
            "window was closed",
            "window identity changed",
            "window is minimized",
        ]) {
            "reader.window_changed"
        } else if says(&[
            "selected app did not",
            "copy method in settings",
            "shortcut copy in settings",
            "through accessibility",
            "clipboard changed again",
        ]) {
            "reader.no_copy"
        } else if says(&["no readable text", "returned no text"]) {
            "reader.ocr_empty"
        } else if says(&["too large"]) {
            "reader.too_long"
        } else if says(&["audio output", "sound output"]) {
            "reader.output_gone"
        } else if says(&["ocr", "screenshot", "screen-region", "screen region"]) {
            of_a_server(&detail)
                .filter(|_| says(&["http"]))
                .unwrap_or("reader.ocr_failed")
        } else if says(&["http"]) {
            of_a_server(&detail).unwrap_or("notice.serverFailed")
        } else if says(&["speech worker", "choose a runtime", "has no voice"]) {
            "reader.voice_failed"
        } else {
            "reader.failed"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::of_reading;

    #[test]
    fn the_reason_is_told_and_a_stop_by_the_user_is_not() {
        for (error, reason) in [
            (
                "There is no selected text.",
                Some("reader.nothing_selected"),
            ),
            (
                "The selected window lost focus.",
                Some("reader.window_changed"),
            ),
            (
                "The selected app did not update the clipboard.",
                Some("reader.no_copy"),
            ),
            ("audio output failed: gone", Some("reader.output_gone")),
            ("OCR failed: bad model", Some("reader.ocr_failed")),
            ("OCR failed: HTTP 401", Some("notice.serverKey")),
            (
                "speech worker failed: gpu_unavailable",
                Some("notice.gpuUnavailable"),
            ),
            ("speech worker failed: odd", Some("reader.voice_failed")),
            (
                "speech provider: http://x: connection refused",
                Some("notice.serverUnreachable"),
            ),
            ("something else", Some("reader.failed")),
            ("screen-region capture canceled", None),
            ("reading request was superseded", None),
        ] {
            assert_eq!(of_reading(error), reason, "{error}");
        }
    }
}
