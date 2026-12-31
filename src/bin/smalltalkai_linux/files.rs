//! Where the state of the daemon is kept.
use super::*;

pub(crate) fn ensure_dirs() -> Result<()> {
    fs::create_dir_all(AppConfig::local_data_dir())?;
    fs::create_dir_all(AppConfig::state_dir())?;
    let config_path = AppConfig::config_path();
    let config_dir = config_path.parent().context("config path has no parent")?;
    fs::create_dir_all(config_dir)?;
    Ok(())
}

pub(crate) fn write_capture_token() -> Result<()> {
    let bytes: [u8; 32] = rand::random();
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut file = tempfile::NamedTempFile::new_in(data_dir())?;
    writeln!(file, "{token}")?;
    file.persist(token_file())
        .context("saving capture authentication token")?;
    Ok(())
}

pub(crate) fn read_session() -> Result<SessionState> {
    if !session_file().exists() {
        return Ok(SessionState {
            recording: false,
            session_id: 0,
            updated_at: 0.0,
        });
    }
    let raw = fs::read_to_string(session_file())?;
    match serde_json::from_str(&raw) {
        Ok(state) => Ok(state),
        Err(error) => {
            eprintln!("[{APP}] ignoring invalid recording-session state: {error}");
            Ok(SessionState {
                recording: false,
                session_id: 0,
                updated_at: 0.0,
            })
        }
    }
}

pub(crate) fn write_session(state: &SessionState) -> Result<()> {
    ensure_dirs()?;
    write_runtime_state(
        &session_file(),
        &(serde_json::to_string_pretty(state)? + "\n"),
    )
}

pub(crate) fn read_seq() -> Result<u64> {
    if !seq_file().exists() {
        return Ok(0);
    }
    Ok(fs::read_to_string(seq_file())?.trim().parse().unwrap_or(0))
}

pub(crate) fn write_seq(seq: u64) -> Result<()> {
    ensure_dirs()?;
    write_runtime_state(&seq_file(), &format!("{seq}\n"))
}

pub(crate) fn write_runtime_state(path: &Path, body: &str) -> Result<()> {
    let temp = unique_atomic_temp_path(path);
    let mut file = fs::File::create(&temp)?;
    file.write_all(body.as_bytes())?;
    // Readers need a whole file, which the rename gives them. This state means nothing after a
    // power cut, so it does not wait for the disk.
    drop(file);
    replace_file_atomic(&temp, path)
}

pub(crate) fn next_session_id(current: u64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    current.saturating_add(1).max(now)
}

pub(crate) fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub(crate) fn find_exe(name: &str) -> Result<PathBuf> {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let current_exe = std::env::current_exe().context("resolving current executable")?;
    let mut candidates = vec![
        current_exe
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("{name}{suffix}")),
        PathBuf::from(format!("{name}{suffix}")),
    ];
    if let Some(env_dir) = std::env::var_os("SMALLTALKAI_BINDIR") {
        candidates.insert(0, PathBuf::from(env_dir).join(format!("{name}{suffix}")));
    }
    if let Some(hit) = std::env::var_os("PATH").and_then(|_| which_like(name, suffix)) {
        candidates.push(hit);
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!(
        "Could not find {name}. Build first with `cargo build --release` or set SMALLTALKAI_BINDIR."
    )
}

pub(crate) fn which_like(name: &str, suffix: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(format!("{name}{suffix}")))
        .find(|candidate| candidate.is_file())
}

pub(crate) fn command_exists(name: &str) -> bool {
    which_like(name, "").is_some()
}

#[cfg(target_os = "linux")]
pub(crate) fn command_output(cmd: &mut ProcessCommand) -> Option<String> {
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|output| {
            if output.status.success() {
                Some(String::from_utf8_lossy(&output.stdout).to_string())
            } else {
                None
            }
        })
}

pub(crate) fn data_dir() -> PathBuf {
    AppConfig::local_data_dir()
}

pub(crate) fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        })
}

pub(crate) fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local/share")
        })
}

pub(crate) fn token_file() -> PathBuf {
    data_dir().join("linux-token")
}

pub(crate) fn pid_file() -> PathBuf {
    data_dir().join("linux-daemon.pid")
}

pub(crate) fn session_file() -> PathBuf {
    data_dir().join("linux-recording-session.json")
}

pub(crate) fn seq_file() -> PathBuf {
    data_dir().join("linux-last-event-seq")
}

pub(crate) fn state_file() -> PathBuf {
    AppConfig::service_state_path()
}

pub(crate) fn shortcut_request_file() -> PathBuf {
    data_dir().join("linux-configure-shortcuts.request")
}

/// What to ask the portal for: its window for the keys, or only which keys there are now.
pub(crate) const REFRESH_REQUEST: &str = "refresh";

pub(crate) fn shortcut_result_file() -> PathBuf {
    data_dir().join("linux-configure-shortcuts.result")
}

#[cfg(target_os = "linux")]
pub(crate) fn shortcut_state_file() -> PathBuf {
    data_dir().join("linux-shortcuts.json")
}

pub(crate) fn hotkey_backend_state_file() -> PathBuf {
    data_dir().join("linux-hotkey-backend.json")
}
