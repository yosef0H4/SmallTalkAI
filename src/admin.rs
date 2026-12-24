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
    /// Inspect or edit the complete JSON configuration without starting a model.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Discover stable model/runtime IDs, install their dependencies, or select them.
    Assets {
        #[command(subcommand)]
        command: AssetCommand,
    },
    /// Store provider credentials in the operating-system credential vault.
    Credentials {
        #[command(subcommand)]
        command: CredentialCommand,
    },
    /// Discover local agents or install the SmallTalkAI media skill.
    Skills {
        #[command(subcommand)]
        command: SkillCommand,
    },
    /// Run one Settings window operation and print its JSON result. Without a name, list them.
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
    Show,
    /// Check the settings file and name the line of a mistake.
    Check,
    /// Show the default values.
    Defaults,
    Get {
        key: String,
    },
    /// Set a dot-separated key to a JSON value, e.g. reading.server.enabled true.
    Set {
        key: String,
        value: String,
    },
    /// Bring back the defaults of a section or key, e.g. output.
    Reset {
        key: String,
    },
    /// Replace all settings with those from another settings file.
    Import {
        path: PathBuf,
    },
    /// Open the settings file in VISUAL/EDITOR and check it afterwards.
    Edit,
}

#[derive(Debug, Subcommand)]
pub enum AssetCommand {
    #[command(hide = true)]
    StageBundled {
        directory: PathBuf,
    },
    /// JSON inventory includes stable IDs, dependencies, install status and assignments.
    List,
    /// Wait for verified installation, including dependencies. Ctrl+C cancels safely.
    Install {
        id: String,
    },
    Remove {
        id: String,
    },
    /// Assign installed model/runtime IDs. Omit --language to select single-model mode.
    Select {
        #[arg(value_enum)]
        feature: Feature,
        #[arg(long)]
        model: String,
        #[arg(long)]
        runtime: String,
        #[arg(long)]
        language: Option<String>,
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
    Stt,
    Tts,
    Ocr,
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
        ConfigCommand::Show => print(&serde_json::to_value(AppConfig::load()?)?),
        ConfigCommand::Check => {
            AppConfig::load()?;
            print(&json!({"ok": true, "path": path}))
        }
        ConfigCommand::Defaults => print(&serde_json::to_value(AppConfig::default())?),
        ConfigCommand::Get { key } => print(&AppConfig::load()?.get(&key)?),
        ConfigCommand::Set { key, value } => {
            let value: Value = serde_json::from_str(&value)
                .context("value must be JSON; quote strings, e.g. '\"Space\"'")?;
            AppConfig::update(|config| config.set([(key.as_str(), value)]))?;
            print(&json!({"saved": true, "path": path}))
        }
        ConfigCommand::Reset { key } => {
            AppConfig::update(|config| config.reset(&[&key]))?;
            print(&json!({"saved": true, "path": path}))
        }
        ConfigCommand::Import { path: source } => {
            let next = AppConfig::parse(&std::fs::read_to_string(source)?)?;
            let _lock = crate::config::lock_config()?;
            next.save()?;
            print(&json!({"saved": true, "path": path}))
        }
        ConfigCommand::Edit => {
            if !path.exists() {
                AppConfig::load()?;
            }
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .context("set VISUAL or EDITOR, or use config path to find the file")?;
            let mut words = editor.split_whitespace();
            let status = std::process::Command::new(words.next().context("EDITOR is empty")?)
                .args(words)
                .arg(&path)
                .status()?;
            anyhow::ensure!(status.success(), "editor exited with {status}");
            AppConfig::load()?;
            print(&json!({"ok": true, "path": path}))
        }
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
        AssetCommand::List => {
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
                            "hint": "Use assets list for model/runtime IDs; assets select makes an explicit assignment."
                        }));
                    }
                    "failed" => bail!("{}", progress.error),
                    "cancelled" => bail!("download cancelled"),
                    _ => std::thread::sleep(std::time::Duration::from_millis(100)),
                }
            }
        }
        AssetCommand::Remove { id } => {
            if crate::models::is_model_filename(&id) {
                crate::models::remove_model(&id)?;
            } else {
                crate::assets::Manager::default().remove(&id)?;
            }
            print(&json!({"removed": id}))
        }
        AssetCommand::Select {
            feature,
            model,
            runtime,
            language,
        } => {
            select_assets(feature, &model, Some(&runtime), language.as_deref(), true)?;
            print(&json!({"selected": true}))
        }
    }
}

fn install_job(jobs: Vec<crate::assets::Progress>, id: &str) -> Result<crate::assets::Progress> {
    jobs.into_iter()
        .find(|job| job.job_id == id)
        .context("download job disappeared")
}

pub(crate) fn select_assets(
    feature: Feature,
    model: &str,
    runtime: Option<&str>,
    language: Option<&str>,
    require_installed: bool,
) -> Result<()> {
    use reader_core::routing::{self, SelectionMode};
    let registry = routing::registry();
    let feature_id = match feature {
        Feature::Stt => routing::Feature::Stt,
        Feature::Tts => routing::Feature::Tts,
        Feature::Ocr => routing::Feature::Ocr,
    };
    let runtime = runtime
        .map(|id| {
            registry
                .runtimes
                .iter()
                .find(|r| r.id == id && r.feature == feature_id)
                .context("unknown runtime ID for this feature; use assets list")
        })
        .transpose()?;
    if let Some(asset) = runtime
        .and_then(|r| r.asset.as_ref())
        .filter(|_| require_installed)
    {
        ensure_installed(asset)?;
    }
    if matches!(feature, Feature::Stt) {
        let model_file = crate::models::catalog_for_config(&crate::config::AppConfig::load()?)
            .into_iter()
            .find(|item| item.file == model)
            .map(|item| item.file)
            .context("unknown STT model ID; use assets list")?;
        crate::config::AppConfig::update(|config| {
            anyhow::ensure!(
                !require_installed || config.model_dir_path().join(&model_file).is_file(),
                "STT model file is not installed"
            );
            if let Some(language) = language {
                anyhow::ensure!(
                    crate::config::valid_language_id(language),
                    "invalid language ID"
                );
                config.speech.selection_mode = crate::config::ModelSelectionMode::FollowKeyboard;
                config
                    .speech
                    .language_models
                    .insert(language.to_owned(), Some(model_file));
                if let Some(runtime) = runtime {
                    config
                        .speech
                        .language_runtimes
                        .insert(language.to_owned(), Some(runtime.id.clone()));
                    config
                        .speech
                        .language_devices
                        .insert(language.to_owned(), crate::config::InferenceDevice::Gpu);
                }
            } else {
                config.speech.selection_mode = crate::config::ModelSelectionMode::SingleModel;
                config.speech.single_model_filename = Some(model_file);
                if let Some(asset) = runtime.and_then(|r| r.asset.as_ref()) {
                    config.speech.runtime_dir = crate::assets::directory(asset)
                        .to_string_lossy()
                        .into_owned();
                    config.speech.inference_device = crate::config::InferenceDevice::Gpu;
                }
            }
            Ok(())
        })?;
    } else {
        let model = registry
            .models
            .iter()
            .find(|m| m.id == model && m.feature == feature_id)
            .context("unknown model ID for this feature; use assets list")?;
        anyhow::ensure!(
            runtime.is_none_or(|runtime| runtime.engine == model.engine),
            "model and runtime use different engines"
        );
        if require_installed {
            ensure_installed(&model.asset)?;
        }
        crate::config::AppConfig::update(|config| {
            let config = &mut config.reading;
            let selection = match feature {
                Feature::Tts => &mut config.speech.selection,
                Feature::Ocr => &mut config.ocr.selection,
                Feature::Stt => unreachable!(),
            };
            let binding = if let Some(language) = language {
                anyhow::ensure!(
                    crate::config::valid_language_id(language),
                    "invalid language ID"
                );
                selection.mode = SelectionMode::FollowKeyboard;
                selection
                    .languages
                    .entry(routing::primary(language))
                    .or_default()
            } else {
                selection.mode = SelectionMode::SingleModel;
                &mut selection.single
            };
            let selection_runtime = runtime.map(|r| r.id.clone()).or_else(|| {
                binding
                    .runtime
                    .as_ref()
                    .filter(|id| {
                        registry.runtimes.iter().any(|r| {
                            r.id == **id && r.feature == feature_id && r.engine == model.engine
                        })
                    })
                    .cloned()
            });
            let same_runtime = binding.runtime == selection_runtime;
            let device = runtime.map_or(
                if same_runtime {
                    binding.device
                } else {
                    routing::Device::Cpu
                },
                |runtime| {
                    if runtime.backend == "cpu" {
                        routing::Device::Cpu
                    } else {
                        routing::Device::Gpu
                    }
                },
            );
            *binding = routing::Binding {
                model: Some(model.id.clone()),
                runtime: selection_runtime,
                device,
                webgpu_adapter: same_runtime.then_some(binding.webgpu_adapter).flatten(),
                ..Default::default()
            };
            Ok(())
        })?;
    }
    Ok(())
}

fn ensure_installed(id: &str) -> Result<()> {
    anyhow::ensure!(
        crate::assets::catalog().iter().any(|asset| {
            asset.id == id
                && crate::assets::available(asset)
                && (crate::assets::installed_at(&crate::assets::root(), asset)
                    || reader_core::routing::bundled_asset(id).is_some())
        }),
        "asset {id} is not installed; run assets install {id}"
    );
    Ok(())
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
