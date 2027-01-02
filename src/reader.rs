//! Host bridge to the optional reading controller. No inference runs here.
use crate::common::service_client::Told;
use anyhow::{Context, Result};
#[cfg(windows)]
pub use reader_core::local_client::clipboard_text;
use reader_core::{one_time::ReadOptions, AppConfig};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("SMALLTALKAI_READER_DATA") {
        return PathBuf::from(path);
    }
    crate::config::AppConfig::local_data_dir().join("reader")
}
/// Reading settings are the "reading" section of the shared settings file.
pub fn config_file() -> PathBuf {
    crate::config::AppConfig::config_path()
}
pub fn defaults() -> AppConfig {
    let mut config = AppConfig::default();
    config.speech.model_dir = crate::assets::directory("kokoro");
    config.speech.runtime_dir = crate::assets::directory("sherpa-cpu");
    config.ocr.model_dir = crate::assets::root().join("paddle-ar-en");
    for (feature, binding) in [
        (
            reader_core::routing::Feature::Tts,
            &mut config.speech.selection.single,
        ),
        (
            reader_core::routing::Feature::Ocr,
            &mut config.ocr.selection.single,
        ),
    ] {
        binding.runtime = reader_core::routing::bundled_default(feature).map(|runtime| runtime.id);
    }
    config
}
pub fn load() -> Result<AppConfig> {
    Ok(crate::config::AppConfig::load()?.reading)
}
pub fn command(args: &[&str]) -> Result<String> {
    command_input(args, None)
}

pub fn output_devices() -> Result<Value> {
    let exe = std::env::current_exe()?;
    let executable = exe
        .parent()
        .context("Executable has no directory")?
        .join(if cfg!(windows) {
            "smalltalkai-reader.exe"
        } else {
            "smalltalkai-reader"
        });
    let mut command = Command::new(executable);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    let output = command.arg("list-output-devices").output()?;
    anyhow::ensure!(
        output.status.success(),
        "Playback device discovery failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[cfg(target_os = "linux")]
pub fn focused_app_identity() -> Result<Option<String>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return Ok(None);
    }
    let executable = std::env::current_exe()?.with_file_name("smalltalkai-reader");
    let output = crate::common::clipboard::output_bounded(
        Command::new(executable).arg("focused-app"),
        Duration::from_secs(10),
    )?;
    anyhow::ensure!(output.status.success(), "focused-app query failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn command_input(args: &[&str], input: Option<&[u8]>) -> Result<String> {
    command_in_profile(args, input, &data_dir(), false)
}

/// Hands a text to the Reader that is running.
pub fn read_in_background(text: &str, options: &ReadOptions) -> Result<()> {
    reader_core::local_client::read_text(&data_dir(), "command", text, options)?.context(
        "background playback needs a running SmallTalkAI Reader; use Read aloud in the app \
         first, or omit --background for terminal playback",
    )?;
    Ok(())
}

pub fn preview_voice(
    binding: reader_core::routing::Binding,
    language: &str,
    text: &str,
    session_id: Option<u64>,
) -> Result<()> {
    local_request(json!({
        "op":"preview_voice","binding":binding,"language":language,"text":text,"session_id":session_id
    }))?;
    Ok(())
}

/// Asks a running Reader directly. `None` leaves the command to `smalltalkai-readerctl`,
/// which can also start the Reader.
fn ask_running_reader(
    args: &[&str],
    input: Option<&[u8]>,
    profile: &std::path::Path,
) -> Result<Option<String>> {
    use reader_core::local_client::{read_text, request, Request};
    let action = match args {
        ["ensure"] => {
            let running = reader_core::local_ipc::connect(profile).is_ok();
            return Ok(running.then(String::new));
        }
        ["read-text"] => {
            let text = std::str::from_utf8(input.unwrap_or_default())?;
            let reply = read_text(profile, "command", text, &ReadOptions::default())?;
            return Ok(reply.map(|reply| reply.message));
        }
        #[cfg(windows)]
        ["read-clipboard"] => {
            let text = clipboard_text()?;
            let reply = read_text(profile, "clipboard", &text, &ReadOptions::default())?;
            return Ok(reply.map(|reply| reply.message));
        }
        ["stop"] => {
            let reply = request(profile, &Request::Action { action: "stop" })?;
            return Ok(Some(reply.map_or("Stopped".into(), |reply| reply.message)));
        }
        ["listen-clipboard"] => "toggle-clipboard-listening",
        ["next-sentence"] => "next",
        ["previous-sentence"] => "previous",
        ["replay-sentence"] => "replay",
        ["unload-now"] => "unload",
        ["server-start"] => "server_start",
        ["server-stop"] => "server_stop",
        [action @ ("read-selection" | "read-region" | "copy-region" | "read-along" | "pause"
        | "resume" | "repeat")] => action,
        _ => return Ok(None),
    };
    let reply = request(profile, &Request::Action { action })?;
    Ok(reply.map(|reply| reply.message))
}

fn command_in_profile(
    args: &[&str],
    input: Option<&[u8]>,
    profile: &std::path::Path,
    headless: bool,
) -> Result<String> {
    use std::io::Write;
    if let Some(message) = ask_running_reader(args, input, profile)? {
        return Ok(message);
    }
    let executable = std::env::current_exe()?
        .parent()
        .context("Executable has no directory")?
        .join(if cfg!(windows) {
            "smalltalkai-readerctl.exe"
        } else {
            "smalltalkai-readerctl"
        });
    anyhow::ensure!(executable.is_file(), "Reading components are not installed");
    let mut command = Command::new(executable);
    if headless {
        command.env("SMALLTALKAI_READER_NO_DESKTOP", "1");
        command.env("SMALLTALKAI_MANAGED_API", "1");
    }
    let mut child = command
        .args(args)
        .env("SMALLTALKAI_EMBEDDED_READER", "1")
        .env("SMALLTALKAI_READER_DATA", profile)
        .env("SMALLTALKAI_READER_CONFIG", config_file())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        child
            .stdin
            .take()
            .context("Reading stdin unavailable")?
            .write_all(input)?;
    }
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Reading command timed out");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output()?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(windows)]
fn server_profile() -> PathBuf {
    let profile = data_dir();
    let mut name = profile.file_name().unwrap_or_default().to_os_string();
    name.push("-server");
    profile.with_file_name(name)
}

#[cfg(windows)]
pub fn background_server_running() -> bool {
    reader_core::local_ipc::connect(&server_profile()).is_ok()
}

#[cfg(windows)]
pub fn start_background_server() -> Result<()> {
    anyhow::ensure!(
        load()?.server.enabled,
        "enable server mode in Settings before starting it"
    );
    command_in_profile(&["ensure"], None, &server_profile(), true)?;
    Ok(())
}

#[cfg(windows)]
pub fn stop_background_server() -> Result<()> {
    let profile = server_profile();
    if !background_server_running() {
        return Ok(());
    }
    command_in_profile(&["shutdown"], None, &profile, true)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while background_server_running() {
        anyhow::ensure!(Instant::now() < deadline, "background server did not stop");
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
pub fn status() -> Option<Value> {
    existing_reader_state(json!({"op":"status"}))
}
/// The status for the tooltip. `follow` is whether the tooltip goes on asking; the Reader asks for
/// it again when it does not.
pub fn tooltip_status(follow: bool) -> Option<Value> {
    existing_reader_state(json!({"op":"status","tooltip":follow}))
}

/// Says what was typed into the box.
pub fn say(text: &str) -> Result<()> {
    preflight("say")?;
    let keep = is_phrase(&crate::config::AppConfig::load()?, text);
    local_request(json!({"op":"say","text":text,"keep":keep})).map(|_| ())
}
/// The text with the sentences that come with the app. On the phone they are for people who stand
/// in front of you and see you type.
pub const fn own_phrases() -> &'static str {
    if cfg!(target_os = "android") {
        "say.phrases_phone"
    } else {
        "say.phrases"
    }
}
/// The sentences the box offers: the user's, or those that come with the app.
pub fn phrases(config: &crate::config::AppConfig) -> Vec<String> {
    config.reading.say.phrases.clone().unwrap_or_else(|| {
        let locale = crate::localization::resolve(config.general.ui_language);
        crate::localization::translate(locale, own_phrases(), &[])
            .lines()
            .map(str::to_owned)
            .collect()
    })
}
/// Puts `new` in the place of `old`. Without `old` it is added, `at` a place or last; without `new`
/// the old one goes. Returns the place, so that it can come back there.
pub fn change_phrase(all: &mut Vec<String>, old: &str, new: &str, at: Option<usize>) -> usize {
    let (old, new) = (old.trim(), new.trim());
    let find = |all: &[String], text: &str| {
        let mut texts = all.iter();
        texts.position(|one| !text.is_empty() && one.trim() == text)
    };
    let place = find(all, old);
    if let Some(place) = place {
        all.remove(place);
    }
    if let Some(there) = find(all, new) {
        return there;
    }
    let place = place.or(at).unwrap_or(all.len()).min(all.len());
    if !new.is_empty() {
        all.insert(place, new.to_owned());
    }
    place
}
/// Each sentence and whether its sound is ready. Sounds of another voice are deleted here.
pub fn phrase_sounds(config: &crate::config::AppConfig) -> Vec<(String, bool)> {
    use reader_core::phrases::{root, Phrases};
    let phrases = phrases(config);
    let sounds = Phrases::new(root(&data_dir()), &config.reading);
    sounds.keep_only(&phrases);
    phrases
        .into_iter()
        .map(|phrase| {
            let ready = sounds.of(&phrase).ready();
            (phrase, ready)
        })
        .collect()
}
/// The answer about the sentences: which have their sound, and how far making the rest is.
pub fn phrases_answer(sounds: Vec<(String, bool)>, making: Value) -> Value {
    let phrases = sounds
        .into_iter()
        .map(|(text, ready)| json!({"text":text,"ready":ready}))
        .collect::<Vec<_>>();
    json!({"phrases":phrases,"making":making})
}
/// Where the sound of `text` is kept, if it is one of the sentences.
pub fn kept_phrase(text: &str) -> Result<Option<reader_core::phrases::Phrase>> {
    use reader_core::phrases::{root, Phrases};
    let config = crate::config::AppConfig::load()?;
    if !is_phrase(&config, text) {
        return Ok(None);
    }
    let phrase = Phrases::new(root(&data_dir()), &config.reading).of(text);
    phrase.begin()?;
    Ok(Some(phrase))
}
fn is_phrase(config: &crate::config::AppConfig, text: &str) -> bool {
    let all = phrases(config);
    all.iter().any(|phrase| phrase.trim() == text.trim())
}
/// Makes the sound of every sentence that has none.
pub fn say_make() -> Result<()> {
    let texts: Vec<String> = phrase_sounds(&crate::config::AppConfig::load()?)
        .into_iter()
        .filter_map(|(phrase, ready)| (!ready).then_some(phrase))
        .collect();
    if texts.is_empty() {
        return Ok(());
    }
    preflight("say")?;
    local_request(json!({"op":"say_make","texts":texts})).map(|_| ())
}
/// What the typing box shows. `watched` keeps the tooltip from showing the same.
pub fn say_status(watched: bool) -> Option<Value> {
    existing_reader_state(json!({"op":"say_status","watched":watched}))
}
/// Loads the voice of the typing box, so its first words come at once.
pub fn say_prepare() -> Result<()> {
    phrase_sounds(&crate::config::AppConfig::load()?);
    preflight("say")?;
    local_request(json!({"op":"say_prepare","window":std::process::id()})).map(|_| ())
}
pub fn say_stop() -> Result<()> {
    stop(json!({"op":"action","action":"say-stop"}))
}
/// Never starts the Reader only to stop something.
fn stop(request: Value) -> Result<()> {
    if reader_core::local_ipc::connect(&data_dir()).is_err() {
        return Ok(());
    }
    local_request(request).map(|_| ())
}
/// Loads the voice of live talking and opens its outputs. Answers with what the user should know
/// about those, if anything.
pub fn live_talk_start() -> Result<Option<String>> {
    preflight("live_talk")?;
    live_request(json!({"op":"live_talk_start","window":std::process::id()}))
}
/// Says a piece of what the user is saying right now. Answers as `live_talk_start` does.
pub fn live_talk(text: &str) -> Result<Option<String>> {
    live_request(json!({"op":"live_talk","text":text}))
}
fn live_request(request: Value) -> Result<Option<String>> {
    let reply = local_request(request)?;
    let known = reply["message"]
        .as_str()
        .filter(|text| text.starts_with("say."));
    Ok(known.map(str::to_owned))
}
pub fn live_talk_stop() -> Result<()> {
    stop(json!({"op":"live_talk_stop"}))
}

pub fn preview_voice_rms(session_id: u64) -> f32 {
    existing_reader_state(json!({"op":"preview_voice_level","session_id":session_id}))
        .and_then(|state| state["rms"].as_f64())
        .unwrap_or_default() as f32
}

fn existing_reader_state(request: Value) -> Option<Value> {
    let mut stream = reader_core::local_ipc::connect(&data_dir()).ok()?;
    #[cfg(unix)]
    {
        stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .ok()?;
        stream
            .set_write_timeout(Some(Duration::from_millis(500)))
            .ok()?;
    }
    reader_core::wire::write_json_frame(&mut stream, &request).ok()?;
    let reply: Value = reader_core::wire::read_json_frame(&mut stream).ok()?;
    reply.get("state").filter(|state| !state.is_null()).cloned()
}
/// Shared progress suffix for ordinary reading and read-along, including RTL text.
fn append_chunk_counter(line: &mut String, status: &Value) {
    if let Some(total) = status["chunk_total"].as_u64().filter(|total| *total > 0) {
        let index = status["chunk"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(1)
            .min(total);
        line.push_str(&format!(" · \u{2066}{index}/{total}\u{2069}"));
    }
}

/// The HUD renders live backend state. It never queues completed phases merely
/// to keep them visible, and never includes source text when privacy is enabled.
pub fn activity_text(
    status: &Value,
    locale: crate::localization::Locale,
    hide_text: bool,
) -> String {
    ["activity", "ocr_activity"]
        .into_iter()
        .filter_map(|name| feature_activity_text(status, name, locale, hide_text))
        .collect::<Vec<_>>()
        .join("\n")
}

fn feature_activity_text(
    status: &Value,
    name: &str,
    locale: crate::localization::Locale,
    hide_text: bool,
) -> Option<String> {
    let activity = &status[name];
    let phase = activity["phase"].as_str().unwrap_or("idle");
    if matches!(phase, "idle" | "error") {
        return None;
    }
    let key = activity["message_id"].as_str().unwrap_or("");
    if !crate::localization::contains(key) {
        return None;
    }
    let icon = match phase {
        "detecting_language" => "🌐",
        "recognizing" | "selecting_region" => "🔍",
        "copying" | "acquiring_selection" => "📋",
        "paused" => "⏸️",
        _ => "🔊",
    };
    let mut line = format!(
        "{icon} {}",
        crate::localization::translate(locale, key, &[])
    );
    let spoken = (name == "activity" && matches!(phase, "reading" | "paused") && !hide_text)
        .then(|| status["chunk_text"].as_str())
        .flatten()
        .filter(|text| !text.trim().is_empty());
    if let Some(text) = spoken {
        // Isolate user prose from the overlay's UI direction and progress count.
        let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut preview: String = normalized.chars().take(240).collect();
        if normalized.chars().count() > 240 {
            preview.push('…');
        }
        line = format!("{icon} \u{2068}{preview}\u{2069}");
    }
    if let Some(language) = activity["language"].as_str().filter(|_| {
        spoken.is_none()
            && !matches!(
                phase,
                "detecting_language" | "selecting_region" | "acquiring_selection"
            )
    }) {
        let code = reader_core::routing::primary(language);
        let key = format!("reader.language.{code}");
        let label = if crate::localization::contains(&key) {
            crate::localization::translate(locale, &key, &[])
        } else {
            code
        };
        line.push_str(&format!(" · {label}"));
    }
    if name == "activity" && matches!(phase, "reading" | "playing" | "paused") {
        append_chunk_counter(&mut line, status);
    }
    Some(line)
}

/// How loud the computer's voice is while it is heard: read aloud, or from the typing box while
/// that is not in front.
pub fn voice_loudness(status: &Value) -> Option<f32> {
    [Some(status), box_behind(status)]
        .into_iter()
        .flatten()
        .filter(|status| {
            matches!(
                status["activity"]["phase"].as_str(),
                Some("reading" | "playing")
            )
        })
        .map(|status| status["level"].as_f64().unwrap_or_default() as f32)
        .reduce(f32::max)
}

/// What the typing box says, unless it is in front and shows that itself.
fn box_behind(status: &Value) -> Option<&Value> {
    status
        .get("say")
        .filter(|say| !say.is_null() && status["say_watched"] != true)
}

/// Compose the local progress HUD so a transient notice never hides ongoing work.
/// Notification privacy applies to system notices separately from this local HUD.
pub fn hud_text(
    status: &Value,
    locale: crate::localization::Locale,
    now_ms: u64,
) -> (String, bool) {
    let mut lines = Vec::new();
    let state = status["state"].as_str();
    let playing_or_paused = matches!(
        status["activity"]["phase"].as_str(),
        Some("reading" | "playing" | "paused")
    );
    let current_text = status["chunk_text"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            status["sentence_text"]
                .as_str()
                .filter(|text| !text.trim().is_empty())
        })
        .filter(|_| matches!(state, Some("reading" | "preparing" | "paused")));
    if let Some(current_text) = current_text {
        let icon = if state == Some("paused") {
            "⏸️"
        } else {
            "🔊"
        };
        let mut line = format!(
            "{icon} \u{2068}{}\u{2069}",
            current_text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        );
        append_chunk_counter(&mut line, status);
        lines.push(line);
    }
    if current_text.is_none() || !playing_or_paused {
        if let Some(activity) = feature_activity_text(status, "activity", locale, false) {
            lines.push(activity);
        } else if status["read_pending"] == true
            || state == Some("preparing")
            || (current_text.is_none() && state == Some("reading"))
        {
            lines.push(format!(
                "🔊 {}",
                crate::localization::translate(locale, "reader.preparing", &[])
            ));
        }
    }
    let copy_selecting = status["ocr_activity"]["phase"] == "selecting_region";
    if let Some(ocr) =
        feature_activity_text(status, "ocr_activity", locale, false).filter(|_| !copy_selecting)
    {
        lines.push(ocr);
    }
    if status["read_along_active"] == true {
        if let Some(phase) = status["next_page_activity"]["phase"].as_str() {
            let label = match phase {
                "advancing" => "reader.next.advancing",
                "waiting" => "reader.next.waiting",
                "capturing" => "reader.next.capturing",
                "ocr" => "reader.next.ocr",
                "tts" => "reader.next.tts",
                "ready" => "reader.next.ready",
                _ => "reader.next.preparing",
            };
            let mut line = format!("📄 {}", crate::localization::translate(locale, label, &[]));
            if phase == "waiting" {
                let milliseconds = status["next_page_activity"]["wait_remaining_ms"]
                    .as_u64()
                    .unwrap_or(0);
                line.push_str(&format!(" · {:.1}s", milliseconds as f64 / 1000.0));
            }
            lines.push(line);
        }
    }
    let notice = status["notice_text"].as_str().filter(|s| !s.is_empty());
    let copy_preview = status["notice_preview"].as_str().filter(|text| {
        !text.is_empty() && matches!(notice, Some("Text copied" | "reader.ocr_clipboard_failed"))
    });
    if let Some(preview) = copy_preview {
        lines.push(format!("📋 \u{2068}{preview}\u{2069}"));
    }
    if let Some(notice) = notice.filter(|notice| *notice != "Text copied" || copy_preview.is_none())
    {
        if let Some(attempt) = notice.strip_prefix("Read-along retry ") {
            lines.push(format!(
                "⟳ {}",
                crate::localization::translate(locale, "reader.retrying", &[("attempt", attempt)])
            ));
        } else if notice == "Read-along waiting for selected window" {
            lines.push(format!(
                "⏳ {}",
                crate::localization::translate(locale, "reader.waitWindow", &[])
            ));
        } else {
            let stopped = notice.strip_prefix("Read-along stopped: ");
            let (icon, key) = match stopped.unwrap_or(notice) {
                "reader.clipboard_replaced" => ("📋", "reader.clipboard_replaced"),
                "Text copied" => ("📋", "reader.copied"),
                "reader.ocr_empty" => ("🔍", "reader.ocr_empty"),
                "reader.nothing_selected" => ("🔍", "reader.nothing_selected"),
                id if crate::localization::contains(id) => ("⚠️", id),
                value if value.starts_with("Clipboard listening enabled") => {
                    ("📋", "reader.listening")
                }
                value if value.starts_with("Clipboard listening disabled") => {
                    ("📋", "reader.listenerOff")
                }
                _ => ("⚠️", "reader.failed"),
            };
            lines.push(format!(
                "{icon} {}",
                crate::localization::translate(locale, key, &[])
            ));
            if stopped.is_some() {
                lines.push(crate::localization::translate(locale, "reader.go_on", &[]));
            }
        }
    }
    let models = model_events_text(status, locale, now_ms);
    if !models.is_empty() && !copy_selecting {
        lines.push(models);
    }
    if let Some(say) = box_behind(status) {
        let (text, _) = hud_text(say, locale, now_ms);
        lines.extend((!text.is_empty()).then_some(text));
    }
    let active = copy_selecting || !lines.is_empty();
    (lines.join("\n"), active)
}

pub fn shortcut_hints_enabled(status: &Value, configured: bool) -> bool {
    configured && status["read_along_active"] != true
}

pub fn model_event_text(event: &Value, locale: crate::localization::Locale) -> String {
    let feature = event["feature"].as_str().unwrap_or("");
    let state = event["event"].as_str().unwrap_or("");
    let key = format!("reader.model.{feature}.{state}");
    if !crate::localization::contains(&key) {
        return String::new();
    }
    let language = event["language"].as_str().unwrap_or("");
    let code = reader_core::routing::primary(language);
    let language_key = format!("reader.language.{code}");
    let language = if crate::localization::contains(&language_key) {
        crate::localization::translate(locale, &language_key, &[])
    } else {
        String::new()
    };
    let text = crate::localization::translate(locale, &key, &[("language", &language)])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.trim_start_matches('·').trim();
    // Without a language the sentence starts with its second word.
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Show only the latest lifecycle state for each feature and model.
pub fn model_events_text(
    status: &Value,
    locale: crate::localization::Locale,
    now_ms: u64,
) -> String {
    let mut latest = std::collections::BTreeMap::new();
    if let Some(events) = status["model_events"].as_array() {
        for event in events {
            let key = (
                event["feature"].as_str().unwrap_or(""),
                event["model"].as_str().unwrap_or(""),
            );
            let sequence = event["sequence"].as_u64().unwrap_or(0);
            if latest
                .get(&key)
                .is_none_or(|old: &&Value| old["sequence"].as_u64().unwrap_or(0) <= sequence)
            {
                latest.insert(key, event);
            }
        }
    }
    let mut events = latest.into_values().collect::<Vec<_>>();
    events.sort_by_key(|event| std::cmp::Reverse(event["sequence"].as_u64().unwrap_or(0)));
    events
        .into_iter()
        .filter(|event| {
            let loading = event["event"] == "loading";
            let duplicate_voice = loading
                && event["feature"] == "tts"
                && status["activity"]["phase"] == "loading_voice"
                && event["model"].as_str().is_some_and(|model| {
                    !model.is_empty() && status["activity"]["model"].as_str() == Some(model)
                });
            !duplicate_voice
                && (loading
                    || now_ms.saturating_sub(event["happened_unix_ms"].as_u64().unwrap_or(0))
                        < 3000)
        })
        .map(|event| model_event_text(event, locale))
        .filter(|text| !text.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod hud_formatter_tests {
    use super::{activity_text, model_event_text, model_events_text};
    use crate::localization::Locale;
    use serde_json::json;

    #[test]
    fn a_sentence_is_changed_in_its_place_and_can_come_back() {
        use crate::reader::change_phrase;
        let mut all = ["one", "two", "three"].map(str::to_owned).to_vec();
        assert_eq!(change_phrase(&mut all, "two", " 2 ", None), 1);
        assert_eq!(all, ["one", "2", "three"]);
        let place = change_phrase(&mut all, "2", "", None);
        assert_eq!((all.join(" "), place), ("one three".into(), 1));
        change_phrase(&mut all, "", "2", Some(place));
        assert_eq!(all, ["one", "2", "three"]);
        // Never the same sentence twice, and nothing else goes when it is not there any more.
        change_phrase(&mut all, "2", "three", None);
        assert_eq!(all, ["one", "three"]);
        change_phrase(&mut all, "gone", "new", None);
        change_phrase(&mut all, "", "one", None);
        change_phrase(&mut all, "gone", "", None);
        assert_eq!(all, ["one", "three", "new"]);
    }

    #[test]
    fn latest_model_events_are_distinct_and_do_not_repeat_current_voice_loading() {
        let mut status = json!({
            "activity": {"phase": "loading_voice", "model": "kokoro"},
            "model_events": [
                {"sequence": 1, "happened_unix_ms": 100, "feature": "tts", "model": "kokoro", "event": "loading"},
                {"sequence": 2, "happened_unix_ms": 101, "feature": "ocr", "model": "paddle-ar-en", "language": "ar", "event": "loading"},
                {"sequence": 3, "happened_unix_ms": 102, "feature": "tts", "model": "supertonic3", "language": "en", "event": "loading"}
            ]
        });
        let text = model_events_text(&status, Locale::En, 103);
        assert!(!text.contains("Kokoro"));
        assert!(
            text.contains("English voice is loading") && text.contains("Arabic OCR is loading")
        );
        assert!(!text.contains("Supertonic") && !text.contains("Paddle"));
        status["model_events"].as_array_mut().unwrap().push(json!(
            {"sequence": 4, "happened_unix_ms": 103, "feature": "ocr", "model": "paddle-ar-en", "language": "ar", "event": "loaded"}
        ));
        let text = model_events_text(&status, Locale::En, 104);
        assert!(text.contains("Arabic OCR is ready"));
        assert!(!text.contains("Arabic OCR is loading"));
    }

    #[test]
    fn lifecycle_notices_use_route_language_and_never_identifiers() {
        let event = json!({"feature": "tts", "model": "secret-model", "runtime": "cuda", "language": "ar-SA", "event": "loaded"});
        assert_eq!(
            model_event_text(&event, Locale::En),
            "Arabic voice is ready"
        );
        assert_eq!(model_event_text(&event, Locale::Ar), "العربية · الصوت جاهز");
        let unknown = json!({"feature": "ocr", "model": "secret-model", "language": "auto", "event": "loading"});
        assert_eq!(model_event_text(&unknown, Locale::En), "OCR is loading…");
    }

    #[test]
    fn the_typing_box_is_in_the_tooltip_only_while_it_is_not_in_front() {
        let speaking = |text: &str, level: f32| {
            json!({"state":"reading","chunk_text":text,"chunk":0,"chunk_total":2,"level":level,
                "activity":{"phase":"reading","message_id":"reader.phase.reading"}})
        };
        let mut status = json!({"state":"idle","activity":{"phase":"idle"},"level":0.0});
        assert_eq!(super::voice_loudness(&status), None);
        status["say"] = speaking("One moment.", 0.5);
        assert!(super::hud_text(&status, Locale::En, 0)
            .0
            .contains("One moment."));
        assert_eq!(super::voice_loudness(&status), Some(0.5));
        status["say_watched"] = json!(true);
        assert_eq!(
            super::hud_text(&status, Locale::En, 0),
            (String::new(), false)
        );
        assert_eq!(super::voice_loudness(&status), None);
        // Reading aloud shows its own bars, and a pause is silent.
        let mut reading = speaking("A page.", 0.2);
        assert!(super::voice_loudness(&reading).is_some());
        reading["activity"]["phase"] = json!("paused");
        assert_eq!(super::voice_loudness(&reading), None);
    }

    #[test]
    fn read_along_wait_and_failure_show_the_actual_reason() {
        let waiting = json!({"notice_text":"Read-along waiting for selected window"});
        let text = super::hud_text(&waiting, Locale::En, 0).0;
        assert!(text.contains("Go back to the window you were reading"));
        assert!(!text.contains("Reading failed"));
        let failed = json!({"notice_text":"Read-along stopped: reader.ocr_empty"});
        let text = super::hud_text(&failed, Locale::En, 0).0;
        assert!(text.contains("There is no text there"), "{text}");
        assert!(text.contains("Repeat the last action"), "{text}");
        for locale in [Locale::En, Locale::Ar] {
            let silent = json!({"notice_text":"reader.nothing_selected"});
            let text = super::hud_text(&silent, locale, 0).0;
            let words = crate::localization::translate(locale, "reader.nothing_selected", &[]);
            assert!(text.contains(&words), "{text}");
        }
    }

    #[test]
    fn reading_shows_current_prepared_passage_instead_of_generic_phase() {
        let mut status = json!({"activity":{"phase":"reading","message_id":"reader.phase.reading","language":"ar"},"chunk_text":"هذا نص مقروء 123","chunk":0,"chunk_total":2});
        let text = activity_text(&status, Locale::Ar, false);
        assert!(text.contains("\u{2068}هذا نص مقروء 123\u{2069}"));
        assert!(!text.contains(&crate::localization::translate(
            Locale::Ar,
            "reader.phase.reading",
            &[]
        )));
        status["chunk_text"] = json!("The next prepared passage.");
        let next = activity_text(&status, Locale::En, false);
        assert!(next.contains("The next prepared passage."));
        assert!(!next.contains("هذا نص"));
        status["chunk_text"] = json!("");
        assert!(activity_text(&status, Locale::En, false).contains("Reading"));
    }
    #[test]
    fn copy_tooltip_shows_recognized_text_and_distinguishes_delivery_failure() {
        let mut status = json!({
            "notice_text": "Text copied",
            "notice_preview": "مرحبا from the screen",
        });
        let (text, active) = super::hud_text(&status, Locale::En, 0);
        assert!(active && text.contains("مرحبا from the screen"));
        assert!(!text.contains("Text copied"));
        status["notice_text"] = json!("reader.ocr_clipboard_failed");
        let text = super::hud_text(&status, Locale::En, 0).0;
        assert!(text.contains("مرحبا from the screen"));
        assert!(text.contains("Could not copy the text"));
        status["notice_text"] = json!("reader.ocr_empty");
        let text = super::hud_text(&status, Locale::En, 0).0;
        assert!(text.contains("There is no text there"));
        assert!(!text.contains("مرحبا from the screen"));
    }

    #[test]
    fn clipboard_notice_does_not_replace_spoken_passage() {
        let status = json!({"state":"reading","activity":{"phase":"reading","message_id":"reader.phase.reading"},"chunk_text":"Current prepared passage.","notice_text":"reader.clipboard_replaced"});
        let (text, active) = super::hud_text(&status, Locale::En, 0);
        assert!(active);
        assert!(text.contains("Current prepared passage."));
        assert!(text.contains(&crate::localization::translate(
            Locale::En,
            "reader.clipboard_replaced",
            &[]
        )));
        let (text, active) = super::hud_text(&json!({"state":"idle"}), Locale::En, 0);
        assert!(!active && text.is_empty());
    }

    #[test]
    fn screen_copy_progress_remains_visible_during_speech() {
        let status = json!({
            "state": "reading",
            "chunk_text": "The current passage.",
            "ocr_activity": {"phase":"recognizing", "message_id":"reader.phase.recognizing"},
        });
        let (text, active) = super::hud_text(&status, Locale::En, 0);
        assert!(active);
        assert!(text.contains("The current passage."));
        assert!(text.contains("Getting the text"));
        assert!(!text.contains("Text copied"));
    }

    #[test]
    fn screen_copy_selection_keeps_hud_warm_without_showing_it() {
        let status = json!({
            "ocr_activity": {"phase":"selecting_region", "message_id":"reader.phase.selecting_region"},
        });
        assert_eq!(
            super::hud_text(&status, Locale::En, 0),
            (String::new(), true)
        );
    }
    #[test]
    fn normal_and_read_along_huds_share_visible_chunk_progress() {
        for read_along in [false, true] {
            let mut status = json!({"state":"reading","activity":{"phase":"playing","message_id":"idle"},"chunk_text":"Current passage","chunk":0,"chunk_total":6,"read_along_active":read_along,"next_page_activity":{"phase":"ocr"}});
            let first = super::hud_text(&status, Locale::En, 0).0;
            assert!(first.contains("1/6"), "{first}");
            status["chunk"] = json!(4);
            let next = super::hud_text(&status, Locale::Ar, 0).0;
            assert!(next.contains("5/6"), "{next}");
            assert_eq!(next.matches("5/6").count(), 1);
        }
    }
    #[test]
    fn hud_keeps_simple_progress_when_buffer_metrics_are_available() {
        let status = json!({"state":"reading","chunk_text":"Current passage","chunk":0,"chunk_total":6,"read_along_active":true,"chunks_ready_ahead":2,"next_page_activity":{"phase":"ready","generated_chunks":2,"chunk_total":8}});
        let text = super::hud_text(&status, Locale::En, 0).0;
        assert!(text.contains("1/6") && !text.contains("[1/6]"), "{text}");
        assert!(text.contains("Next page · ready"), "{text}");
        assert!(!text.contains("queued") && !text.contains("2/8"), "{text}");
    }
    #[test]
    fn a_failure_is_told_once() {
        let untold = anyhow::anyhow!("the Reader did not answer");
        assert!(crate::reader::untold_reason(&untold).is_some());
        let told = anyhow::Error::from(crate::common::service_client::Told("No voice".into()));
        assert!(crate::reader::untold_reason(&told).is_none());
        assert!(crate::reader::untold_reason(&anyhow::anyhow!("canceled")).is_none());
    }
    #[test]
    fn retry_notice_displays_attempt_without_failure_label() {
        let text = super::hud_text(
            &json!({"notice_text":"Read-along retry 3/5"}),
            Locale::En,
            0,
        )
        .0;
        assert!(text.contains("Trying again (3/5"), "{text}");
        assert!(!text.contains("Reading failed"));
    }
    #[test]
    fn settling_hud_shows_remaining_wait_instead_of_capturing() {
        let status = json!({"state":"reading","chunk_text":"Current passage","chunk":1,"chunk_total":6,"read_along_active":true,"next_page_activity":{"phase":"waiting","wait_remaining_ms":1250}});
        let text = super::hud_text(&status, Locale::En, 0).0;
        assert!(text.contains("2/6") && !text.contains("[2/6]"));
        assert!(text.contains("waiting") && text.contains("1.2s"), "{text}");
        assert!(!text.contains("capturing"));
    }
    #[test]
    fn reading_hud_keeps_model_progress_below_the_passage() {
        let mut status = json!({
            "state": "preparing",
            "chunk_text": "The selected passage.",
            "activity": {
                "phase": "loading_voice", "message_id": "reader.phase.loading_voice",
                "model": "kokoro", "language": "en"
            },
            "model_events": [
                {"sequence": 1, "happened_unix_ms": 100, "feature": "tts", "model": "kokoro", "language": "en", "event": "loading"}
            ]
        });
        let (text, active) = super::hud_text(&status, Locale::En, 100);
        assert!(active);
        let lines = text.lines().collect::<Vec<_>>();
        assert!(lines[0].contains("The selected passage."), "{text}");
        assert_eq!(lines.get(1).copied(), Some("🔊 Loading voice… · English"));
        assert_eq!(lines.len(), 2, "{text}");

        // The worker publishes its device as soon as the model is ready, before audio arrives.
        status["state"] = json!("reading");
        status["activity"]["phase"] = json!("synthesizing");
        status["activity"]["message_id"] = json!("reader.phase.synthesizing");
        status["model_events"][0]["event"] = json!("loaded");
        let text = super::hud_text(&status, Locale::En, 101).0;
        assert_eq!(text.lines().nth(1), Some("🔊 Generating audio… · English"));
        assert_eq!(text.lines().nth(2), Some("English voice is ready"));

        status["state"] = json!("preparing");
        status["activity"] = json!({"phase": "idle"});
        let text = super::hud_text(&status, Locale::En, 3100).0;
        assert_eq!(text.lines().nth(1), Some("🔊 Getting ready…"));
    }

    #[test]
    fn reading_hud_keeps_background_ocr_and_read_along_progress() {
        let status = json!({
            "state": "reading",
            "chunk_text": "Text from the current page.",
            "activity": {"phase": "playing", "message_id": "reader.phase.playing"},
            "ocr_activity": {"phase": "recognizing", "message_id": "reader.phase.recognizing"},
            "read_along_active": true,
            "next_page_activity": {"phase": "tts"},
            "model_events": [
                {"sequence": 1, "happened_unix_ms": 100, "feature": "ocr", "model": "paddle-ar-en", "language": "en", "event": "loaded"}
            ]
        });
        let text = super::hud_text(&status, Locale::En, 100).0;
        assert!(text
            .lines()
            .next()
            .unwrap()
            .contains("Text from the current page."));
        assert_eq!(text.lines().nth(1), Some("🔍 Getting the text…"));
        assert!(text.lines().nth(2).unwrap().starts_with("📄 Next page"));
        assert_eq!(text.lines().nth(3), Some("English OCR is ready"));
    }

    #[test]
    fn reading_falls_back_to_current_sentence_when_activity_metadata_is_stale() {
        let status = json!({"state":"reading","activity":{"phase":"idle","message_id":"idle"},"chunk_text":"Audio is playing now.","read_along_active":true,"next_page_activity":{"phase":"ocr"}});
        let (text, active) = super::hud_text(&status, Locale::En, 0);
        assert!(active);
        assert!(text.contains("Audio is playing now."));
        assert!(text.contains("Next page · getting the text"));
        assert!(!text.contains("Preparing"));
        assert!(!super::shortcut_hints_enabled(&status, true));
        assert!(super::shortcut_hints_enabled(
            &json!({"read_along_active":false}),
            true
        ));
    }
    #[test]
    fn reading_hides_source_text_when_privacy_is_enabled() {
        let status = json!({"activity": {"phase": "reading", "message_id": "reader.phase.reading", "model": "kokoro", "language": "en"}, "device": "CUDA verified", "chunk": 1, "chunk_total": 3, "chunk_text": "private source"});
        let hidden = activity_text(&status, Locale::En, true);
        assert!(!hidden.contains("private source"));
        assert!(hidden.contains("English") && hidden.contains("2/3"));
        assert!(!hidden.contains("Kokoro"));
        assert!(!hidden.contains("GPU") && !hidden.contains("CPU"));
        assert!(activity_text(&status, Locale::En, false).contains("private source"));
    }
}
pub fn pause_for_dictation() -> Result<()> {
    #[cfg(unix)]
    {
        let Ok(mut stream) = reader_core::local_ipc::connect(&data_dir()) else {
            return Ok(());
        };
        stream.set_write_timeout(Some(Duration::from_millis(150)))?;
        reader_core::wire::write_json_frame(&mut stream, &json!({"op":"action","action":"pause"}))?;
    }
    #[cfg(windows)]
    {
        if status().is_some_and(|s| s["state"].as_str() == Some("reading")) {
            let _ = command(&["pause"]);
        }
    }
    Ok(())
}
/// How a process that shows it in its own way tells of a missing model or language.
pub static WARN: std::sync::OnceLock<Warn> = std::sync::OnceLock::new();
pub type Warn = Box<dyn Fn(&str) + Send + Sync>;

/// What to tell the user about an action that did not start. Nothing when they know already,
/// or stopped it themselves.
pub fn untold_reason(error: &anyhow::Error) -> Option<String> {
    if Told::is(error) {
        return None;
    }
    reader_core::trouble::of_reading(&format!("{error:#}")).map(crate::localization::tr)
}

fn preflight(name: &str) -> Result<bool> {
    use reader_core::routing::{Feature, SelectionMode};
    let config = match name {
        "say" => load()?.for_say(),
        "live_talk" => load()?.for_live_talk(),
        _ => load()?,
    };
    let features: &[Feature] = match name {
        "copy_region" => &[Feature::Ocr],
        "read_region" | "read_along" => &[Feature::Ocr, Feature::Tts],
        "read_text" | "read_selection" | "read_clipboard" | "listen_clipboard" | "say"
        | "live_talk" => &[Feature::Tts],
        _ => return Ok(true),
    };
    let keyboard = if features.iter().any(|f| match f {
        Feature::Tts => config.speech.selection.mode == SelectionMode::FollowKeyboard,
        Feature::Ocr => config.ocr.selection.mode == SelectionMode::FollowKeyboard,
        _ => false,
    }) {
        crate::capture::input_language::active_keyboard_language().ok()
    } else {
        None
    };
    for feature in features {
        let (selection, local) = match feature {
            Feature::Tts => (
                &config.speech.selection,
                matches!(
                    config.speech.provider,
                    reader_core::SpeechProvider::LocalKokoro
                        | reader_core::SpeechProvider::LocalSupertonic
                ),
            ),
            _ => (
                &config.ocr.selection,
                matches!(config.ocr.provider, reader_core::OcrProvider::LocalPaddle),
            ),
        };
        if !local {
            continue;
        }
        if *feature == Feature::Tts && selection.mode == SelectionMode::AutoDetect {
            let ready = selection.languages.values().any(|binding| {
                let mut single = selection.clone();
                single.mode = SelectionMode::SingleModel;
                single.single = binding.clone();
                reader_core::routing::resolve(&single, *feature, None, &crate::assets::root())
                    .is_ok()
            });
            if ready {
                continue;
            }
        }
        if reader_core::routing::resolve(
            selection,
            *feature,
            keyboard.as_deref(),
            &crate::assets::root(),
        )
        .is_err()
        {
            let binding = selection.binding(keyboard.as_deref());
            let registry = reader_core::routing::registry();
            let runtime = binding
                .runtime
                .as_ref()
                .and_then(|id| registry.runtimes.iter().find(|r| r.id == *id));
            let runtime_ready = runtime.is_some_and(|r| {
                reader_core::routing::runtime_installed(r, &crate::assets::root())
            });
            let model_ready = binding.model.as_ref().is_some_and(|id| {
                reader_core::routing::asset_installed(id, &crate::assets::root())
                    && registry
                        .models
                        .iter()
                        .find(|model| model.id == *id)
                        .is_some_and(|model| {
                            selection.mode != SelectionMode::FollowKeyboard
                                || keyboard.as_ref().is_some_and(|language| {
                                    model
                                        .languages
                                        .contains(&reader_core::routing::primary(language))
                                })
                        })
            });
            let config = crate::config::AppConfig::load()?;
            crate::localization::set_language(config.general.ui_language);
            let message = crate::modules::requirement_message(
                feature.id(),
                runtime_ready,
                model_ready,
                keyboard.as_deref(),
            );
            if std::env::var_os("SMALLTALKAI_NO_DESKTOP").is_some() {
                anyhow::bail!("{message}");
            }
            if let Some(warn) = WARN.get() {
                warn(&message);
                return Err(Told(message).into());
            }
            // The app has the only tooltip. Without the app the caller still gets the error.
            let told = crate::common::service_client::request(
                &crate::config::AppConfig::service_state_path(),
                crate::common::shell_protocol::ShellCommand::ShowNotice {
                    level: crate::common::shell_protocol::NoticeLevel::Warning,
                    text: message.clone(),
                },
                Duration::from_secs(2),
            );
            if told.is_ok() {
                return Err(Told(message).into());
            }
            anyhow::bail!("{message}");
        }
    }
    Ok(true)
}
pub fn action(name: &str, text: &str) -> Result<String> {
    if name.starts_with("phrase_") {
        let config = crate::config::AppConfig::load()?;
        // Its keys may be pressed just after it was removed.
        if let Some(phrase) = crate::shortcuts::phrase_of(&config, name) {
            say(&phrase)?;
        }
        return Ok(String::new());
    }
    preflight(name)?;
    if matches!(
        name,
        "pause" | "resume" | "unload" | "shutdown" | "server_stop"
    ) && status().is_none()
    {
        return Ok("Stopped".into());
    }
    anyhow::ensure!(text.len() <= 1024 * 1024, "Reading text exceeds 1 MiB");
    if name == "read_text" {
        return command_input(&["read-text"], Some(text.as_bytes()));
    }
    let args: &[&str] = match name {
        "read_selection" => &["read-selection"],
        "read_clipboard" => &["read-clipboard"],
        "read_region" => &["read-region"],
        "copy_region" => &["copy-region"],
        "listen_clipboard" => &["listen-clipboard"],
        "read_along" => &["read-along"],
        // The bounded helper handles both a silent Reader and a missing one.
        "stop" => &["stop"],
        "pause" => &["pause"],
        "resume" => &["resume"],
        "next" => &["next-sentence"],
        "previous" => &["previous-sentence"],
        "replay" => &["replay-sentence"],
        "repeat" => &["repeat"],
        "unload" => &["unload-now"],
        "shortcuts" => &["configure-shortcuts"],
        "server_start" => &["server-start"],
        "server_stop" => &["server-stop"],
        "shutdown" => &["shutdown"],
        _ => anyhow::bail!("Unknown reading action"),
    };
    command(args)
}
pub fn state() -> Result<Value> {
    let config = load()?;
    Ok(json!({"config":config,"status":status(),
        "stt_key_saved":crate::cleanup::secrets::stt_api_key().ok().flatten().is_some(),
        "speech_key_saved":reader_core::secrets::speech_key().ok().flatten().is_some(),
        "ocr_key_saved":reader_core::secrets::ocr_key().ok().flatten().is_some()}))
}

/// Media operations are clients of existing services and never load native models.
#[derive(Default)]
pub struct ConfiguredBackend {
    transcriber: crate::capture_cli::Transcriber,
}
impl ConfiguredBackend {
    pub fn poll_idle(&mut self) -> Result<()> {
        self.transcriber.shutdown_if_idle()
    }
}
impl crate::cli::Backend for ConfiguredBackend {
    fn saved_transcription_mode(&self) -> Result<reader_core::processing::ProcessingMode> {
        Ok(crate::config::AppConfig::load()?.speech.processing_mode)
    }
    fn transcribe_wav(
        &mut self,
        wav: &std::path::Path,
        language: Option<&str>,
    ) -> Result<crate::transcript::Transcript> {
        self.transcriber.transcribe(wav, language)
    }
    fn speak_text(
        &mut self,
        text: &str,
        output: Option<&std::path::Path>,
        options: &ReadOptions,
    ) -> Result<()> {
        if let Some(output) = output {
            let directory = data_dir().join("cli");
            std::fs::create_dir_all(&directory)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
            }
            let input = directory.join(format!("{}.txt", rand::random::<u64>()));
            std::fs::write(&input, text)?;
            let output = if output.is_absolute() {
                output.to_path_buf()
            } else {
                std::env::current_dir()?.join(output)
            };
            let mut request = json!(options);
            request["op"] = json!("render_file");
            request["input"] = json!(input);
            request["output"] = json!(output);
            let result = local_request(request);
            let _ = std::fs::remove_file(input);
            result?;
        } else {
            command(&["ensure"])?;
            read_in_background(text, options)?;
        }
        Ok(())
    }
    fn ocr_image(&mut self, image: &std::path::Path) -> Result<String> {
        let path = image.canonicalize()?;
        let response = local_request(json!({"op":"ocr_file","path":path}))?;
        Ok(response["message"]
            .as_str()
            .context("OCR returned no text")?
            .to_owned())
    }
}
fn local_request(request: Value) -> Result<Value> {
    command(&["ensure"])?;
    let mut stream = reader_core::local_ipc::connect(&data_dir())?;
    #[cfg(unix)]
    {
        stream.set_read_timeout(Some(Duration::from_secs(600)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    }
    reader_core::wire::write_json_frame(&mut stream, &request)?;
    let reply: Value = reader_core::wire::read_json_frame(&mut stream)?;
    anyhow::ensure!(
        reply["ok"].as_bool() == Some(true),
        "{}",
        reply["message"].as_str().unwrap_or("Reader request failed")
    );
    Ok(reply)
}

/// Cancellable local desktop input; deliberately unavailable on the HTTP server.
#[cfg(target_os = "linux")]
pub fn desktop_input(action: Value, current: &impl Fn() -> bool) -> Result<()> {
    anyhow::ensure!(current(), "dictation superseded before input");
    let id = uuid::Uuid::new_v4().to_string();
    let request_id = id.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(local_request(
            json!({"op":"input","id":request_id,"action":action}),
        ));
    });
    loop {
        if !current() {
            std::thread::spawn(move || {
                let _ = local_request(json!({"op":"cancel_input","id":id}));
            });
            anyhow::bail!("dictation superseded; input may be partially delivered");
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => return result.map(|_| ()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => anyhow::bail!("desktop input controller stopped"),
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn desktop_input(_action: Value, _current: &impl Fn() -> bool) -> Result<()> {
    anyhow::bail!("desktop portal input is only available on Linux")
}

/// Only metadata is shared between dictation and reading; repeat payloads stay
/// in their owning process's RAM.
pub fn reader_action_is_newer(status: Option<&Value>, dictation_at_ms: u64) -> bool {
    status
        .and_then(|value| value["last_action_at_ms"].as_u64())
        .is_some_and(|at| at > dictation_at_ms)
}
pub fn repeat_if_newer(dictation_at_ms: u64) -> Result<bool> {
    if reader_action_is_newer(status().as_ref(), dictation_at_ms) {
        action("repeat", "")?;
        return Ok(true);
    }
    Ok(false)
}
/// A reading shortcut. "repeat_if_newer" repeats the reading only if it is more recent
/// than the last dictation, which the shell repeats itself.
pub fn shell_action(
    name: &str,
    since_ms: u64,
) -> Result<crate::common::shell_protocol::ShellResponse> {
    let message = if name != "repeat_if_newer" {
        action(name, "")?
    } else if repeat_if_newer(since_ms)? {
        "reader_repeated".into()
    } else {
        "dictation".into()
    };
    Ok(crate::common::shell_protocol::ShellResponse::ok(message))
}
#[cfg(test)]
mod repeat_tests {
    #[test]
    fn repeat_chooses_latest_action_without_loading_a_payload() {
        use serde_json::json;
        assert!(!super::reader_action_is_newer(None, 10));
        assert!(!super::reader_action_is_newer(Some(&json!({})), 10));
        assert!(!super::reader_action_is_newer(
            Some(&json!({"last_action_at_ms":9})),
            10
        ));
        assert!(!super::reader_action_is_newer(
            Some(&json!({"last_action_at_ms":10})),
            10
        ));
        assert!(super::reader_action_is_newer(
            Some(&json!({"last_action_at_ms":11})),
            10
        ));
    }
}
