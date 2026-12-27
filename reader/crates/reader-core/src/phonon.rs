//! What a Phonon voice folder holds, read from its files. The models are Gradium's; a folder is
//! one as Hugging Face hands it out, from our list or downloaded by hand.
use crate::own::{Kind, Problem, Voice};
use serde_json::Value;
use std::path::Path;

/// Where the speakers of a model are, the first folder winning, and the one it always has.
const FOLDERS: [&str; 2] = ["voices", "embeddings"];
const DEFAULT: &str = "default-voice.safetensors";
/// The small copy first. Both sound the same.
const WEIGHTS: [&str; 2] = ["model.q8.gguf", "model.safetensors"];
const TOKENIZER: &str = "tokenizer.json";
const CONFIG: &str = "config.json";
/// Kept with a copy, because they hold what its makers allow.
const TERMS: [&str; 3] = ["README.md", "LICENSE", "NOTICE"];

/// `None` when the folder is something else.
pub(crate) fn find(directory: &Path) -> Option<Result<Voice, Problem>> {
    let config = std::fs::read(directory.join(CONFIG)).ok()?;
    let config: Value = serde_json::from_slice(&config).ok()?;
    if !config["flow_lm"].is_object() || !config["mimi"].is_object() {
        return None;
    }
    let has = |file: &str| directory.join(file).is_file();
    let Some(weights) = WEIGHTS.into_iter().find(|file| has(file)) else {
        return Some(Err(Problem::Missing(WEIGHTS[0])));
    };
    if !has(TOKENIZER) {
        return Some(Err(Problem::Missing(TOKENIZER)));
    }
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    Some(Ok(Voice {
        kind: Kind::Phonon,
        model: weights.to_owned(),
        data: false,
        lexicons: Vec::new(),
        rules: Vec::new(),
        languages: list(&config["languages"]).iter().filter_map(text).collect(),
        speakers: speakers(directory, &config),
        gain_db: 0.0,
    }))
}

/// Names as the engine knows them.
fn speakers(directory: &Path, config: &Value) -> Vec<String> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    };
    // The smallest models know a few voices by heart and take no others.
    for voice in list(&config["voices"]) {
        add(voice["name"].as_str().unwrap_or_default().to_owned());
    }
    for conditioner in list(&config["conditioners"]) {
        if conditioner["name"] == "voice" {
            for value in list(&conditioner["lut"]["possible_values"]) {
                add(value.as_str().unwrap_or_default().to_owned());
            }
        }
    }
    if directory.join(DEFAULT).is_file() {
        add("default".into());
    }
    for folder in FOLDERS {
        for file in crate::own::names(&directory.join(folder)) {
            if let Some(name) = file.strip_suffix(".safetensors") {
                add(name.to_owned());
            }
        }
    }
    names
}

/// Everything of a copy that is worth keeping, besides the weights.
pub(crate) fn files(directory: &Path) -> Vec<String> {
    [CONFIG, TOKENIZER, DEFAULT]
        .into_iter()
        .chain(FOLDERS)
        .chain(TERMS)
        .filter(|name| directory.join(name).exists())
        .map(str::to_owned)
        .collect()
}
