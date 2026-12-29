use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use smalltalkai::common::line_codec::{escape_field, unescape_field};
use smalltalkai::common::service_client::ServiceClient;
use smalltalkai::common::service_command::{render_response, ServiceCommand};
use smalltalkai::common::shell_protocol::{ShellCommand, ShellResponse};
use smalltalkai::config::{
    replace_file_atomic, unique_atomic_temp_path, AppConfig, CapsLockBehavior, InferenceDevice,
    LogLevel, RecordingMode, ShortcutHintMode, TextDeliveryMode, UiTheme,
};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "smalltalkai-ctl",
    about = "Control SmallTalkAI from a terminal, a script or an AI agent"
)]
struct Args {
    /// Where another copy of the app publishes its address. Normally found by itself.
    #[arg(long, hide = true)]
    state_file: Option<PathBuf>,
    #[arg(long, hide = true)]
    token: Option<String>,
    /// Write the answer of a command for the running app to this file.
    #[arg(long, hide = true)]
    output: Option<PathBuf>,
    #[command(subcommand)]
    command: CommandKind,
}
#[derive(Debug, Subcommand)]
enum CommandKind {
    #[command(flatten)]
    Administration(smalltalkai::admin::Command),
    /// Read text aloud, or turn a recording or a picture into text
    Media {
        #[command(subcommand)]
        command: smalltalkai::cli::MediaCommand,
    },
    /// Serve persistent file transcription requests over newline-delimited JSON.
    #[command(hide = true)]
    MediaServe,
    #[command(flatten)]
    Service(ServiceCommand),
    #[command(hide = true)]
    RememberDelivery {
        #[arg(long)]
        session_id: u64,
    },
    #[command(hide = true)]
    KeyboardLanguage,
    /// Read aloud: read_selection, read_clipboard, read_region, read_along, pause, resume, stop or repeat
    ReaderAction {
        action: String,
        #[arg(long, default_value_t = 0, hide = true)]
        since_ms: u64,
    },
    #[command(hide = true)]
    ConfigShow,
    #[command(hide = true)]
    ConfigSave {
        #[arg(long)]
        input: PathBuf,
    },
    #[command(hide = true)]
    ConfigReset,
}
fn main() {
    #[cfg(windows)]
    reader_core::local_ipc::prevent_stdio_handle_inheritance();
    let args = Args::parse();
    let output_path = args.output.clone();
    let result = match args.command {
        CommandKind::Administration(command) => {
            if let Err(error) = smalltalkai::admin::dispatch(command) {
                eprintln!("smalltalkai-ctl: {error:#}");
                std::process::exit(1);
            }
            return;
        }
        CommandKind::Media { command } => {
            if args.output.is_some() {
                eprintln!(
                    "smalltalkai-ctl: --output is only supported for shell protocol commands"
                );
                std::process::exit(2);
            }
            if let Err(error) = smalltalkai::cli::run_media(command) {
                eprintln!("smalltalkai-ctl: {error:#}");
                std::process::exit(1);
            }
            return;
        }
        CommandKind::MediaServe => {
            if args.output.is_some() {
                eprintln!("smalltalkai-ctl: --output is not supported by media-serve");
                std::process::exit(2);
            }
            if let Err(error) = media_serve() {
                eprintln!("smalltalkai-ctl media-serve: {error:#}");
                std::process::exit(1);
            }
            return;
        }
        command => run(Args { command, ..args }),
    };
    let failed = !result.as_ref().is_ok_and(|response| response.ok);
    let body = match result {
        Ok(response) => render_response(response),
        Err(error) => format!(
            "status\terror\nmessage\t{}\n",
            escape_field(&format!("{error:#}"))
        ),
    };
    if let Some(path) = output_path {
        if let Err(error) = write_atomic(&path, &body) {
            eprintln!(
                "smalltalkai-ctl failed to write {}: {error:#}",
                path.display()
            );
            std::process::exit(2);
        }
    } else {
        print!("{body}");
        // With a file, the answer in it tells. Everybody else looks at the exit code.
        if failed {
            std::process::exit(1);
        }
    }
}

fn media_serve() -> Result<()> {
    let stdout = std::io::stdout();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut input = BufReader::new(stdin.lock());
        loop {
            let mut line = String::new();
            match input.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line.len() <= 64 * 1024 => {
                    if send.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Ok(_) => {
                    let _ = send.send(Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "media request exceeds 64 KiB",
                    )));
                    break;
                }
                Err(error) => {
                    let _ = send.send(Err(error));
                    break;
                }
            }
        }
    });
    let mut output = stdout.lock();
    let mut backend = smalltalkai::reader::ConfiguredBackend::default();
    loop {
        let line = match receive.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => line?,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                backend.poll_idle()?;
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let response = (|| -> Result<serde_json::Value> {
            let request: serde_json::Value = serde_json::from_str(&line)?;
            let path = request
                .get("path")
                .and_then(serde_json::Value::as_str)
                .context("request path is missing")?;
            let language = request.get("language").and_then(serde_json::Value::as_str);
            let mode = serde_json::from_value(request["processing_mode"].clone())?;
            let streaming = request["stream"].as_bool() == Some(true);
            let mut first = true;
            let format = request["response_format"].as_str().unwrap_or("json");
            let said = smalltalkai::cli::transcribe_file(
                &mut backend,
                Path::new(path),
                language,
                mode,
                |text, _, _| {
                    if streaming && !text.is_empty() {
                        let delta = if first {
                            text.to_owned()
                        } else {
                            format!(" {text}")
                        };
                        first = false;
                        serde_json::to_writer(&mut output, &serde_json::json!({"delta":delta}))?;
                        output.write_all(b"\n")?;
                        output.flush()?;
                    }
                    Ok(())
                },
            )?;
            use smalltalkai::transcript::Format;
            let format = match format {
                "srt" => Format::Srt,
                "vtt" => Format::Vtt,
                "text" => Format::Text,
                "verbose_json" => Format::Json,
                _ => return Ok(serde_json::json!({"text": said.text})),
            };
            let body = said
                .write(format)
                .context("captions need a speech model that gives times")?;
            Ok(serde_json::json!({"text": said.text, "body": body}))
        })();
        let frame = match response {
            Ok(value) => value,
            Err(error) => serde_json::json!({"error": format!("{error:#}")}),
        };
        serde_json::to_writer(&mut output, &frame)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

fn run(args: Args) -> Result<ShellResponse> {
    match &args.command {
        CommandKind::KeyboardLanguage => {
            let language = smalltalkai::capture::input_language::active_keyboard_language()?;
            return Ok(ShellResponse::ok(language));
        }
        CommandKind::ReaderAction { action, since_ms } => {
            return smalltalkai::reader::shell_action(action, *since_ms);
        }
        CommandKind::ConfigShow => return config_show(),
        CommandKind::ConfigSave { input } => return config_save(input),
        CommandKind::ConfigReset => {
            let _config_guard = smalltalkai::config::lock_config()?;
            AppConfig::default().save()?;
            return config_show();
        }
        _ => {}
    }
    let state_file = args
        .state_file
        .unwrap_or_else(AppConfig::service_state_path);
    let mut service = ServiceClient::connect(&state_file, args.token, Duration::from_secs(30))
        .context("could not reach SmallTalkAI; check that the app is running")?;
    match args.command {
        CommandKind::RememberDelivery { session_id } => {
            use std::io::Read;
            let mut text = String::new();
            std::io::stdin()
                .take(1024 * 1024 + 1)
                .read_to_string(&mut text)?;
            anyhow::ensure!(
                text.len() <= 1024 * 1024,
                "dictation exceeds retry cache limit"
            );
            service.request(ShellCommand::RememberDelivery { session_id, text })
        }
        CommandKind::Service(command) => service.request(command.into()),
        _ => unreachable!("local commands are handled before IPC"),
    }
}

fn config_show() -> Result<ShellResponse> {
    let config = AppConfig::load()?;
    let reader = &config.reading;
    let mut response = ShellResponse::ok("config");
    response.values.insert(
        "show_shortcuts_hotkey".into(),
        config.general.show_shortcuts_hotkey.clone(),
    );
    response.values.insert(
        "show_shortcuts_mode".into(),
        match config.general.show_shortcuts_mode {
            ShortcutHintMode::Hold => "hold",
            ShortcutHintMode::Press => "press",
        }
        .into(),
    );
    response.values.insert(
        "shortcut_reminders".into(),
        config.general.shortcut_reminders.to_string(),
    );
    response.values.insert(
        "retry_delivery_hotkey".into(),
        config.general.retry_delivery_hotkey.clone(),
    );
    response.values.insert(
        "preserve_clipboard".into(),
        config.output.preserve_clipboard.to_string(),
    );
    response
        .values
        .insert("hotkey_enabled".into(), config.general.enabled.to_string());
    response
        .values
        .insert("record_hotkey".into(), config.general.record_hotkey.clone());
    response.values.insert(
        "recording_mode".into(),
        match config.general.recording_mode {
            RecordingMode::Hold => "hold",
            RecordingMode::Toggle => "toggle",
        }
        .into(),
    );
    response.values.insert(
        "toggle_delivery_hotkey".into(),
        config.general.toggle_delivery_hotkey.clone(),
    );
    response
        .values
        .insert("cancel_hotkey".into(), config.general.cancel_hotkey.clone());
    response.values.insert(
        "toggle_cleanup_hotkey".into(),
        config.general.toggle_cleanup_hotkey.clone(),
    );
    response.values.insert(
        "subtitles_hotkey".into(),
        config.general.subtitles_hotkey.clone(),
    );
    response.values.insert(
        "subtitles_lock_hotkey".into(),
        config.general.subtitles_lock_hotkey.clone(),
    );
    response.values.insert(
        "live_talk_hotkey".into(),
        config.general.live_talk_hotkey.clone(),
    );
    response
        .values
        .insert("cleanup_enabled".into(), config.cleanup.enabled.to_string());
    response.values.insert(
        "capslock_behavior".into(),
        match config.general.capslock_behavior {
            CapsLockBehavior::PreserveTap => "preserve_tap",
            CapsLockBehavior::AlwaysOff => "always_off",
        }
        .into(),
    );
    response.values.insert(
        "audio_device_contains".into(),
        config.audio.preferred_device_id.clone(),
    );
    response
        .values
        .insert("audio_gain".into(), config.audio.gain.to_string());
    response.values.insert(
        "paced_typing_enabled".into(),
        config.output.paced_typing_enabled.to_string(),
    );
    response.values.insert(
        "typing_speed_wpm".into(),
        config.output.typing_speed_wpm.to_string(),
    );
    response.values.insert(
        "trailing_space".into(),
        config.output.trailing_space.to_string(),
    );
    response.values.insert(
        "text_delivery_mode".into(),
        config.output.delivery_mode.id().into(),
    );
    response.values.insert(
        "enabled_delivery_modes".into(),
        config
            .output
            .enabled_delivery_modes
            .iter()
            .map(|mode| mode.id())
            .collect::<Vec<_>>()
            .join(","),
    );
    response.values.insert(
        "smart_paste_rules".into(),
        config
            .output
            .ordered_smart_paste_rules()
            .map(|(identity, contains, mode)| {
                format!(
                    "{}\t{}\t{}",
                    if contains { "contains" } else { "exact" },
                    mode.id(),
                    identity.to_lowercase()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    );
    response.values.insert(
        "remove_punctuation".into(),
        config.output.remove_punctuation.to_string(),
    );
    response.values.insert(
        "lowercase_output".into(),
        config.output.lowercase.to_string(),
    );
    response.values.insert(
        "capitalize_i".into(),
        config.output.capitalize_i.to_string(),
    );
    response.values.insert(
        "idle_worker_timeout_secs".into(),
        config.speech.idle_worker_timeout_secs.to_string(),
    );
    response.values.insert(
        "worker_shutdown_grace_ms".into(),
        config.speech.worker_shutdown_grace_ms.to_string(),
    );
    response.values.insert(
        "speech_provider".into(),
        match config.speech.provider {
            smalltalkai::config::SpeechProvider::Local => "local",
            smalltalkai::config::SpeechProvider::RemoteOpenAiCompatible => {
                "remote_openai_compatible"
            }
        }
        .into(),
    );
    response.values.insert(
        "remote_stt_base_url".into(),
        config.speech.remote_openai_compatible.base_url.clone(),
    );
    response.values.insert(
        "remote_stt_model".into(),
        config.speech.remote_openai_compatible.model.clone(),
    );
    response.values.insert(
        "remote_stt_fallback_to_local".into(),
        config
            .speech
            .remote_openai_compatible
            .fallback_to_local
            .to_string(),
    );
    response.values.insert(
        "remote_stt_timeout_ms".into(),
        config
            .speech
            .remote_openai_compatible
            .timeout_ms
            .to_string(),
    );
    for (key, seconds) in [
        (
            "request_budgets.connect_timeout_secs",
            reader.request_budgets.connect.as_secs(),
        ),
        (
            "request_budgets.queue_timeout_secs",
            reader.request_budgets.queue.as_secs(),
        ),
        (
            "request_budgets.cold_model_load_timeout_secs",
            reader.request_budgets.cold_model_load.as_secs(),
        ),
        (
            "request_budgets.warm_model_load_timeout_secs",
            reader.request_budgets.warm_model_load.as_secs(),
        ),
        (
            "request_budgets.warm_inference_timeout_secs",
            reader.request_budgets.warm_inference.as_secs(),
        ),
        (
            "request_budgets.stream_inactivity_timeout_secs",
            reader.request_budgets.stream_inactivity.as_secs(),
        ),
        (
            "request_budgets.total_timeout_secs",
            reader.request_budgets.total.as_secs(),
        ),
    ] {
        response.values.insert(key.into(), seconds.to_string());
    }
    response.values.insert(
        "start_with_windows".into(),
        config.general.start_at_login.to_string(),
    );
    response.values.insert(
        "log_level".into(),
        match config.diagnostics.log_level {
            LogLevel::Minimal => "minimal",
            LogLevel::Normal => "normal",
            LogLevel::Debug => "debug",
            LogLevel::Extreme => "extreme",
        }
        .into(),
    );
    response.values.insert(
        "clipboard_buffer_notices".into(),
        config.diagnostics.clipboard_buffer_notices.to_string(),
    );
    response.values.insert(
        "log_transcripts".into(),
        config.diagnostics.log_transcripts.to_string(),
    );
    response.values.insert(
        "inference_device".into(),
        config.speech.inference_device.as_str().into(),
    );
    response.values.insert(
        "resolved_inference_device".into(),
        config.speech.inference_device.as_str().into(),
    );
    response
        .values
        .insert("ui_theme".into(), config.general.ui_theme.as_str().into());
    response.values.insert(
        "ui_language".into(),
        config.general.ui_language.as_str().into(),
    );
    response.values.insert(
        "resolved_ui_language".into(),
        smalltalkai::localization::resolve(config.general.ui_language)
            .as_str()
            .into(),
    );
    for (action, chord) in smalltalkai::shortcuts::reader_bindings(&reader.shortcuts) {
        let key = format!("reader_{}", action.replace('-', "_"));
        response.values.insert(key, chord.to_owned());
    }
    for (id, _, chord) in smalltalkai::shortcuts::phrases(&config) {
        response.values.insert(id, chord);
    }
    response.values.insert(
        "parakeet_runtime_dir".into(),
        config.speech.runtime_dir.clone(),
    );
    response.values.insert(
        "parakeet_runtime_dir_resolved".into(),
        config.parakeet_runtime_dir_path().display().to_string(),
    );
    response
        .values
        .insert("model_dir".into(), config.speech.model_dir.clone());
    response.values.insert(
        "model_dir_resolved".into(),
        config.model_dir_path().display().to_string(),
    );
    response.values.insert(
        "single_model_filename".into(),
        config
            .speech
            .single_model_filename
            .as_deref()
            .unwrap_or("")
            .into(),
    );
    response.values.insert(
        "selection_mode".into(),
        config.speech.selection_mode.as_str().into(),
    );
    response.values.insert(
        "language_models".into(),
        serde_json::to_string(&config.speech.language_models)?,
    );
    response.values.insert(
        "language_runtimes".into(),
        serde_json::to_string(&config.speech.language_runtimes)?,
    );
    response.values.insert(
        "config_path".into(),
        AppConfig::config_path().display().to_string(),
    );
    response.values.insert(
        "runtime_root".into(),
        smalltalkai::config::runtime_root().display().to_string(),
    );
    response
        .values
        .insert("instance_id".into(), smalltalkai::config::app_instance_id());
    response.values.insert(
        "shell_log_path".into(),
        AppConfig::shell_log_path().display().to_string(),
    );
    response.values.insert(
        "capture_log_path".into(),
        AppConfig::capture_log_path().display().to_string(),
    );
    response.values.insert(
        "infer_log_path".into(),
        AppConfig::infer_log_path().display().to_string(),
    );
    response.values.insert(
        "service_state_path".into(),
        AppConfig::service_state_path().display().to_string(),
    );
    Ok(response)
}
fn config_save(input: &Path) -> Result<ShellResponse> {
    let raw = fs::read_to_string(input).with_context(|| format!("reading {}", input.display()))?;
    AppConfig::update(|config| apply_config_text(config, &raw))?;
    config_show()
}

fn apply_config_text(config: &mut AppConfig, raw: &str) -> Result<()> {
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let (key, value) = decode_config_line(line)?;
        apply_config_field(config, &key, &value)?;
    }
    Ok(())
}

fn decode_config_line(line: &str) -> Result<(String, String)> {
    let (encoded_key, encoded_value) = line
        .split_once('\t')
        .context("config-save input must contain tab-separated key/value lines")?;
    let key = unescape_field(encoded_key)
        .trim_start_matches(char::from_u32(65279).unwrap())
        .to_owned();
    Ok((key, unescape_field(encoded_value)))
}

fn apply_config_field(config: &mut AppConfig, key: &str, value: &str) -> Result<()> {
    if apply_bool_config(config, key, value)? || apply_string_config(config, key, value) {
        return Ok(());
    }
    if apply_numeric_config(config, key, value)? || apply_enum_config(config, key, value)? {
        return Ok(());
    }
    anyhow::bail!("unknown config key: {key}");
}

fn apply_bool_config(config: &mut AppConfig, key: &str, value: &str) -> Result<bool> {
    if key == "cleanup_enabled" {
        config.cleanup.enabled = parse_bool(value)?;
        return Ok(true);
    }
    let target = match key {
        "shortcut_reminders" => &mut config.general.shortcut_reminders,
        "hotkey_enabled" => &mut config.general.enabled,
        "paced_typing_enabled" => &mut config.output.paced_typing_enabled,
        "preserve_clipboard" => &mut config.output.preserve_clipboard,
        "trailing_space" => &mut config.output.trailing_space,
        "remove_punctuation" => &mut config.output.remove_punctuation,
        "lowercase_output" => &mut config.output.lowercase,
        "capitalize_i" => &mut config.output.capitalize_i,
        "start_with_windows" => &mut config.general.start_at_login,
        "log_transcripts" => &mut config.diagnostics.log_transcripts,
        "clipboard_buffer_notices" => &mut config.diagnostics.clipboard_buffer_notices,
        _ => return Ok(false),
    };
    *target = parse_bool(value)?;
    Ok(true)
}

fn apply_string_config(config: &mut AppConfig, key: &str, value: &str) -> bool {
    if key == "single_model_filename" {
        let filename = if value.is_empty() || value == "None" {
            None
        } else {
            Some(value.to_owned())
        };
        config.speech.single_model_filename = filename;
        return true;
    }
    let target = match key {
        "show_shortcuts_hotkey" => &mut config.general.show_shortcuts_hotkey,
        "retry_delivery_hotkey" => &mut config.general.retry_delivery_hotkey,
        "record_hotkey" => &mut config.general.record_hotkey,
        "toggle_delivery_hotkey" => &mut config.general.toggle_delivery_hotkey,
        "cancel_hotkey" => &mut config.general.cancel_hotkey,
        "toggle_cleanup_hotkey" => &mut config.general.toggle_cleanup_hotkey,
        "subtitles_hotkey" => &mut config.general.subtitles_hotkey,
        "subtitles_lock_hotkey" => &mut config.general.subtitles_lock_hotkey,
        "live_talk_hotkey" => &mut config.general.live_talk_hotkey,
        "audio_device_contains" => &mut config.audio.preferred_device_id,
        "parakeet_runtime_dir" => &mut config.speech.runtime_dir,
        "model_dir" => &mut config.speech.model_dir,
        _ => return false,
    };
    *target = value.to_owned();
    true
}

fn apply_numeric_config(config: &mut AppConfig, key: &str, value: &str) -> Result<bool> {
    match key {
        "language_models" => config.speech.language_models = serde_json::from_str(value)?,
        "language_runtimes" => config.speech.language_runtimes = serde_json::from_str(value)?,
        "audio_gain" => config.audio.gain = value.parse()?,
        "typing_speed_wpm" => config.output.typing_speed_wpm = value.parse()?,
        "idle_worker_timeout_secs" => config.speech.idle_worker_timeout_secs = value.parse()?,
        "worker_shutdown_grace_ms" => config.speech.worker_shutdown_grace_ms = value.parse()?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn apply_enum_config(config: &mut AppConfig, key: &str, value: &str) -> Result<bool> {
    match key {
        "capslock_behavior" => config.general.capslock_behavior = parse_capslock_behavior(value)?,
        "recording_mode" => config.general.recording_mode = parse_recording_mode(value)?,
        "show_shortcuts_mode" => {
            config.general.show_shortcuts_mode = match value {
                "hold" => ShortcutHintMode::Hold,
                "press" => ShortcutHintMode::Press,
                _ => anyhow::bail!("invalid show_shortcuts_mode: {value}"),
            };
        }
        "text_delivery_mode" => config.output.delivery_mode = parse_text_delivery_mode(value)?,
        "log_level" => config.diagnostics.log_level = parse_log_level(value)?,
        "inference_device" => config.speech.inference_device = parse_inference_device(value)?,
        "selection_mode" => {
            config.speech.selection_mode = match value {
                "single_model" => smalltalkai::config::ModelSelectionMode::SingleModel,
                "follow_keyboard" => smalltalkai::config::ModelSelectionMode::FollowKeyboard,
                _ => anyhow::bail!("invalid selection_mode: {value}"),
            };
        }
        "ui_theme" => config.general.ui_theme = parse_ui_theme(value)?,
        "ui_language" => {
            config.general.ui_language = match value {
                "auto" => smalltalkai::config::UiLanguage::Auto,
                "en" => smalltalkai::config::UiLanguage::En,
                "ar" => smalltalkai::config::UiLanguage::Ar,
                _ => anyhow::bail!("invalid ui_language: {value}"),
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn parse_recording_mode(value: &str) -> Result<RecordingMode> {
    match value {
        "hold" => Ok(RecordingMode::Hold),
        "toggle" => Ok(RecordingMode::Toggle),
        _ => anyhow::bail!("invalid recording_mode: {value}"),
    }
}

fn parse_bool(value: &str) -> Result<bool> {
    match value {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => anyhow::bail!("invalid boolean: {value}"),
    }
}

fn parse_capslock_behavior(value: &str) -> Result<CapsLockBehavior> {
    match value {
        "preserve_tap" => Ok(CapsLockBehavior::PreserveTap),
        "always_off" => Ok(CapsLockBehavior::AlwaysOff),
        _ => anyhow::bail!("invalid capslock_behavior: {value}"),
    }
}

fn parse_text_delivery_mode(value: &str) -> Result<TextDeliveryMode> {
    match value {
        "type" => Ok(TextDeliveryMode::Type),
        "smart_paste" => Ok(TextDeliveryMode::SmartPaste),
        "paste_shift_insert" => Ok(TextDeliveryMode::PasteShiftInsert),
        "paste_ctrl_v" => Ok(TextDeliveryMode::PasteCtrlV),
        "paste_ctrl_shift_v" => Ok(TextDeliveryMode::PasteCtrlShiftV),
        "clipboard" => Ok(TextDeliveryMode::Clipboard),
        _ => anyhow::bail!("invalid text_delivery_mode: {value}"),
    }
}

fn parse_log_level(value: &str) -> Result<LogLevel> {
    match value {
        "minimal" => Ok(LogLevel::Minimal),
        "normal" => Ok(LogLevel::Normal),
        "debug" => Ok(LogLevel::Debug),
        "extreme" => Ok(LogLevel::Extreme),
        _ => anyhow::bail!("invalid log_level: {value}"),
    }
}

fn parse_inference_device(value: &str) -> Result<InferenceDevice> {
    match value {
        "cpu" => Ok(InferenceDevice::Cpu),
        "gpu" => Ok(InferenceDevice::Gpu),
        _ => anyhow::bail!("invalid inference_device: {value}"),
    }
}

fn parse_ui_theme(value: &str) -> Result<UiTheme> {
    match value {
        "light" => Ok(UiTheme::Light),
        "dark" => Ok(UiTheme::Dark),
        "oled" => Ok(UiTheme::Oled),
        "auto" => Ok(UiTheme::Auto),
        _ => anyhow::bail!("invalid ui_theme: {value}"),
    }
}

fn write_atomic(path: &Path, body: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = unique_atomic_temp_path(path);
    let mut file = fs::File::create(&temp)?;
    file.write_all(body.as_bytes())?;
    file.flush()?;
    file.sync_all()?;
    replace_file_atomic(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installer_uses_commands_that_exist() {
        let setup = include_str!("../../resources/smalltalkai.iss");
        let (_, after) = setup.split_once("runtime\\smalltalkai-ctl.exe'),").unwrap();
        let line = after.split('\'').nth(1).unwrap();
        let (command, input) = line.split_once(" \"").unwrap();
        let input = input.trim_end_matches('"').replace("\\\"", "\"");
        let words = std::iter::once("smalltalkai-ctl").chain(command.split(' '));
        assert!(Args::try_parse_from(words.chain([input.as_str()])).is_ok());
        let body: serde_json::Value = serde_json::from_str(&input).unwrap();
        let changes = body["changes"].as_object().unwrap();
        let mut config = AppConfig::default();
        let changes = changes
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()));
        config.set(changes).unwrap();
        assert!(config.general.start_at_login);
    }

    #[test]
    fn administration_and_shell_commands_parse() {
        assert!(Args::try_parse_from(["smalltalkai-ctl", "config", "check"]).is_ok());
        assert!(Args::try_parse_from(["smalltalkai-ctl", "assets", "list"]).is_ok());
        let line = "smalltalkai-ctl assets use phonon --for tts --on cpu --language en";
        assert!(Args::try_parse_from(line.split(' ')).is_ok());
        assert!(Args::try_parse_from(["smalltalkai-ctl", "ping"]).is_ok());
        assert!(Args::try_parse_from(["smalltalkai-ctl", "media-serve"]).is_ok());
        assert!(
            Args::try_parse_from(["smalltalkai-ctl", "media", "transcribe", "meeting.wav"]).is_ok()
        );
        assert!(Args::try_parse_from([
            "smalltalkai-ctl",
            "credentials",
            "set",
            "speech",
            "--env",
            "SPEECH_KEY"
        ])
        .is_ok());
        assert!(Args::try_parse_from([
            "smalltalkai-ctl",
            "credentials",
            "set",
            "stt",
            "--env",
            "SMALLTALKAI_STT_API_KEY"
        ])
        .is_ok());
    }

    #[test]
    fn decode_config_line_strips_initial_bom() {
        let (key, value) = decode_config_line("\u{feff}hotkey_enabled\tfalse").unwrap();
        assert_eq!(key, "hotkey_enabled");
        assert_eq!(value, "false");
    }

    #[test]
    fn apply_config_text_updates_supported_field_types() {
        let mut config = AppConfig::default();
        apply_config_text(
            &mut config,
            "hotkey_enabled\t0\nrecord_hotkey\tCapsLock+Q\ncancel_hotkey\tCapsLock+A\naudio_gain\t2.5\ntext_delivery_mode\tpaste_ctrl_shift_v\ninference_device\tgpu\n",
        )
        .unwrap();

        assert!(!config.general.enabled);
        assert_eq!(config.general.record_hotkey, "CapsLock+Q");
        assert_eq!(config.general.cancel_hotkey, "CapsLock+A");
        assert_eq!(config.audio.gain, 2.5);
        assert_eq!(
            config.output.delivery_mode,
            TextDeliveryMode::PasteCtrlShiftV
        );
        assert_eq!(config.speech.inference_device, InferenceDevice::Gpu);
    }

    #[test]
    fn shell_save_preserves_single_choice_and_nullable_language_map() {
        let mut config = AppConfig::default();
        apply_config_text(&mut config, "single_model_filename\tmissing.gguf\nlanguage_models\t{\"en\":null,\"fr\":\"arabic.gguf\"}\nselection_mode\tfollow_keyboard\n").unwrap();
        assert_eq!(
            config.speech.single_model_filename.as_deref(),
            Some("missing.gguf")
        );
        assert_eq!(config.speech.language_models["en"], None);
        assert_eq!(
            config.speech.language_models["fr"].as_deref(),
            Some("arabic.gguf")
        );
        apply_config_text(&mut config, "selection_mode\tsingle_model\n").unwrap();
        assert_eq!(
            config.speech.single_model_filename.as_deref(),
            Some("missing.gguf")
        );
        assert_eq!(config.speech.language_models["en"], None);
        apply_config_text(&mut config, "language_models\t{\"fr\":\"../bad.gguf\"}\n").unwrap();
        assert!(config.validate().is_err());
    }

    #[test]
    fn apply_config_text_rejects_unknown_key() {
        let mut config = AppConfig::default();
        let error = apply_config_text(&mut config, "stale_setting\ttrue").unwrap_err();
        assert!(format!("{error:#}").contains("unknown config key: stale_setting"));
    }

    #[test]
    fn apply_config_text_rejects_retired_compatibility_aliases() {
        for line in [
            "selected_model_filename\tmodel.gguf",
            "english_model_filename\tmodel.gguf",
            "arabic_model_filename\tmodel.gguf",
            "language_mode\tfollow_keyboard",
        ] {
            let mut config = AppConfig::default();
            let error = apply_config_text(&mut config, line).unwrap_err();
            assert!(
                format!("{error:#}").contains(&format!(
                    "unknown config key: {}",
                    line.split('\t').next().unwrap()
                )),
                "unexpected error for {line}: {error:#}"
            );
        }

        let mut config = AppConfig::default();
        let error = apply_config_text(&mut config, "inference_device\tnvidia_gpu").unwrap_err();
        assert!(format!("{error:#}").contains("invalid inference_device: nvidia_gpu"));
    }

    #[test]
    fn apply_config_text_rejects_invalid_enum_value() {
        let mut config = AppConfig::default();
        let error = apply_config_text(&mut config, "ui_theme\tneon").unwrap_err();
        assert!(format!("{error:#}").contains("invalid ui_theme: neon"));
    }
}
