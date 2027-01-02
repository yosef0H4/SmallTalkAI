//! End-to-end test for the Linux overlay against the live Wayland compositor.
//!
//! Drives a real `OverlayHandle` through show -> hide -> show and screenshots
//! the screen with Spectacle at each step so the map/unmap/remap behaviour can be
//! inspected. Run inside a Wayland session: `cargo run --bin overlay-e2e`.
//! Use `--offscreen` on Linux or Windows to render every state to PNG with the
//! production layout and fonts, without touching the desktop.
//! On Windows, `--measure` reports CPU time and memory for each phase;
//! `scripts/test-windows-tooltip.py --measure` runs it on a private desktop.

#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
use smalltalkai::capture::overlay::OverlayHandle;

#[cfg(target_os = "linux")]
fn shot(name: &str) {
    let directory = std::env::var("SMALLTALKAI_OVERLAY_SCREENSHOT_DIR")
        .unwrap_or_else(|_| "artifacts/localization/native".into());
    std::fs::create_dir_all(&directory).expect("create screenshot directory");
    let path = format!("{directory}/{name}.png");
    let _ = std::fs::remove_file(&path);
    // KWin: spectacle in background, fullscreen, no notification.
    let status = Command::new("spectacle")
        .args(["-b", "-n", "-f", "-o", &path])
        .status();
    // spectacle returns before the file is fully written sometimes; settle.
    std::thread::sleep(Duration::from_millis(400));
    let ok = std::fs::metadata(&path)
        .map(|m| m.len() > 0)
        .unwrap_or(false);
    println!("  shot {name} -> {path} (status={status:?}, written={ok})");
    assert!(
        status.is_ok_and(|status| status.success()) && ok,
        "live screenshot failed"
    );
}

#[cfg(target_os = "linux")]
fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[cfg(target_os = "linux")]
fn main() {
    if std::env::args().any(|arg| arg == "--offscreen") {
        render_offscreen();
        return;
    }
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(std::io::stderr)
        .init();

    let overlay = OverlayHandle::spawn().expect("spawn overlay");
    sleep(500); // let the thread connect and the layer surface settle

    if std::env::args().any(|arg| arg == "--scripted") {
        run_scripted(&overlay);
        return;
    }

    if std::env::args().any(|arg| arg == "--waveform") {
        use smalltalkai::capture::audio::visualizer_level_from_rms;
        overlay.start_recording(0, Default::default());
        for (name, dbfs) in [
            ("silent", -80.0),
            ("quiet", -57.0),
            ("speech", -32.0),
            ("loud", -8.0),
            ("silent-again", -80.0),
        ] {
            overlay.set_level(visualizer_level_from_rms(10.0_f32.powf(dbfs / 20.0)));
            sleep(150);
            shot(name);
        }
        return;
    }

    println!("step 1: show");
    overlay.start_recording(0, Default::default());
    overlay.set_level(0.6);
    sleep(700);
    shot("1_show");

    println!("step 2: hide");
    overlay.hide();
    sleep(700);
    shot("2_hidden");

    println!("step 3: show again (the regression)");
    overlay.start_recording(0, Default::default());
    overlay.set_level(0.6);
    sleep(700);
    shot("3_show_again");

    println!("step 4: hide again");
    overlay.hide();
    sleep(500);
    shot("4_hidden_again");

    println!("step 5: third show");
    overlay.start_recording(0, Default::default());
    overlay.set_level(0.6);
    sleep(700);
    shot("5_show_third");

    println!("step 6: resize from visualizer to a long notice");
    overlay.notify_warning(
        "🎙 Preferred microphone unavailable — using system default",
        Duration::from_secs(5),
    );
    sleep(700);
    shot("6_long_notice");

    println!("step 7: clear notice without disturbing the visualizer");
    overlay.clear_notice();
    sleep(700);
    shot("7_visualizer_after_notice");

    overlay.hide();
    sleep(300);
    use smalltalkai::localization::{translate, Locale};
    overlay.set_locale(Locale::Ar);
    for (name, id) in [
        ("ar-loading", "notice.modelLoading"),
        ("ar-warming", "notice.modelWarming"),
        ("ar-ready", "notice.modelReady"),
        ("ar-unloaded", "notice.modelUnloaded"),
    ] {
        overlay.clear_notice();
        overlay.notify_info(translate(Locale::Ar, id, &[]), Some(Duration::from_secs(5)));
        sleep(700);
        shot(name);
    }
    overlay.clear_notice();
    overlay.set_primary(smalltalkai::capture::overlay::OverlayPrimary::Transcribing);
    overlay.notify_info(
        "النموذج: \u{2066}nemotron-3.5-asr-streaming-0.6b-q4_k.gguf\u{2069}",
        Some(Duration::from_secs(5)),
    );
    sleep(700);
    shot("ar-mixed-transcribing");
    overlay.start_recording(0, Default::default());
    overlay.set_level(0.6);
    overlay.notify_warning(
        translate(Locale::Ar, "notice.microphoneFallback", &[]),
        Duration::from_secs(5),
    );
    sleep(700);
    shot("ar-recording-warning");
    overlay.hide();
    overlay.notify_warning("تعذّر الاتصال بخدمة الصوت.\nتحقق من الميكروفون وأعد المحاولة.\nالملف: \u{2066}/home/user/models/arabic-q8.gguf\u{2069}", Duration::from_secs(5));
    sleep(700);
    shot("ar-multiline-warning");
    overlay.hide();
    sleep(300);
    println!("done");
}

/// Drive the overlay from stdin, one command per line, so an isolated harness
/// can change the compositor's outputs between steps (for example to simulate
/// a laptop lid closing). Commands: `record`, `notice <text>`, `hide`, `quit`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn run_scripted(overlay: &smalltalkai::capture::overlay::OverlayHandle) {
    use std::io::BufRead;
    use std::time::Duration;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (command, argument) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        match command {
            "record" => {
                overlay.start_recording(0, Default::default());
                overlay.set_level(0.6);
            }
            "notice" => overlay.notify_info(argument.to_owned(), Some(Duration::from_secs(30))),
            "hide" => overlay.hide(),
            "quit" => break,
            "" => continue,
            other => eprintln!("unknown scripted overlay command: {other}"),
        }
        println!("ack {command}");
    }
    overlay.hide();
    std::thread::sleep(Duration::from_millis(200));
}

/// The states users see most, in both themes, at normal and double scale.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn render_states(directory: &std::path::Path) {
    use smalltalkai::capture::overlay::{
        pack_waveform, NoticeLevel, OverlayPrimary, OverlayView, PreviewImage, RecordingIndicators,
    };
    use smalltalkai::localization::{translate, Locale};
    use NoticeLevel::{Error, Info, Warning};
    use OverlayPrimary::{Hidden, Recording, Speaking, Transcribing};
    let shortcuts = |locale| {
        let bindings = [("record", "CapsLock+S"), ("cancel", "CapsLock+A")];
        let bindings = bindings.map(|(id, chord)| (id.to_owned(), chord.to_owned()));
        smalltalkai::shortcuts::summary(&bindings.into(), locale)
    };
    let heard = "so the tooltip shows the voice bars and the running text at the same time, \
                 and long text wraps onto more lines";
    let arabic = "هذا هو النص الذي سمعه البرنامج حتى الآن مع اسم SmallTalkAI والرقم 25";
    let (en, ar) = (Locale::En, Locale::Ar);
    #[rustfmt::skip]
    let states = [
        ("idle-notice", en, Hidden, Some((Info, "notice.modelReady")), "", false, 0.0),
        ("recording", en, Recording, None, "", false, 0.75),
        ("recording-silent", en, Recording, None, "", false, 0.0),
        ("recording-status", en, Recording, Some((Info, "notice.modelLoading")), "", false, 0.6),
        ("recording-transcript", en, Recording, None, heard, true, 0.8),
        ("recording-warning", en, Recording, Some((Warning, "notice.microphoneFallback")), "", false, 0.5),
        ("recording-error", en, Recording, Some((Error, "notice.microphoneDisconnected")), "", true, 0.9),
        ("speaking", en, Speaking, None, heard, false, 0.7),
        ("arabic-speaking", ar, Speaking, None, arabic, true, 0.7),
        ("transcribing", en, Transcribing, None, "", false, 0.0),
        ("transcribing-notice", en, Transcribing, Some((Info, "notice.modelLoading")), "", true, 0.0),
        ("warning", en, Hidden, Some((Warning, "notice.noSpeech")), "", false, 0.0),
        ("error", en, Hidden, Some((Error, "notice.retryFailed")), "", false, 0.0),
        ("arabic-recording", ar, Recording, Some((Warning, "notice.microphoneFallback")), arabic, true, 0.7),
        ("arabic-transcribing", ar, Transcribing, None, "", false, 0.0),
    ];
    for (name, locale, primary, notice, heard, full, level) in states {
        let notice = notice.map(|(level, id)| (level, translate(locale, id, &[])));
        let mut view = OverlayView::new(
            primary,
            notice.as_ref().map(|(level, text)| (*level, text.as_str())),
            RecordingIndicators {
                ai_cleanup: full,
                screen_context: full,
            },
            locale,
        );
        if !heard.is_empty() {
            let chunk = translate(locale, "notice.recordingChunk", &[("number", "3")]);
            view.transcript = format!("{chunk} · \u{2068}{heard}\u{2069}");
        }
        if full {
            view.add_shortcuts(&shortcuts(locale));
        }
        view.model_loaded = full;
        use smalltalkai::capture::overlay::overlay_model::Look;
        for (theme, look) in ["light", "dark", "oled"].into_iter().zip(Look::ALL) {
            view.look = look;
            for dpi in [96, 144, 192] {
                let image = PreviewImage::render(&view, dpi, pack_waveform(level))
                    .expect("render tooltip state");
                let path = directory.join(format!("{theme}-{name}-{dpi}dpi.png"));
                image.save_png(&path).expect("write PNG");
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn render_offscreen() {
    use smalltalkai::capture::overlay::{
        pack_waveform, NoticeLevel, OverlayPrimary, OverlayView, PreviewImage, RecordingIndicators,
    };
    use smalltalkai::localization::{translate, Locale};
    let directory = std::env::var("SMALLTALKAI_OVERLAY_SCREENSHOT_DIR")
        .unwrap_or_else(|_| "artifacts/localization/offscreen".into());
    std::fs::create_dir_all(&directory).expect("create screenshot directory");
    render_states(std::path::Path::new(&directory));
    let render = |name: &str, primary, notice: &str, locale: Locale, shortcuts: &str| {
        let mut view = OverlayView::new(
            primary,
            Some((NoticeLevel::Info, notice)),
            RecordingIndicators::default(),
            locale,
        );
        view.add_shortcuts(shortcuts);
        assert_eq!(
            view.bars.is_some(),
            matches!(
                primary,
                OverlayPrimary::Recording | OverlayPrimary::Speaking
            )
        );
        let image = PreviewImage::render(&view, 96, pack_waveform(0.95)).expect("render tooltip");
        let path = format!("{directory}/{}-{name}.png", locale.as_str());
        image.save_png(path.as_ref()).expect("write PNG");
        println!("{path}: {}×{}", image.width, image.height);
    };
    for locale in [Locale::En, Locale::Ar] {
        let activity =
            |value: serde_json::Value| smalltalkai::reader::activity_text(&value, locale, false);
        let event = |feature: &str, model: &str, state: &str| {
            smalltalkai::reader::model_event_text(
                &serde_json::json!({"feature": feature, "model": model, "language": if feature == "tts" { "en" } else { "ar" }, "event": state}),
                locale,
            )
        };
        let read_along = smalltalkai::reader::hud_text(&serde_json::json!({"state":"reading","activity":{"phase":"idle","message_id":"idle"},"chunk_text":if locale == Locale::Ar { "هذا هو النص الذي يُقرأ الآن." } else { "This is the sentence being read aloud." },"chunk":1,"chunk_total":6,"read_along_active":true,"next_page_activity":{"phase":"ocr"}}),locale,0).0;
        let mut reader_cases = vec![
            ("read-along-next-page", read_along.clone()),
            (
                "reader-detect-language",
                activity(
                    serde_json::json!({"activity": {"phase": "detecting_language", "message_id": "reader.phase.detecting_language"}}),
                ),
            ),
            (
                "reader-loading-voice",
                activity(
                    serde_json::json!({"activity": {"phase": "loading_voice", "message_id": "reader.phase.loading_voice", "model": "kokoro", "language": "en"}}),
                ),
            ),
            (
                "reader-reading",
                activity(
                    serde_json::json!({"activity": {"phase": "reading", "message_id": "reader.phase.reading", "model": "supertonic3", "language": "ar"}, "device": "CUDA verified", "chunk": 1, "chunk_total": 4, "chunk_text": if locale == Locale::Ar { "هذا النص هو ما يُقرأ الآن. السعر ٥ دولارات." } else { "This is the passage being read aloud. The price is five dollars." }}),
                ),
            ),
            (
                "reader-reading-copy-notice",
                smalltalkai::reader::hud_text(&serde_json::json!({"state":"reading","activity":{"phase":"reading","message_id":"reader.phase.reading"},"chunk_text":if locale == Locale::Ar { "هذا النص هو ما يُقرأ الآن." } else { "This passage remains visible alongside the clipboard notice." },"notice_text":"reader.clipboard_replaced"}),locale,0).0,
            ),
            (
                "reader-prewarm",
                format!(
                    "{}\n{}",
                    event("ocr", "paddle-ar-en", "loading"),
                    event("tts", "kokoro", "loading")
                ),
            ),
            (
                "reader-loaded",
                format!(
                    "{}\n{}",
                    event("ocr", "paddle-ar-en", "loaded"),
                    event("tts", "kokoro", "loaded")
                ),
            ),
            (
                "reader-unloaded",
                format!(
                    "{}\n{}",
                    event("ocr", "paddle-ar-en", "unloaded"),
                    event("tts", "kokoro", "unloaded")
                ),
            ),
            (
                "reader-clipboard-replaced",
                format!("📋 {}", translate(locale, "reader.clipboard_replaced", &[])),
            ),
        ];
        // Feed actual isolated OCR output through the production HUD and Pango
        // renderer, without mapping a window or touching the clipboard.
        let arguments: Vec<_> = std::env::args().collect();
        if let Some(pair) = arguments
            .windows(2)
            .find(|pair| pair[0] == "--reading-text-file")
        {
            let text = std::fs::read_to_string(&pair[1]).expect("read OCR fixture text");
            reader_cases.push((
                "reader-ocr-result",
                activity(serde_json::json!({
                    "activity": {"phase": "reading", "message_id": "reader.phase.reading", "language": "ar"},
                    "chunk": 1, "chunk_total": 3, "chunk_text": text
                })),
            ));
        }
        let cases = [
            ("compact-assigned", OverlayPrimary::Recording, smalltalkai::shortcuts::summary(&std::collections::BTreeMap::from([
                ("record".into(), "Meta+Z".into()),
                ("cancel".into(), "Meta+Ctrl+Z".into()),
                ("delivery".into(), "Meta+Ctrl+.".into()),
                ("retry".into(), "Meta+Ctrl+,".into()),
            ]), locale)),
            ("clipboard-buffering", OverlayPrimary::Hidden, translate(locale, "notice.clipboardBuffering", &[])),
            ("clipboard-ready", OverlayPrimary::Hidden, translate(locale, "notice.clipboardReady", &[])),
            ("clipboard-failed", OverlayPrimary::Hidden, translate(locale, "notice.clipboardFailed", &[])),
            ("record-release", OverlayPrimary::Hidden, translate(locale, "notice.recordRelease", &[])),
            ("retry-release", OverlayPrimary::Hidden, translate(locale, "notice.retryRelease", &[])),
            ("retrying", OverlayPrimary::Hidden, translate(locale, "notice.retrying", &[])),
            ("retry-sent", OverlayPrimary::Hidden, translate(locale, "notice.retrySent", &[])),
            ("retry-empty", OverlayPrimary::Hidden, translate(locale, "notice.retryEmpty", &[])),
            ("retry-failed", OverlayPrimary::Hidden, translate(locale, "notice.retryFailed", &[])),
            ("loading", OverlayPrimary::Hidden, translate(locale, "notice.modelLoading", &[])),
            ("warming", OverlayPrimary::Hidden, translate(locale, "notice.modelWarming", &[])),
            ("ready", OverlayPrimary::Hidden, translate(locale, "notice.modelReady", &[])),
            ("unloaded", OverlayPrimary::Hidden, translate(locale, "notice.modelUnloaded", &[])),
            ("typing", OverlayPrimary::Typing, String::new()),
            ("cleaning", OverlayPrimary::Cleaning, String::new()),
            ("preparing-clipboard", OverlayPrimary::PreparingClipboard, String::new()),
            ("pasting", OverlayPrimary::Pasting, String::new()),
            ("waiting-paste", OverlayPrimary::WaitingForPaste, String::new()),
            ("clipboard-busy", OverlayPrimary::ClipboardBusy, String::new()),
            ("app-not-ready", OverlayPrimary::AppNotReady, String::new()),
            ("waiting-keys", OverlayPrimary::WaitingForKeys, String::new()),
            ("mixed-transcribing", OverlayPrimary::Transcribing, "النموذج: \u{2066}nemotron-3.5-asr-streaming-0.6b-q4_k.gguf\u{2069}".into()),
            ("recording-countdown-500", OverlayPrimary::Recording, translate(locale, "notice.recordingCountdownMs", &[("milliseconds", "500")])),
            ("recording-countdown-250", OverlayPrimary::Recording, translate(locale, "notice.recordingCountdownMs", &[("milliseconds", "250")])),
            ("recording-warning", OverlayPrimary::Recording, translate(locale, "notice.microphoneFallback", &[])),
            ("multiline-warning", OverlayPrimary::Hidden, "تعذّر الاتصال بخدمة الصوت.\nتحقق من الميكروفون وأعد المحاولة.\nالملف: \u{2066}/home/user/models/arabic-q8.gguf\u{2069}".into()),
            ("wrapped-warning", OverlayPrimary::Recording, translate(locale, "notice.cleanupTimeout", &[("seconds", "120")])),
            ("long-mixed-warning", OverlayPrimary::Recording, translate(locale, "error.missingBinary", &[("binary", "\u{2066}/home/user/smalltalkai/runtime/arabic-models/nemotron-3.5-asr-streaming-0.6b-q4_k.gguf\u{2069}")])),
        ];
        let bindings = [
            ("record", "Meta+Z"),
            ("cancel", "Meta+Ctrl+Z"),
            ("retry", "Meta+Ctrl+,"),
            ("read-selection", "Meta+X"),
            ("read-region", "Meta+Ctrl+X"),
            ("read-along", "Meta+Ctrl+B"),
        ]
        .into_iter()
        .map(|(id, chord)| (id.to_owned(), chord.to_owned()))
        .collect();
        let shortcuts = smalltalkai::shortcuts::summary(&bindings, locale);
        for (name, primary, notice, enabled) in [
            (
                "reminders-recording",
                OverlayPrimary::Recording,
                String::new(),
                true,
            ),
            (
                "reminders-transcribing",
                OverlayPrimary::Transcribing,
                String::new(),
                true,
            ),
            (
                "reminders-read-along",
                OverlayPrimary::Hidden,
                read_along,
                true,
            ),
            (
                "reminders-pasting",
                OverlayPrimary::Pasting,
                String::new(),
                true,
            ),
            (
                "reminders-typing",
                OverlayPrimary::Typing,
                String::new(),
                true,
            ),
            (
                "reminders-warning",
                OverlayPrimary::Recording,
                translate(locale, "notice.microphoneFallback", &[]),
                true,
            ),
            (
                "reminders-off",
                OverlayPrimary::Pasting,
                String::new(),
                false,
            ),
            (
                "shortcuts-manual",
                OverlayPrimary::Hidden,
                format!("{}\n{shortcuts}", translate(locale, "shortcut.title", &[])),
                false,
            ),
        ] {
            let reminder = if enabled { shortcuts.as_str() } else { "" };
            render(name, primary, &notice, locale, reminder);
        }
        for (name, primary, notice) in cases {
            render(name, primary, &notice, locale, "");
        }
        for (name, notice) in reader_cases {
            render(name, OverlayPrimary::Hidden, &notice, locale, "");
        }
    }
}

/// CPU time, cycles, private memory and GDI objects of this process.
#[cfg(target_os = "windows")]
fn usage() -> (f64, u64, f64, u32) {
    use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetGuiResources, GetProcessTimes,
    };
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> i32;
    }
    let mut times = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut cycles = 0;
    let [created, exited, kernel, user] = &mut times;
    let objects = unsafe {
        let process = GetCurrentProcess();
        GetProcessTimes(process, created, exited, kernel, user);
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let counters = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
        GetProcessMemoryInfo(process, counters, size);
        QueryProcessCycleTime(process, &mut cycles);
        GetGuiResources(process, 0)
    };
    let milliseconds = |time: &FILETIME| {
        (u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)) as f64 / 10_000.0
    };
    (
        milliseconds(&times[2]) + milliseconds(&times[3]),
        cycles,
        memory.PrivateUsage as f64 / 1024.0,
        objects,
    )
}

/// The caller's own sleeping loop is part of the numbers.
#[cfg(target_os = "windows")]
fn measure() {
    use smalltalkai::capture::overlay::{OverlayHandle, OverlayPrimary};
    use std::time::Duration;
    let before = usage();
    println!(
        "before the overlay: {:.0} KiB private, {} GDI",
        before.2, before.3
    );
    let overlay = OverlayHandle::spawn().expect("spawn native tooltip");
    let phase = |name: &str, seconds: u64, levels: bool| {
        let start = usage();
        if levels {
            for index in 0..seconds * 50 {
                overlay.set_level((index % 23) as f32 / 23.0);
                std::thread::sleep(Duration::from_millis(20));
            }
        } else {
            std::thread::sleep(Duration::from_secs(seconds));
        }
        let end = usage();
        println!(
            "{name}: {seconds} s, {:.1} ms CPU, {:.2} million cycles, {:.0} KiB private ({:+.0} from start), {} GDI",
            end.0 - start.0,
            (end.1 - start.1) as f64 / 1e6,
            end.2,
            end.2 - before.2,
            end.3
        );
    };
    phase("never shown", 5, false);
    overlay.start_recording(0, Default::default());
    println!("recording");
    phase("recording, changing level", 20, true);
    phase("recording, steady level", 10, false);
    overlay.set_recording_transcript(
        1,
        "a running transcript that is long enough to wrap onto a second line",
    );
    phase("recording with transcript", 10, true);
    overlay.set_primary(OverlayPrimary::Transcribing);
    phase("transcribing", 10, false);
    overlay.hide();
    println!("hidden");
    phase("hidden, bitmap kept", 5, false);
    std::thread::sleep(Duration::from_secs(6));
    phase("hidden, bitmap freed", 10, false);
    for index in 0..500 {
        overlay.start_recording(0, Default::default());
        overlay.notify_warning(format!("notice {index}"), Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(2));
        overlay.hide();
    }
    phase("after 500 show and hide cycles", 1, false);
}

#[cfg(target_os = "windows")]
fn main() {
    if std::env::args().any(|arg| arg == "--offscreen") {
        render_offscreen();
        return;
    }
    if std::env::args().any(|arg| arg == "--measure") {
        measure();
        return;
    }
    use smalltalkai::capture::overlay::{OverlayHandle, OverlayPrimary};
    use std::time::Duration;
    let overlay = OverlayHandle::spawn().expect("spawn native tooltip");
    let locale = if std::env::args().any(|arg| arg == "--arabic") {
        smalltalkai::localization::Locale::Ar
    } else {
        smalltalkai::localization::Locale::En
    };
    overlay.set_locale(locale);
    if std::env::args().any(|arg| arg == "--scripted") {
        // Reminders stay off: the list appears only while its key is held.
        overlay.set_shortcuts("🔴 \u{2066}[F9]\u{2069}".into(), false);
        run_scripted(&overlay);
        return;
    }
    if std::env::args().any(|arg| arg == "--reader") {
        use smalltalkai::{localization::Locale, reader, shortcuts};
        let passage = if locale == Locale::Ar {
            "هذا النص هو ما يُقرأ الآن. اسم البرنامج SmallTalkAI."
        } else {
            "Holmes is known for his proficiency with observation and deduction."
        };
        let status = serde_json::json!({
            "state": "reading", "chunk_text": passage, "chunk": 2, "chunk_total": 3,
            "read_along_active": true, "next_page_activity": {"phase": "ready"}
        });
        overlay.set_reading(Some(smalltalkai::capture::overlay::Reading {
            text: reader::hud_text(&status, locale, 0).0,
            ..Default::default()
        }));
        std::thread::sleep(Duration::from_secs(3));
        overlay.set_reading(None);
        overlay.notify_info(
            shortcuts::summary(
                &[
                    ("record".to_owned(), "CapsLock+S".to_owned()),
                    ("cancel".to_owned(), "CapsLock+A".to_owned()),
                    ("copy-region".to_owned(), "CapsLock+Z".to_owned()),
                ]
                .into(),
                locale,
            ),
            None,
        );
        std::thread::sleep(Duration::from_secs(3));
        let all = shortcuts::ACTIONS
            .into_iter()
            .zip('A'..='K')
            .map(|(action, key)| (action.id.to_owned(), format!("Ctrl+Alt+{key}")))
            .collect();
        overlay.notify_info(shortcuts::summary(&all, locale), None);
        std::thread::sleep(Duration::from_secs(3));
        overlay.hide();
        return;
    }
    let config = smalltalkai::config::AppConfig::default();
    overlay.set_shortcuts(smalltalkai::shortcuts::current(&config, locale), true);
    overlay.start_recording(0, Default::default());
    println!("recording");
    for index in 0..150 {
        overlay.set_level((index % 20) as f32 / 20.0);
        std::thread::sleep(Duration::from_millis(33));
    }
    overlay.set_primary(OverlayPrimary::Transcribing);
    println!("transcribing");
    std::thread::sleep(Duration::from_secs(2));
    overlay.hide();
    println!("hidden");
    std::thread::sleep(Duration::from_secs(1));
    overlay.start_recording(0, Default::default());
    println!("reopened");
    std::thread::sleep(Duration::from_secs(2));
    let latencies = overlay.benchmark_latency(100);
    assert_eq!(latencies.len(), 100);
    println!(
        "max_command_us={}",
        latencies.iter().max().unwrap().as_micros()
    );
    overlay.hide();
    std::thread::sleep(Duration::from_millis(100));
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn main() {
    println!("overlay-e2e is a Linux Wayland-only helper; skipping on this platform");
}
