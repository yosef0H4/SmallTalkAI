pub mod model;
pub mod process;
pub mod telemetry;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Cpu,
    Vulkan,
    Cuda,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Isolated,
    Single,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Options {
    pub backend: Backend,
    pub mode: Mode,
    pub runtime: PathBuf,
    pub model: PathBuf,
    pub audio: PathBuf,
}

impl Options {
    pub fn validated(mut self) -> Result<Self> {
        self.runtime = canonical(&self.runtime, "runtime folder")?;
        self.model = canonical(&self.model, "model file")?;
        self.audio = canonical(&self.audio, "WAV file")?;
        anyhow::ensure!(self.runtime.is_dir(), "Choose a Parakeet runtime folder");
        anyhow::ensure!(self.model.is_file(), "Choose a Parakeet GGUF file");
        anyhow::ensure!(self.audio.is_file(), "Choose a WAV file");
        model::library_path(&self.runtime)?;
        Ok(self)
    }
}

fn canonical(path: &Path, label: &str) -> Result<PathBuf> {
    anyhow::ensure!(!path.as_os_str().is_empty(), "Choose a {label}");
    let path = path
        .canonicalize()
        .with_context(|| format!("Cannot open {label}: {}", path.display()))?;
    // The native Parakeet file functions take normal UTF-8 paths.
    #[cfg(windows)]
    if let Some(path) = path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        return Ok(match path.strip_prefix(r"UNC\") {
            Some(unc) => PathBuf::from(format!(r"\\{unc}")),
            None => PathBuf::from(path),
        });
    }
    Ok(path)
}
