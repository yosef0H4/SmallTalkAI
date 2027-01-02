#[cfg(target_os = "linux")]
#[test]
fn commands_are_available_and_none_hides_another() {
    use clap::CommandFactory;
    super::Args::command().debug_assert();
    for command in ["read-along", "say", "settings", "launch"] {
        assert!(super::Args::try_parse_from(["smalltalkai-linux", command]).is_ok());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn tray_groups_combined_actions_and_has_one_abort() {
    use ksni::{menu::MenuItem, Tray};
    let tray = super::LinuxTray {
        locale: super::Locale::En,
        loaded: false,
    };
    let menu = tray.menu();
    let labels: Vec<_> = menu
        .iter()
        .map(|item| match item {
            MenuItem::Standard(item) => item.label.as_str(),
            MenuItem::Separator => "|",
            _ => panic!("unexpected tray item"),
        })
        .collect();
    assert_eq!(
        &labels[1..],
        &[
            "|",
            "Type to talk",
            "Read from screen",
            "Read page by page",
            "Copy text from screen",
            "Stop everything",
            "|",
            "Turn subtitles on or off",
            "Turn live talking on or off",
            "|",
            "Settings",
            "Free up memory",
            "|",
            "Exit SmallTalkAI"
        ]
    );
    assert!(matches!(
        labels[0],
        "Start voice typing" | "Stop voice typing"
    ));
}
#[cfg(target_os = "linux")]
#[test]
fn immediate_transcript_delivery_waits_for_record_release() {
    let gate = std::sync::Arc::new((
        std::sync::Mutex::new(super::RecordReleaseState {
            pressed: true,
            released_at: None,
        }),
        std::sync::Condvar::new(),
    ));
    let waiter_gate = std::sync::Arc::clone(&gate);
    let (sent, received) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || {
        super::wait_record_release_on(&waiter_gate, &|| true).unwrap();
        sent.send(()).unwrap();
    });
    assert!(received
        .recv_timeout(std::time::Duration::from_millis(100))
        .is_err());
    let released = std::time::Instant::now();
    {
        let mut state = gate.0.lock().unwrap();
        state.pressed = false;
        state.released_at = Some(released);
        gate.1.notify_all();
    }
    received
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    assert!(released.elapsed() >= std::time::Duration::from_millis(150));
    waiter.join().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn superseded_dictation_does_not_wait_for_record_release() {
    let gate = (
        std::sync::Mutex::new(super::RecordReleaseState {
            pressed: true,
            released_at: None,
        }),
        std::sync::Condvar::new(),
    );
    assert!(super::wait_record_release_on(&gate, &|| false)
        .unwrap_err()
        .to_string()
        .contains("superseded"));
}

use super::*;

#[cfg(target_os = "linux")]
#[test]
fn clipboard_startup_failure_includes_child_status_and_stderr() {
    let mut command = ProcessCommand::new("/bin/sh");
    command.args([
        "-c",
        "IFS= read -r line; printf 'private Wayland socket unavailable\\n' >&2; exit 23",
    ]);
    let error = match ClipboardTransaction::start_process("fixture text", command, &|| {}) {
        Ok(_) => panic!("failed clipboard child unexpectedly became ready"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("child exit status: exit status: 23"),
        "{error}"
    );
    assert!(
        error.contains("child stderr: private Wayland socket unavailable"),
        "{error}"
    );
}

/// Run only on a disposable X server via scripts/test-linux-paste.py.
#[cfg(target_os = "linux")]
#[test]
fn x11_delayed_paste_end_to_end() {
    if std::env::var_os("SMALLTALKAI_PASTE_X11_E2E").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("target.py");
    fs::write(
        &script,
        r#"import tkinter as tk,sys,pathlib
root=tk.Tk();root.title('SmallTalkAI isolated paste target')
edit=tk.Text(root);edit.pack()
def paste(event):
    def consume():
        edit.insert('insert',root.clipboard_get())
        pathlib.Path(sys.argv[3]).write_text(edit.get('1.0','end-1c'))
    root.after(int(sys.argv[1]),consume)
    return 'break'
edit.bind('<Control-v>',paste)
def ready():
    edit.focus_force()
    pathlib.Path(sys.argv[2]).write_text('ready')
root.after(150,ready);root.mainloop()
"#,
    )
    .unwrap();
    for delay in [0, 800, 2500] {
        let ready = dir.path().join(format!("ready-{delay}"));
        let result = dir.path().join(format!("result-{delay}"));
        let mut target = ProcessCommand::new("python3")
            .arg(&script)
            .arg(delay.to_string())
            .arg(&ready)
            .arg(&result)
            .spawn()
            .unwrap();
        let ready_deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < ready_deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "test editor did not become ready");
        let text = "hello world مرحبا 🙂";
        let outcome = paste_text(text, PasteKey::CtrlV, &|| true, false, 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !result.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = target.kill();
        let _ = target.wait();
        assert_eq!(
            outcome.unwrap(),
            "paste submitted (transcript retained in clipboard)"
        );
        assert_eq!(
            fs::read_to_string(result).unwrap(),
            text,
            "delayed target must receive exactly one transcript"
        );
        let clipboard = smalltalkai::common::clipboard::output_bounded(
            ProcessCommand::new("xclip").args(["-selection", "clipboard", "-out"]),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(
            clipboard.stdout,
            text.as_bytes(),
            "transcript must remain available after delayed consumption"
        );
    }
}

#[test]
fn translated_terminal_notice_ends_the_wait() {
    let mut event = ServiceEvent::simple("notice");
    event.session_id = Some(42);
    event.level = NoticeLevel::Warning;
    event.text = "لم يُرصد كلام".into();
    assert_eq!(
        transcript_outcome(std::slice::from_ref(&event), 42),
        TranscriptOutcome::Pending
    );
    event.values.insert("terminal".into(), "true".into());
    assert_eq!(
        transcript_outcome(&[event], 42),
        TranscriptOutcome::Terminal
    );
}

#[test]
fn next_session_id_is_monotonic() {
    assert!(next_session_id(42) >= 43);
}

#[cfg(target_os = "linux")]
#[test]
fn retry_shortcut_waits_for_release_and_ignores_held_repeats() {
    use std::sync::mpsc::TryRecvError;
    let mut gate = RetryShortcutGate::default();
    gate.release(); // An unmatched release cannot retry.
    let released = gate.arm().expect("first press arms retry");
    assert_eq!(released.try_recv(), Err(TryRecvError::Empty));
    assert!(gate.arm().is_none());
    gate.release(); // Even a release before the worker starts is retained.
    gate.release();
    assert_eq!(released.try_recv(), Ok(()));
    assert_eq!(released.try_recv(), Err(TryRecvError::Disconnected));
    assert!(gate.arm().is_some(), "next deliberate press is accepted");
}

#[test]
fn retry_feedback_does_not_claim_clipboard_fallback_was_pasted() {
    assert_eq!(retry_outcome_notice("copied"), "notice.retryCopied");
    assert_eq!(retry_outcome_notice("typed"), "notice.retrySent");
    assert_eq!(
        retry_outcome_notice("paste submitted (transcript retained in clipboard)"),
        "notice.retrySent"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn tray_labels_follow_resolved_locale() {
    use ksni::Tray;
    let english = LinuxTray {
        locale: Locale::En,
        loaded: false,
    };
    let arabic = LinuxTray {
        locale: Locale::Ar,
        loaded: false,
    };
    assert!(english.tool_tip().description.contains("Right-click"));
    assert!(arabic.tool_tip().description.contains("اضغط"));
    assert_eq!(english.text_direction(), ksni::TextDirection::LeftToRight);
    assert_eq!(arabic.text_direction(), ksni::TextDirection::RightToLeft);
    assert!(arabic.menu().into_iter().any(|item| match item {
        ksni::MenuItem::Standard(item) => item.label == "الإعدادات",
        _ => false,
    }));
}

#[cfg(target_os = "linux")]
#[test]
fn a_loaded_model_puts_a_green_dot_on_the_tray_icon() {
    use ksni::Tray;
    let [empty, loaded] = [false, true].map(|loaded| LinuxTray {
        locale: Locale::En,
        loaded,
    });
    // A name would win over the picture.
    assert!(!empty.icon_name().is_empty() && loaded.icon_name().is_empty());
    assert_ne!(empty.tool_tip().title, loaded.tool_tip().title);
    for (empty, loaded) in empty.icon_pixmap().iter().zip(loaded.icon_pixmap()) {
        let size = loaded.width as usize;
        let at = |icon: &ksni::Icon, x: usize, y: usize| -> [u8; 4] {
            let start = (y * size + x) * 4;
            icon.data[start..start + 4].try_into().unwrap()
        };
        let dot = size - size / 5 - 1;
        let [alpha, red, green, blue] = at(&loaded, dot, dot);
        assert!(alpha == 255 && green > red && green > blue, "{size}");
        assert_eq!(
            at(empty, size / 3, size / 3),
            at(&loaded, size / 3, size / 3)
        );
    }
}

#[test]
fn a_failure_is_told_unless_it_is_known_or_wanted() {
    use smalltalkai::common::service_client::Told;
    let notice = |error: anyhow::Error| failure_notice("notice.retryFailed", &error);
    assert_eq!(notice(anyhow::anyhow!("odd")), Some("notice.retryFailed"));
    assert_eq!(notice(Told("no microphone".into()).into()), None);
    let wrapped = anyhow::Error::from(Told("no microphone".into())).context("starting");
    assert_eq!(notice(wrapped), None);
    assert_eq!(notice(anyhow::anyhow!("dictation superseded")), None);
}

#[test]
fn tray_hotkey_and_command_share_toggle_state() {
    for source in [
        RecordingSource::Tray,
        RecordingSource::Hotkey,
        RecordingSource::Command,
    ] {
        assert!(!source.label().is_empty());
        assert_eq!(recording_transition(false), RecordingTransition::Start);
        assert_eq!(recording_transition(true), RecordingTransition::Stop);
    }
}

#[test]
fn only_the_mark_ends_the_wait_not_the_words() {
    let event = |kind: &str, session: u64, text: &str, last: bool| {
        let mut event = ServiceEvent::simple(kind);
        event.session_id = Some(session);
        event.text = text.into();
        if last {
            event.values.insert("terminal".into(), "true".into());
        }
        event
    };
    let words = event("notice", 42, "No speech detected", false);
    let other = event("notice", 41, "", true);
    let transcript = event("transcript", 42, "hello", false);
    let waiting = [words, other];
    assert_eq!(transcript_outcome(&waiting, 42), TranscriptOutcome::Pending);
    let [words, other] = waiting;
    assert_eq!(
        transcript_outcome(&[words, other, transcript], 42),
        TranscriptOutcome::Transcript("hello".to_owned())
    );
    assert_eq!(
        transcript_outcome(&[event("notice", 42, "", true)], 42),
        TranscriptOutcome::Terminal
    );
}

#[test]
fn only_latest_completed_session_may_deliver() {
    let completed = SessionState {
        recording: false,
        session_id: 42,
        updated_at: 1.0,
    };
    assert!(delivery_session_is_current(&completed, 42));
    assert!(!delivery_session_is_current(&completed, 41));
    let cancelled = SessionState {
        recording: false,
        session_id: next_session_id(completed.session_id),
        ..completed
    };
    assert!(!delivery_session_is_current(&cancelled, 42));
    assert!(!delivery_session_is_current(
        &SessionState {
            recording: true,
            session_id: 43,
            updated_at: 2.0,
        },
        42
    ));
}

#[test]
fn empty_transcript_does_not_publish_clipboard() {
    assert_eq!(
        deliver_text("", false, 0).unwrap(),
        "empty transcript skipped"
    );
}

#[test]
fn typing_speed_matches_words_per_minute() {
    assert_eq!(typing_delay_ms(true, 60), 200);
    assert_eq!(typing_delay_ms(true, 450), 26);
    assert_eq!(typing_delay_ms(true, 850), 14);
    assert_eq!(typing_delay_ms(true, 1650), 7);
    assert_eq!(typing_delay_ms(true, 2000), 6);
    assert_eq!(typing_delay_ms(true, 4000), 3);
    assert_eq!(typing_delay_ms(false, 60), 0);
    assert_eq!(typing_delay_ms(false, 850), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn duplicate_portal_activation_is_debounced() {
    let id = format!("test-{}", std::process::id());
    assert!(portal_activation_allowed(&id));
    assert!(!portal_activation_allowed(&id));
}

#[cfg(target_os = "linux")]
#[test]
fn x11_global_shortcut_end_to_end() {
    if std::env::var_os("SMALLTALKAI_X11_E2E").is_none() {
        return;
    }
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
    use x11rb::protocol::Event;

    let (connection, screen_index) = x11rb::connect(None).expect("connect to test X server");
    enable_x11_detectable_autorepeat(&connection).expect("enable detectable autorepeat");
    let root = connection.setup().roots[screen_index].root;
    let shortcut = parse_x11_shortcut(&connection, "record", "Meta+Z").unwrap();
    connection
        .grab_key(
            false,
            root,
            ModMask::from(shortcut.modifiers),
            shortcut.keycode,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )
        .unwrap()
        .check()
        .unwrap();
    connection.flush().unwrap();
    let status = ProcessCommand::new("xdotool")
        .args(["key", "super+z"])
        .status()
        .expect("run xdotool");
    assert!(status.success());
    loop {
        if let Event::KeyPress(event) = connection.wait_for_event().unwrap() {
            assert_eq!(event.detail, shortcut.keycode);
            assert!(modifiers_match(shortcut.modifiers, event.state.into()));
            break;
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn x11_keysym_supports_named_and_function_keys() {
    assert_eq!(x11_keysym("Z"), Some(u32::from('z')));
    assert_eq!(x11_keysym("Escape"), Some(0xff1b));
    assert_eq!(x11_keysym("F12"), Some(0xffc9));
    assert_eq!(x11_keysym("F36"), None);
}

#[test]
fn paste_key_uses_the_resolved_delivery_mode() {
    assert_eq!(
        paste_key_for_mode(TextDeliveryMode::PasteCtrlV, false),
        PasteKey::CtrlV
    );
    assert_eq!(
        paste_key_for_mode(TextDeliveryMode::PasteCtrlShiftV, false),
        PasteKey::CtrlShiftV
    );
    assert_eq!(
        paste_key_for_mode(TextDeliveryMode::PasteCtrlV, true),
        PasteKey::ShiftInsert
    );
}
#[cfg(target_os = "linux")]
#[test]
fn clipboard_cache_restart_backoff_is_bounded() {
    let mut delay = Duration::from_secs(1);
    for expected in [2, 4, 8, 16, 30, 30] {
        delay = grow_clipboard_cache_backoff(delay);
        assert_eq!(delay, Duration::from_secs(expected));
    }
}
