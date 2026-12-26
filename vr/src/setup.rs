//! Tells SteamVR to start this program together with itself.
use crate::openvr::{OpenVr, Part};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

const KEY: &str = "smalltalkai.vr";

/// What SteamVR reads about this program.
fn manifest(program: &Path) -> serde_json::Value {
    let system = if cfg!(windows) { "windows" } else { "linux" };
    serde_json::json!({
        "source": "builtin",
        "applications": [{
            "app_key": KEY,
            "launch_type": "binary",
            format!("binary_path_{system}"): program,
            "is_dashboard_overlay": true,
            "strings": {"en_us": {
                "name": "SmallTalkAI",
                "description": "Subtitles, and a keyboard with voice typing",
            }},
        }],
    })
}
fn file() -> Result<PathBuf> {
    let settings = smalltalkai::config::AppConfig::config_path();
    Ok(settings
        .parent()
        .context("the settings have no folder")?
        .join("smalltalkai.vrmanifest"))
}

/// Starts together with SteamVR from now on, or no longer. Works while SteamVR is closed.
pub fn register(library: &Path, on: bool) -> Result<()> {
    let (file, program) = (file()?, std::env::current_exe()?);
    let text = serde_json::to_string_pretty(&manifest(&program))?;
    let same = std::fs::read_to_string(&file).is_ok_and(|old| old == text);
    if same == on {
        return Ok(());
    }
    if on {
        std::fs::write(&file, text)?;
    }
    let done = OpenVr::start(library, Part::Utility)?.register(&file, KEY, on);
    if done.is_err() || !on {
        // Tried again next time.
        let _ = std::fs::remove_file(&file);
    }
    done
}
