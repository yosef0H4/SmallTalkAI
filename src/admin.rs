//! Headless administration using the same stores, validation and asset manager as Settings.
use anyhow::{bail, Context, Result};
use clap::{Subcommand, ValueEnum};
use serde_json::{json, Value};
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const MAX_SECRET_BYTES: usize = 1024 * 1024;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Find the settings file, and check it after a change. The running app reloads it by itself.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// List, download or remove models and engines.
    Assets {
        #[command(subcommand)]
        command: AssetCommand,
    },
    /// Store provider credentials in the operating-system credential vault.
    Credentials {
        #[command(subcommand)]
        command: CredentialCommand,
    },
    /// Discover local agents or install the SmallTalkAI skill, also over an older one.
    Skills {
        #[command(subcommand)]
        command: SkillCommand,
    },
    /// Run one Settings window operation and print its JSON result. Without a name, list them.
    #[command(hide = true)]
    Settings {
        operation: Option<String>,
        /// JSON input, or - to read it from stdin.
        input: Option<String>,
        /// Read {"operation":"...","input":{}} lines from stdin and answer each with one line.
        #[arg(long, conflicts_with = "operation")]
        stdio: bool,
        /// Use another capture service state file.
        #[arg(long, hide = true)]
        state_file: Option<PathBuf>,
        /// Name of the environment variable holding that service's token.
        #[arg(long, hide = true)]
        token_env: Option<String>,
    },
    /// Run the installed headless API controller (no audio device or desktop shell).
    Serve {
        /// Start the managed Windows API controller in the background.
        #[arg(long, conflicts_with = "stop")]
        background: bool,
        /// Stop the managed Windows API controller.
        #[arg(long)]
        stop: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SkillCommand {
    List,
    Install {
        #[arg(value_enum)]
        agent: crate::agent_skills::Agent,
        /// Install for the current project.
        #[arg(long)]
        project: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print where the settings file is.
    Path,
    /// Name mistakes in the settings file, also settings that do not exist.
    Check,
    /// Show every setting with its default value.
    Defaults,
}

#[derive(Debug, Subcommand)]
pub enum AssetCommand {
    #[command(hide = true)]
    StageBundled {
        directory: PathBuf,
    },
    /// List models, or everything there is to install, as JSON.
    List {
        /// Only the models for this, in short.
        #[arg(long = "for", value_enum)]
        feature: Option<Feature>,
    },
    /// Wait for verified installation, including dependencies. Ctrl+C cancels safely.
    Install {
        id: String,
    },
    /// Add a model you downloaded yourself. The engine it needs is found from the file.
    Add {
        /// A .gguf or Whisper .bin file; for tts and ocr the model's folder or archive.
        path: PathBuf,
        #[arg(long = "for", value_enum)]
        feature: Feature,
        /// Only for a speech file that is not recognized.
        #[arg(long, value_parser = crate::own_models::ENGINES)]
        engine: Option<String>,
    },
    Remove {
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum CredentialCommand {
    /// Print the shared server token, creating and saving one when absent.
    Generate {
        #[arg(value_enum)]
        kind: GeneratedCredentialKind,
        /// Rotate the saved token. Restart a running server afterward.
        #[arg(long)]
        replace: bool,
        /// Generate a fresh token without a keyring or saving it (for headless hosts).
        #[arg(long, conflicts_with = "replace")]
        stdout: bool,
        /// Save a new key and restart the managed background server.
        #[arg(long, conflicts_with_all = ["stdout", "replace"])]
        activate: bool,
    },
    /// Report whether credentials are present without revealing their values.
    List,
    /// Read a credential from stdin or a named environment variable.
    Set {
        #[arg(value_enum)]
        kind: CredentialKind,
        #[arg(long, conflicts_with = "env")]
        stdin: bool,
        #[arg(long, value_name = "NAME")]
        env: Option<String>,
    },
    Remove {
        #[arg(value_enum)]
        kind: RemovableCredentialKind,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum GeneratedCredentialKind {
    Server,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CredentialKind {
    Ai,
    Stt,
    Speech,
    Ocr,
    Server,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RemovableCredentialKind {
    Ai,
    Stt,
    Speech,
    Ocr,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Feature {
    /// Voice typing
    Stt,
    /// Reading aloud
    Tts,
    /// The typing box, when it has its own voice
    Say,
    /// Text in pictures
    Ocr,
    /// Live subtitles
    Subtitles,
    /// The voice of live talking, when it has its own
    LiveTalk,
    /// What hears you in live talking
    LiveTalkHearing,
}

impl Feature {
    /// Whose words it listens to, if it listens all the time.
    fn words(self) -> Option<crate::subtitles::Words> {
        match self {
            Self::Subtitles => Some(crate::subtitles::Words::Others),
            Self::LiveTalkHearing => Some(crate::subtitles::Words::Own),
            _ => None,
        }
    }
}

pub fn dispatch(command: Command) -> Result<()> {
    match command {
        Command::Config { command } => config(command),
        Command::Assets { command } => assets(command),
        Command::Credentials { command } => credentials(command),
        Command::Skills { command } => match command {
            SkillCommand::List => print(&serde_json::to_value(crate::agent_skills::list()?)?),
            SkillCommand::Install { agent, project } => print(&serde_json::to_value(
                crate::agent_skills::install(agent, project)?,
            )?),
        },
        Command::Settings {
            operation,
            input,
            stdio,
            state_file,
            token_env,
        } => settings(operation, input, stdio, state_file, token_env),
        Command::Serve { background, stop } => {
            if background || stop {
                #[cfg(windows)]
                return if stop {
                    crate::reader::stop_background_server()
                } else {
                    crate::reader::start_background_server()
                };
                #[cfg(not(windows))]
                bail!("use systemctl --user to manage the packaged background server");
            }
            crate::config::AppConfig::load()?;
            let executable = std::env::current_exe()?.with_file_name(if cfg!(windows) {
                "smalltalkai-reader.exe"
            } else {
                "smalltalkai-reader"
            });
            let status = std::process::Command::new(executable)
                .args(["--config"])
                .arg(crate::reader::config_file())
                .arg("server")
                .env("SMALLTALKAI_EMBEDDED_READER", "1")
                .env("SMALLTALKAI_READER_DATA", crate::reader::data_dir())
                .status()
                .context("starting installed API controller")?;
            anyhow::ensure!(status.success(), "API controller exited with {status}");
            Ok(())
        }
    }
}

fn settings(
    operation: Option<String>,
    input: Option<String>,
    stdio: bool,
    state_file: Option<PathBuf>,
    token_env: Option<String>,
) -> Result<()> {
    let token = token_env.map(std::env::var).transpose()?;
    if stdio {
        let backend = crate::settings::Backend::new(state_file, token);
        for line in std::io::stdin().lines() {
            let result = serde_json::from_str::<Value>(&line?)
                .map_err(anyhow::Error::from)
                .and_then(|mut request| {
                    let input = request["input"].take();
                    let operation = request["operation"].as_str().context("Missing operation")?;
                    backend.call(operation, input)
                });
            println!(
                "{}",
                match result {
                    Ok(result) => serde_json::json!({"ok":true,"result":result}),
                    Err(error) => serde_json::json!({"ok":false,"error":format!("{error:#}")}),
                }
            );
        }
        return Ok(());
    }
    let Some(operation) = operation else {
        for operation in crate::settings::OPERATIONS {
            println!("{operation}");
        }
        return Ok(());
    };
    let input = match input.as_deref() {
        None => Value::Null,
        Some("-") => serde_json::from_reader(std::io::stdin().lock())?,
        Some(text) => serde_json::from_str(text)?,
    };
    let backend = crate::settings::Backend::new(state_file, token);
    let result = backend.call(&operation, input)?;
    // A download started here would end with this process, so see it through.
    backend.finish_downloads()?;
    print(&result)
}

fn print(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn config(command: ConfigCommand) -> Result<()> {
    use crate::config::AppConfig;
    let path = AppConfig::config_path();
    match command {
        ConfigCommand::Path => print(&json!(path)),
        ConfigCommand::Check => {
            let unknown = AppConfig::unknown_settings()?;
            anyhow::ensure!(
                unknown.is_empty(),
                "these settings do not exist: {}",
                unknown.join(", ")
            );
            print(&json!({"ok": true, "path": path}))
        }
        ConfigCommand::Defaults => print(&serde_json::to_value(AppConfig::default())?),
    }
}

fn credentials(command: CredentialCommand) -> Result<()> {
    use reader_core::secrets;
    match command {
        CredentialCommand::Generate {
            kind: GeneratedCredentialKind::Server,
            replace,
            stdout,
            activate,
        } => {
            if activate {
                let token = generated_server_token(None, true);
                activate_server_token(&token)?;
                println!("{token}");
                return Ok(());
            }
            if stdout {
                eprintln!("Generated only. To update the managed background server, use credentials generate server --activate");
                println!("{}", generated_server_token(None, true));
                return Ok(());
            }
            anyhow::ensure!(std::env::var_os("SMALLTALKAI_SERVER_TOKEN").is_none(),
                "SMALLTALKAI_SERVER_TOKEN overrides the saved token; unset it before generating a saved token");
            let existing = secrets::server_key()?;
            let token = generated_server_token(existing.as_deref(), replace);
            if existing.as_deref() != Some(token.as_str()) {
                secrets::set_server_key(&token)?;
            }
            println!("{token}");
            Ok(())
        }
        CredentialCommand::List => print(&json!({
            "ai": crate::cleanup::secrets::compatible_api_key()?.is_some(),
            "stt": crate::cleanup::secrets::stt_api_key()?.is_some(),
            "speech": secrets::speech_key()?.is_some(),
            "ocr": secrets::ocr_key()?.is_some(),
            "server": secrets::server_key()?.is_some(),
        })),
        CredentialCommand::Set { kind, stdin, env } => {
            anyhow::ensure!(
                stdin || env.is_some(),
                "choose a credential source: --stdin or --env NAME"
            );
            let secret = if let Some(name) = env {
                std::env::var(&name)
                    .with_context(|| format!("reading credential environment variable {name}"))?
            } else {
                anyhow::ensure!(
                    !io::stdin().is_terminal(),
                    "credential stdin is a terminal; pipe the value or use --env NAME"
                );
                let mut bytes = Vec::with_capacity(4096);
                io::stdin()
                    .take((MAX_SECRET_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)?;
                anyhow::ensure!(bytes.len() <= MAX_SECRET_BYTES, "credential exceeds 1 MiB");
                String::from_utf8(bytes)
                    .context("credential input is not valid UTF-8")?
                    .trim_end_matches(['\r', '\n'])
                    .to_owned()
            };
            anyhow::ensure!(!secret.trim().is_empty(), "credential cannot be empty");
            match kind {
                CredentialKind::Ai => crate::cleanup::secrets::set_compatible_api_key(&secret)?,
                CredentialKind::Stt => crate::cleanup::secrets::set_stt_api_key(&secret)?,
                CredentialKind::Speech => secrets::set_speech_key(&secret)?,
                CredentialKind::Ocr => secrets::set_ocr_key(&secret)?,
                CredentialKind::Server => secrets::set_server_key(&secret)?,
            }
            print(&json!({"saved": true, "kind": format!("{kind:?}").to_lowercase()}))
        }
        CredentialCommand::Remove { kind } => {
            match kind {
                RemovableCredentialKind::Ai => {
                    crate::cleanup::secrets::delete_compatible_api_key()?
                }
                RemovableCredentialKind::Stt => crate::cleanup::secrets::delete_stt_api_key()?,
                RemovableCredentialKind::Speech => secrets::delete_speech_key()?,
                RemovableCredentialKind::Ocr => secrets::delete_ocr_key()?,
            }
            print(&json!({"removed": true, "kind": format!("{kind:?}").to_lowercase()}))
        }
    }
}

#[cfg(target_os = "linux")]
fn write_server_token(path: &std::path::Path, token: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let parent = path.parent().context("server token file has no parent")?;
    std::fs::create_dir_all(parent)?;
    let existing = match std::fs::read_to_string(path) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let temporary = parent.join(format!(".server-env-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        for line in existing
            .lines()
            .filter(|line| !line.trim_start().starts_with("SMALLTALKAI_SERVER_TOKEN="))
        {
            writeln!(output, "{line}")?;
        }
        writeln!(output, "SMALLTALKAI_SERVER_TOKEN={token}")?;
        output.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn activate_server_token(token: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let path = dirs::config_dir()
            .context("user configuration directory unavailable")?
            .join("smalltalkai/server.env");
        write_server_token(&path, token)?;
        let status = std::process::Command::new("systemctl")
            .args(["--user", "restart", "smalltalkai-server.service"])
            .status()
            .context("token saved; could not restart smalltalkai-server.service")?;
        anyhow::ensure!(status.success(), "token saved, but server restart failed; run systemctl --user restart smalltalkai-server.service");
        Ok(())
    }
    #[cfg(windows)]
    {
        use reader_core::secrets;
        anyhow::ensure!(std::env::var_os("SMALLTALKAI_SERVER_TOKEN").is_none(),
            "SMALLTALKAI_SERVER_TOKEN overrides the saved token; unset it before activating a saved token");
        let config = crate::reader::load()?.server;
        anyhow::ensure!(
            config.enabled,
            "enable server mode in Settings before activating a key"
        );
        let address: std::net::SocketAddr = config
            .listen
            .parse()
            .context("invalid server listen address")?;
        let previous = secrets::server_key()?;
        let was_running = crate::reader::background_server_running();
        if was_running {
            crate::reader::stop_background_server()?;
        }
        let restorable_start = || {
            if was_running {
                let _ = crate::reader::start_background_server();
            }
        };
        if let Err(error) = std::net::TcpListener::bind(address) {
            restorable_start();
            return Err(error).context(
                "server address is occupied; stop the other API listener before activating a key",
            );
        }
        if let Err(error) = secrets::set_server_key(token) {
            restorable_start();
            return Err(error);
        }
        if let Err(error) = crate::reader::start_background_server() {
            match previous {
                Some(value) => secrets::set_server_key(&value),
                None => secrets::delete_server_key(),
            }
            .context("restoring the previous server key after failed activation")?;
            restorable_start();
            return Err(error);
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = token;
        bail!("managed server activation is unavailable on this platform")
    }
}

fn generated_server_token(existing: Option<&str>, replace: bool) -> String {
    if !replace {
        if let Some(value) = existing.filter(|value| !value.trim().is_empty()) {
            return value.to_owned();
        }
    }
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn assets(command: AssetCommand) -> Result<()> {
    match command {
        AssetCommand::StageBundled { directory } => crate::assets::stage_bundled(&directory),
        AssetCommand::List {
            feature: Some(feature),
        } => print(&models_for(feature)?),
        AssetCommand::List { feature: None } => {
            let config = crate::config::AppConfig::load()?;
            let root = crate::assets::root();
            let catalog: Vec<_> = crate::assets::catalog()
                .into_iter()
                .filter(crate::assets::available)
                .map(|asset| {
                    json!({
                        "id": asset.id,
                        "kind": asset.kind,
                        "platform": asset.platform,
                        "installed": crate::assets::installed_at(&root, &asset) || reader_core::routing::bundled_asset(&asset.id).is_some(),
                        "directory": crate::assets::directory(&asset.id),
                        "dependencies": asset.dependencies,
                        "bytes": asset.bytes,
                        "asset": asset
                    })
                })
                .collect();
            let modules = crate::modules::inventory(&config);
            print(&json!({
                "assets": catalog,
                "models": modules["models"],
                "runtimes": modules["runtimes"],
                "config_path": crate::config::AppConfig::config_path()
            }))
        }
        AssetCommand::Install { id } => {
            if crate::models::is_model_filename(&id) {
                let cancellation = Arc::new(crate::models::DownloadCancellation::default());
                let signal = cancellation.clone();
                ctrlc::set_handler(move || {
                    signal.cancel();
                })?;
                let path = crate::models::download_model_cancellable(
                    &crate::config::AppConfig::load()?,
                    &id,
                    &cancellation,
                    |_, _| {},
                )?;
                return print(&json!({"installed": id, "path": path}));
            }
            let manager = crate::assets::Manager::default();
            let stopped = Arc::new(AtomicBool::new(false));
            let signal = stopped.clone();
            ctrlc::set_handler(move || signal.store(true, Ordering::Release))?;
            manager.start(&id)?;
            let mut phase = String::new();
            loop {
                if stopped.load(Ordering::Acquire) {
                    manager.cancel(&id);
                }
                let progress = install_job(manager.jobs(), &id)?;
                if progress.phase != phase {
                    eprintln!("{}: {}", id, progress.phase);
                    phase.clone_from(&progress.phase);
                }
                match progress.phase.as_str() {
                    "ready" => {
                        return print(&json!({
                            "installed": id,
                            "directory": crate::assets::directory(&id),
                            "hint": "Name it in the settings file to use it."
                        }));
                    }
                    "failed" => bail!("{}", progress.error),
                    "cancelled" => bail!("download cancelled"),
                    _ => std::thread::sleep(std::time::Duration::from_millis(100)),
                }
            }
        }
        AssetCommand::Add {
            path,
            feature,
            engine,
        } => {
            use reader_core::routing::Feature as Kind;
            let feature = match feature {
                Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => Kind::Stt,
                Feature::Tts | Feature::Say | Feature::LiveTalk => Kind::Tts,
                Feature::Ocr => Kind::Ocr,
            };
            let id = crate::own_models::add(feature, &path, engine.as_deref())?;
            print(&json!({
                "added": id,
                "hint": "Name it in the settings file to use it."
            }))
        }
        AssetCommand::Remove { id } => {
            if crate::own_models::is_folder(&id) {
                crate::own_models::remove(&id)?;
            } else if crate::models::is_model_filename(&id) {
                crate::models::remove_model(&id)?;
            } else {
                crate::assets::Manager::default().remove(&id)?;
            }
            print(&json!({"removed": id}))
        }
    }
}

/// What somebody needs to choose a model for `feature`.
fn models_for(feature: Feature) -> Result<Value> {
    use reader_core::routing::SelectionMode;
    let config = crate::config::AppConfig::load()?;
    let subtitles = feature.words().is_some();
    let (kind, used) = match feature {
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => ("stt", Value::Null),
        Feature::Tts | Feature::Say | Feature::LiveTalk | Feature::Ocr => {
            let (kind, selection) = match feature {
                Feature::Tts => ("tts", &config.reading.speech.selection),
                Feature::Say | Feature::LiveTalk => {
                    let own = match feature {
                        Feature::Say => &config.reading.say.selection,
                        _ => &config.reading.live_talk.selection,
                    };
                    let own = own.as_ref();
                    ("tts", own.unwrap_or(&config.reading.speech.selection))
                }
                _ => ("ocr", &config.reading.ocr.selection),
            };
            let used = match selection.mode {
                SelectionMode::SingleModel => json!([selection.single]),
                _ => json!(selection.languages),
            };
            (kind, used)
        }
    };
    let speech = &config.speech;
    let used: Vec<String> = match feature {
        _ if subtitles => {
            let words = feature.words().expect("it listens");
            vec![crate::subtitles::model(words.of(&config)).to_owned()]
        }
        Feature::Stt if speech.selection_mode == crate::config::ModelSelectionMode::SingleModel => {
            speech.single_model_filename.iter().cloned().collect()
        }
        Feature::Stt => speech.language_models.values().flatten().cloned().collect(),
        _ => {
            let bindings: Vec<&Value> = match &used {
                Value::Array(all) => all.iter().collect(),
                Value::Object(all) => all.values().collect(),
                _ => Vec::new(),
            };
            bindings
                .iter()
                .filter_map(|binding| binding["model"].as_str())
                .map(str::to_owned)
                .collect()
        }
    };
    let inventory = crate::modules::inventory(&config);
    let models = inventory["models"].as_array().into_iter().flatten();
    Ok(models
        .filter(|model| model["feature"] == kind)
        .map(|model| {
            let id = model["id"].as_str().unwrap_or_default();
            let mut short = json!({
                "id": id,
                "size_mb": model["size_mb"],
                "installed": model["installed"],
                "in_use": used.iter().any(|used| used == id),
                "recommended": if subtitles {
                    json!([crate::subtitles::RECOMMENDED, crate::subtitles::LARGER].contains(&id))
                } else {
                    model["recommended"].clone()
                },
                "languages": model["languages"],
            });
            if model["own"] == true {
                short["added_by_user"] = json!(true);
                short["engine"] = model["engine"].clone();
                if let Some(voices) = model["voices"].as_array() {
                    let named = voices.iter().enumerate();
                    short["voices"] = named
                        .map(|(at, name)| json!([format!("sid:{at}"), name]))
                        .collect();
                }
            }
            if subtitles {
                // Others write a line once more words of it were said.
                let path = config.model_dir_path().join(id);
                short["word_by_word"] = json!(crate::models::streams(&path));
            }
            short
        })
        .collect())
}

fn install_job(jobs: Vec<crate::assets::Progress>, id: &str) -> Result<crate::assets::Progress> {
    jobs.into_iter()
        .find(|job| job.job_id == id)
        .context("download job disappeared")
}

/// Uses a model for everything it can do. The engine stays if it can run the model.
pub(crate) fn select_model(feature: Feature, model: &str) -> Result<()> {
    use crate::config::{AppConfig, ModelSelectionMode};
    use reader_core::routing::{self, SelectionMode};
    let feature_id = match feature {
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => {
            let file = crate::models::catalog_for_config(&AppConfig::load()?)
                .into_iter()
                .find(|item| item.file == model)
                .map(|item| item.file)
                .context("unknown STT model ID; use assets list")?;
            return AppConfig::update(|config| {
                if let Some(words) = feature.words() {
                    let listener = words.of_mut(config);
                    listener.model = Some(file);
                    listener.runtime = None;
                    return Ok(());
                }
                config.speech.selection_mode = ModelSelectionMode::SingleModel;
                config.speech.single_model_filename = Some(file);
                Ok(())
            });
        }
        Feature::Tts | Feature::Say | Feature::LiveTalk => routing::Feature::Tts,
        Feature::Ocr => routing::Feature::Ocr,
    };
    let registry = routing::registry();
    let model = registry
        .models
        .iter()
        .find(|m| m.id == model && m.feature == feature_id)
        .context("unknown model ID for this feature; use assets list")?;
    AppConfig::update(|config| {
        let selection = match feature_id {
            // Its first own voice starts from the ones that read aloud.
            _ if matches!(feature, Feature::Say | Feature::LiveTalk) => {
                let reading = &mut config.reading;
                let usual = &reading.speech.selection;
                let own = match feature {
                    Feature::Say => &mut reading.say.selection,
                    _ => &mut reading.live_talk.selection,
                };
                own.get_or_insert_with(|| usual.clone())
            }
            routing::Feature::Tts => &mut config.reading.speech.selection,
            _ => &mut config.reading.ocr.selection,
        };
        selection.mode = SelectionMode::SingleModel;
        let binding = &mut selection.single;
        let before = binding.clone();
        let runtime = before.runtime.clone().filter(|id| {
            registry
                .runtimes
                .iter()
                .any(|r| r.id == *id && r.feature == feature_id && r.engine == model.engine)
        });
        *binding = routing::Binding {
            model: Some(model.id.clone()),
            device: if before.runtime == runtime {
                before.device
            } else {
                routing::Device::Cpu
            },
            webgpu_adapter: before.webgpu_adapter.filter(|_| before.runtime == runtime),
            runtime,
            ..Default::default()
        };
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn headless_token_activation_preserves_other_environment_and_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("server.env");
        std::fs::write(&path, "OTHER_SETTING=keep\nSMALLTALKAI_SERVER_TOKEN=old\n").unwrap();
        write_server_token(&path, "fixture-token").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "OTHER_SETTING=keep\nSMALLTALKAI_SERVER_TOKEN=fixture-token\n"
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn installation_tracks_parent_job_while_a_dependency_is_downloading() {
        let progress = crate::assets::Progress {
            id: "paddle-det".into(),
            job_id: "paddle-ar-en".into(),
            phase: "downloading".into(),
            ..Default::default()
        };
        assert_eq!(
            install_job(vec![progress], "paddle-ar-en").unwrap().id,
            "paddle-det"
        );
    }

    #[test]
    fn generating_a_token_preserves_existing_clients_unless_rotation_requested() {
        assert_eq!(
            generated_server_token(Some("existing-token"), false),
            "existing-token"
        );
        let first = generated_server_token(None, false);
        let second = generated_server_token(Some(&first), true);
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }
}
