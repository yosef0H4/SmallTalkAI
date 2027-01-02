//! Gets the finished text into the program in front.
use super::*;

#[derive(Debug)]
pub(crate) struct PendingTranscript {
    pub(crate) session_id: u64,
    pub(crate) after: u64,
    pub(crate) initial: TranscriptOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TranscriptOutcome {
    Pending,
    Transcript(String),
    Terminal,
}

pub(crate) fn request_stop_recording(session_id: u64) -> Result<PendingTranscript> {
    let after = read_seq()?;
    let result = service_request(
        ShellCommand::StopRecording { session_id },
        Duration::from_secs(35),
    )?;
    write_session(&SessionState {
        recording: false,
        session_id,
        updated_at: now_secs(),
    })?;
    let after = after.max(max_event_seq(&result.events));
    let initial = transcript_outcome(&result.events, session_id);
    write_seq(after)?;
    Ok(PendingTranscript {
        session_id,
        after,
        initial,
    })
}

pub(crate) fn finish_stop_recording(
    pending: PendingTranscript,
    timeout_s: f64,
    shift_insert: bool,
) -> Result<()> {
    let outcome = match pending.initial {
        TranscriptOutcome::Pending => {
            wait_for_transcript(pending.session_id, pending.after, timeout_s)?
        }
        outcome => outcome,
    };
    let TranscriptOutcome::Transcript(transcript) = outcome else {
        println!(
            "[{APP}] no transcript produced for session={}",
            pending.session_id
        );
        return Ok(());
    };
    if !delivery_session_is_current(&read_session()?, pending.session_id) {
        signal_delivery_complete(pending.session_id)?;
        println!(
            "[{APP}] discarded superseded transcript session={}",
            pending.session_id
        );
        return Ok(());
    }
    let delivery = (|| -> Result<(&'static str, usize)> {
        let text = transform_text(&transcript)?;
        if !delivery_session_is_current(&read_session()?, pending.session_id) {
            bail!("dictation was superseded before delivery");
        }
        remember_delivery(pending.session_id, &text)?;
        let action = deliver_text(&text, shift_insert, pending.session_id)?;
        Ok((action, text.chars().count()))
    })();
    let completion = signal_delivery_complete(pending.session_id);
    let (action, chars) = delivery?;
    completion?;
    println!("[{APP}] {action} transcript chars={chars}");
    Ok(())
}

pub(crate) fn delivery_session_is_current(state: &SessionState, session_id: u64) -> bool {
    !state.recording && state.session_id == session_id
}

pub(crate) fn signal_delivery_complete(session_id: u64) -> Result<()> {
    service_request(ShellCommand::DeliveryComplete { session_id }, QUICK)?;
    Ok(())
}

use smalltalkai::common::service_client::Told;

/// Asks the capture service directly. Refusals are returned as errors.
pub(crate) fn service_request(command: ShellCommand, timeout: Duration) -> Result<ShellResponse> {
    let response = smalltalkai::common::service_client::request(&state_file(), command, timeout)?;
    if response.values.contains_key("told") && !response.ok {
        return Err(Told(response.message).into());
    }
    anyhow::ensure!(response.ok, "{}", response.message);
    Ok(response)
}

pub(crate) fn remember_delivery(session_id: u64, text: &str) -> Result<()> {
    if !text.is_empty() && text.len() <= 1024 * 1024 {
        service_request(
            ShellCommand::RememberDelivery {
                session_id,
                text: text.to_owned(),
            },
            QUICK,
        )?;
    }
    Ok(())
}

pub(crate) fn retry_delivery() -> Result<()> {
    retry_delivery_with_release(None)
}

pub(crate) fn retry_delivery_with_release(
    released: Option<std::sync::mpsc::Receiver<()>>,
) -> Result<()> {
    retry_delivery_inner(released)
}

/// Says in a few words that something did not work, unless the user knows or wanted it so.
/// `reason` is for what only the log can explain.
pub(crate) fn tell_failure(what: &str, reason: &str, error: &anyhow::Error) {
    let detail = format!("{error:#}");
    eprintln!("[{APP}] {what} failed: {detail}");
    if let Some(id) = failure_notice(reason, error) {
        shell_notice(id, true);
    }
}

pub(crate) fn failure_notice<'a>(reason: &'a str, error: &anyhow::Error) -> Option<&'a str> {
    let detail = format!("{error:#}");
    let says = |parts: &[&str]| parts.iter().any(|part| detail.contains(part));
    if Told::is(error) || says(&["superseded", "canceled", "cancelled"]) {
        None
    } else if says(&["capture service is not reachable"]) {
        Some("notice.audioNotReady")
    } else if says(&["release the"]) {
        Some("notice.retryRelease")
    } else {
        Some(reason)
    }
}

pub(crate) fn shell_notice(id: &str, warning: bool) {
    #[cfg(target_os = "linux")]
    let text = smalltalkai::localization::translate(saved_ui_locale(), id, &[]);
    #[cfg(not(target_os = "linux"))]
    let text = tr(id);
    let shown = service_request(
        ShellCommand::ShowNotice {
            level: if warning {
                NoticeLevel::Warning
            } else {
                NoticeLevel::Info
            },
            text: text.clone(),
        },
        QUICK,
    );
    // The tooltip belongs to the service. Without it the desktop shows the message.
    if shown.is_err() && warning && cfg!(target_os = "linux") {
        let _ = ProcessCommand::new("notify-send")
            .args([
                "--app-name=SmallTalkAI",
                "--icon=smalltalkai",
                "SmallTalkAI",
            ])
            .arg(text)
            .status();
    }
}

pub(crate) fn retry_delivery_inner(released: Option<std::sync::mpsc::Receiver<()>>) -> Result<()> {
    let action = DICTATION_ACTION_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !AppConfig::load()?.general.enabled {
        shell_notice("notice.retryDisabled", true);
        return Ok(());
    }
    let response = service_request(ShellCommand::LastDelivery, QUICK);
    let dictation_at = response
        .as_ref()
        .ok()
        .and_then(|response| response.values.get("remembered_at_ms"))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if smalltalkai::reader::repeat_if_newer(dictation_at)? {
        println!("[{APP}] repeated last reading action");
        return Ok(());
    }
    // Without an answer nobody knows whether there is something to repeat.
    let response = response?;
    let Some(text) = response.values.get("text").filter(|text| !text.is_empty()) else {
        shell_notice("notice.retryEmpty", true);
        return Ok(());
    };
    invalidate_delivery_session()?;
    service_request(ShellCommand::Cancel, QUICK)?;
    let session_id = read_session()?.session_id;
    service_request(ShellCommand::BeginDelivery { session_id }, QUICK)?;
    drop(action);
    let result = (|| {
        if let Some(released) = released {
            loop {
                anyhow::ensure!(
                    read_session()
                        .is_ok_and(|state| delivery_session_is_current(&state, session_id)),
                    "retry superseded while waiting for release"
                );
                match released.recv_timeout(Duration::from_millis(50)) {
                    Ok(()) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        #[cfg(target_os = "linux")]
        wait_retry_modifiers()?;
        // The cached text is already transformed. Never add another trailing space.
        deliver_text(text, false, session_id)
    })();
    // Complete on failure too; a failed retry must not leave a permanent overlay.
    let _ = service_request(ShellCommand::DeliveryComplete { session_id }, QUICK);
    let outcome = result?;
    shell_notice(retry_outcome_notice(outcome), outcome == "copied");
    println!("[{APP}] retry: {outcome}");
    Ok(())
}

pub(crate) fn retry_outcome_notice(outcome: &str) -> &'static str {
    match outcome {
        "copied" => "notice.retryCopied",
        "cancelled" => "notice.cancelled",
        _ => "notice.retrySent",
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_retry_modifiers() -> Result<()> {
    // Wayland exposes shortcut deactivation, not the global physical key state.
    // Allow its release events to settle before sending another chord.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        std::thread::sleep(Duration::from_millis(150));
        return Ok(());
    }
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    let modifiers = KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if connection.query_pointer(root)?.reply()?.mask & modifiers == KeyButMask::default() {
            return Ok(());
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "release the shortcut modifiers before retrying"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) fn invalidate_delivery_session() -> Result<()> {
    let state = read_session()?;
    write_session(&SessionState {
        recording: false,
        session_id: next_session_id(state.session_id),
        updated_at: now_secs(),
    })
}

pub(crate) fn wait_for_transcript(
    session_id: u64,
    after: u64,
    timeout_s: f64,
) -> Result<TranscriptOutcome> {
    let deadline = std::time::Instant::now() + Duration::from_secs_f64(timeout_s.max(1.0));
    let mut seq = after;
    while std::time::Instant::now() < deadline {
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis()
            .clamp(50, 5_000) as u64;
        let result = service_request(
            ShellCommand::PollEvents {
                after_seq: seq,
                wait_ms: remaining,
            },
            Duration::from_secs(7),
        )?;
        if let Some(latest_seq) = result
            .values
            .get("latest_seq")
            .and_then(|value| value.parse::<u64>().ok())
        {
            if latest_seq < seq {
                seq = 0;
                write_seq(0)?;
                continue;
            }
        }
        seq = seq.max(max_event_seq(&result.events));
        write_seq(seq)?;
        let outcome = transcript_outcome(&result.events, session_id);
        if outcome != TranscriptOutcome::Pending {
            return Ok(outcome);
        }
    }
    eprintln!("[{APP}] transcript wait timed out for session={session_id}");
    shell_notice("notice.engineFailed", true);
    Ok(TranscriptOutcome::Terminal)
}

pub(crate) fn transcript_outcome(events: &[ServiceEvent], session_id: u64) -> TranscriptOutcome {
    for event in events {
        if event.session_id != Some(session_id) {
            continue;
        }
        if event.kind == "transcript" {
            return TranscriptOutcome::Transcript(event.text.clone());
        }
        if event.kind == "notice" {
            let level = match event.level {
                NoticeLevel::Info => "info",
                NoticeLevel::Warning => "warning",
                NoticeLevel::Error => "error",
            };
            eprintln!("[{APP}] {level}: {}", event.text);
            if event
                .values
                .get("terminal")
                .is_some_and(|flag| flag == "true")
            {
                return TranscriptOutcome::Terminal;
            }
        }
    }
    TranscriptOutcome::Pending
}

pub(crate) fn transform_text(text: &str) -> Result<String> {
    let cfg = AppConfig::load()?;
    let mut text = smalltalkai::common::text_transform::transform_transcript(
        text,
        cfg.output.remove_punctuation,
        cfg.output.lowercase,
        cfg.output.capitalize_i,
    );
    if cfg.output.trailing_space && !text.is_empty() {
        text.push(' ');
    }
    Ok(text)
}

pub(crate) fn delivery_progress(session_id: u64, phase: DeliveryPhase) {
    let _ = service_request(
        ShellCommand::DeliveryProgress { session_id, phase },
        Duration::from_millis(150),
    );
}

pub(crate) fn deliver_text(
    text: &str,
    force_shift_insert: bool,
    session_id: u64,
) -> Result<&'static str> {
    if text.is_empty() {
        return Ok("empty transcript skipped");
    }
    let started = Instant::now();
    delivery_progress(session_id, DeliveryPhase::WaitingForKeys);
    let config = AppConfig::load()?;
    // Held keys would mix with typed text or a paste shortcut. Copying sends no keys.
    #[cfg(target_os = "linux")]
    if config.output.delivery_mode != TextDeliveryMode::Clipboard {
        wait_record_release(&|| {
            read_session().is_ok_and(|state| delivery_session_is_current(&state, session_id))
        })?;
    }
    let asks = config.output.delivery_mode == TextDeliveryMode::SmartPaste
        && !config.output.smart_paste_rules.is_empty();
    let identity = asks.then(focused_app_identity).flatten();
    eprintln!(
        "[{APP}] delivery stage=target-ready elapsed_ms={}",
        started.elapsed().as_millis()
    );
    // GNOME does not say which app has the focus. This key pastes in terminals and elsewhere.
    let force_shift_insert = force_shift_insert || (asks && identity.is_none());
    let mode = config.output.delivery_for_app(identity.as_deref());
    delivery_progress(
        session_id,
        if mode == TextDeliveryMode::Type {
            DeliveryPhase::Typing
        } else {
            DeliveryPhase::Pasting
        },
    );
    let is_current = || read_session().is_ok_and(|s| delivery_session_is_current(&s, session_id));
    // The shell also has one-shot CLI processes: a process-local mutex cannot
    // prevent two dictations from publishing competing clipboard selections.
    let _clipboard_lock = if mode != TextDeliveryMode::Type {
        Some(acquire_clipboard_lock(&is_current)?)
    } else {
        None
    };
    if mode == TextDeliveryMode::Clipboard {
        publish_clipboard(text, false, &is_current)?.detach();
        return Ok("copied");
    }
    if mode == TextDeliveryMode::Type {
        let delay = typing_delay_ms(
            config.output.paced_typing_enabled,
            config.output.typing_speed_wpm,
        );
        match type_text(text, delay, &is_current) {
            Ok(()) => return Ok("typed"),
            // Nothing was sent. Pasting reaches the same place, and gives the clipboard back.
            Err(error) if error.to_string() == reader_core::local_ipc::TYPING_UNSUPPORTED => {
                eprintln!("[{APP}] {error}; pasting instead");
                let identity = focused_app_identity();
                let mode = match config.output.paste_for_app(identity.as_deref()) {
                    TextDeliveryMode::Type => TextDeliveryMode::PasteCtrlV,
                    mode => mode,
                };
                let _clipboard_lock = acquire_clipboard_lock(&is_current)?;
                delivery_progress(session_id, DeliveryPhase::Pasting);
                return paste_text(
                    text,
                    paste_key_for_mode(mode, force_shift_insert || identity.is_none()),
                    &is_current,
                    config.output.preserve_clipboard,
                    session_id,
                );
            }
            Err(error) if error.to_string() == reader_core::local_ipc::KEYS_UNSUPPORTED => {
                let _clipboard_lock = acquire_clipboard_lock(&is_current)?;
                return copy_instead(text, &is_current);
            }
            Err(error) => {
                if is_current() {
                    shell_notice("notice.typingStopped", true);
                }
                return Err(Told(format!("{error:#}")).into());
            }
        }
    }
    if let Err(error) = prepare_input(&is_current) {
        if error.to_string() == reader_core::local_ipc::KEYS_UNSUPPORTED {
            return copy_instead(text, &is_current);
        }
        return Err(error);
    }
    paste_text(
        text,
        paste_key_for_mode(mode, force_shift_insert),
        &is_current,
        config.output.preserve_clipboard,
        session_id,
    )
}

pub(crate) fn paste_text(
    text: &str,
    key: PasteKey,
    is_current: &impl Fn() -> bool,
    preserve_clipboard: bool,
    session_id: u64,
) -> Result<&'static str> {
    if preserve_clipboard {
        return preserving_paste(text, key, is_current, session_id).map_err(|error| {
            if is_current() {
                shell_notice("notice.clipboardPreserveUnavailable", true);
            }
            Told(format!("{error:#}")).into()
        });
    }
    let publish = |primary| publish_clipboard(text, primary, is_current);
    let clipboard = publish(false)?;
    let primary = if key == PasteKey::ShiftInsert {
        match publish(true) {
            Ok(primary) => Some(primary),
            Err(error) => {
                clipboard.detach();
                return Err(error);
            }
        }
    } else {
        None
    };
    if !is_current()
        || !clipboard.verify()?
        || primary
            .as_ref()
            .is_some_and(|p| !p.verify().unwrap_or(false))
        || !is_current()
    {
        bail!("clipboard changed or dictation superseded; paste was not sent");
    }
    // Key injection has no editor-insertion acknowledgement. Never restore an
    // older payload after a timer: the target may not have read this one yet.
    let sent = send_paste_key(key, is_current);
    clipboard.detach();
    if let Some(primary) = primary {
        primary.detach();
    }
    sent?;
    Ok("paste submitted (transcript retained in clipboard)")
}

/// Pastes what comes in, with the paste keys of the app in front.
pub(crate) fn paste_input() -> Result<()> {
    let text = std::io::read_to_string(std::io::stdin())?;
    if text.is_empty() {
        return Ok(());
    }
    let config = AppConfig::load()?;
    let identity = focused_app_identity();
    let mode = config.output.paste_for_app(identity.as_deref());
    let _clipboard_lock = acquire_clipboard_lock(&|| true)?;
    let key = paste_key_for_mode(mode, identity.is_none());
    paste_text(&text, key, &|| true, config.output.preserve_clipboard, 0)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PasteKey {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
}

pub(crate) fn paste_key_for_mode(mode: TextDeliveryMode, force_shift_insert: bool) -> PasteKey {
    if force_shift_insert {
        return PasteKey::ShiftInsert;
    }
    match mode {
        TextDeliveryMode::PasteCtrlShiftV => PasteKey::CtrlShiftV,
        TextDeliveryMode::SmartPaste | TextDeliveryMode::PasteCtrlV => PasteKey::CtrlV,
        TextDeliveryMode::PasteShiftInsert => PasteKey::ShiftInsert,
        TextDeliveryMode::Type | TextDeliveryMode::Clipboard => PasteKey::ShiftInsert,
    }
}

pub(crate) fn focused_app_identity() -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Ok(Some(identity)) = smalltalkai::reader::focused_app_identity() {
        return Some(identity);
    }
    find_native_paste_helper()
        .ok()
        .and_then(|helper| {
            smalltalkai::common::clipboard::output_bounded(
                ProcessCommand::new(helper).arg("--active-app"),
                Duration::from_secs(3),
            )
            .ok()
        })
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|identity| identity.trim().to_owned())
        .filter(|identity| !identity.is_empty())
}

pub(crate) fn send_paste_key(key: PasteKey, current: &impl Fn() -> bool) -> Result<()> {
    let key = match key {
        PasteKey::ShiftInsert => "Shift+Insert",
        PasteKey::CtrlShiftV => "Ctrl+Shift+V",
        PasteKey::CtrlV => "Ctrl+V",
    };
    smalltalkai::reader::desktop_input(serde_json::json!({"kind":"key","key":key}), current)
}

pub(crate) fn typing_delay_ms(paced: bool, words_per_minute: u64) -> u64 {
    if paced {
        60_000 / words_per_minute.max(1) / 5
    } else {
        0
    }
}

/// The last resort, so that the text is never lost: the user presses the paste keys.
pub(crate) fn copy_instead(text: &str, current: &impl Fn() -> bool) -> Result<&'static str> {
    publish_clipboard(text, false, current)?.detach();
    shell_notice("notice.copiedInstead", true);
    Ok("copied; this desktop does not let apps press keys")
}

/// Asks for the permission to send keys, where one is needed, before the clipboard changes.
pub(crate) fn prepare_input(current: &impl Fn() -> bool) -> Result<()> {
    smalltalkai::reader::desktop_input(serde_json::json!({"kind":"prepare"}), current)
}

pub(crate) fn type_text(text: &str, delay_ms: u64, current: &impl Fn() -> bool) -> Result<()> {
    smalltalkai::reader::desktop_input(
        serde_json::json!({"kind":"text","text":text,"delay_ms":delay_ms}),
        current,
    )
}

pub(crate) fn find_native_paste_helper() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    for path in [
        exe.parent()
            .unwrap_or(Path::new("."))
            .join("smalltalkai-paste"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/bin/smalltalkai-paste"),
        PathBuf::from("resources/bin/smalltalkai-paste"),
    ] {
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("native paste helper not found")
}

pub(crate) fn max_event_seq(events: &[ServiceEvent]) -> u64 {
    events.iter().map(|event| event.seq).max().unwrap_or(0)
}
