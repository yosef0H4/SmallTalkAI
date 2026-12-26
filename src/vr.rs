//! Finds SteamVR and starts the program that shows the keyboard and the subtitles inside it.
use crate::config::VrConfig;
use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The file in which SteamVR says where it is.
fn paths_file() -> Option<PathBuf> {
    if let Some(file) = std::env::var_os("VR_PATHREG_OVERRIDE") {
        return Some(file.into());
    }
    let folder = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(
            || Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")),
            |folder| Some(folder.into()),
        )?
    };
    Some(folder.join("openvr/openvrpaths.vrpath"))
}

/// SteamVR's own library, or nothing when SteamVR is not installed.
pub fn steamvr_library() -> Option<PathBuf> {
    let text = std::fs::read_to_string(paths_file()?).ok()?;
    let paths: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let name = if cfg!(windows) {
        "bin/win64/openvr_api.dll"
    } else {
        "bin/linux64/libopenvr_api.so"
    };
    paths["runtime"]
        .as_array()?
        .iter()
        .filter_map(|folder| Some(PathBuf::from(folder.as_str()?).join(name)))
        .find(|library| library.is_file())
}

/// Starts the VR program. It ends by itself when SteamVR is not running or the settings say so.
fn start() -> Result<()> {
    let program = std::env::current_exe()?
        .with_file_name(format!("smalltalkai-vr{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    // Only so that Linux does not keep an ended program in its list.
    std::thread::Builder::new()
        .name("vr-program".into())
        .stack_size(64 * 1024)
        .spawn(move || child.wait())?;
    Ok(())
}

/// Called when the service starts, with no `old` settings, and when the settings change.
/// A running VR program reads changes by itself.
pub fn follow(old: Option<&VrConfig>, new: &VrConfig) {
    let was = old.is_some_and(|old| old.enabled);
    if new.enabled == was || steamvr_library().is_none() {
        return;
    }
    if let Err(error) = start() {
        tracing::warn!(%error, "the VR program did not start");
    }
}
