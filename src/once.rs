//! Other settings for one "media" command. The saved settings are read, what was asked for is
//! changed in that copy, and the command runs with it. The settings file is never written here.
use crate::admin::Feature;
use crate::choose::{self, Computer};
use crate::config::{AppConfig, ModelSelectionMode, SpeechProvider};
use crate::places::Place;
use anyhow::{bail, Context, Result};
use reader_core::routing::{Binding, Selection, SelectionMode};
use reader_core::OcrProvider;
use serde_json::Value;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct Wish {
    /// The language, such as en or ar. Without --model, the model you chose for it is used.
    #[arg(long)]
    pub language: Option<String>,
    /// Another downloaded model, by its ID or name in "assets list". Settings stay as they are.
    #[arg(long)]
    pub model: Option<String>,
    /// Where the model runs: cpu, gpu, cuda, vulkan, dawn, or an ID from the list.
    #[arg(long, value_name = "PLACE")]
    pub on: Option<String>,
    /// Change any other setting for this run, such as --set speech.processing_mode=one_shot. The
    /// names are those of the settings file. Can be used several times.
    #[arg(long, value_name = "NAME=VALUE")]
    pub set: Vec<String>,
}

/// The settings for one command.
#[derive(Debug)]
pub struct Once {
    pub config: AppConfig,
    pub warnings: Vec<String>,
}

impl Wish {
    /// The code and the name of the language.
    pub fn language(&self) -> Result<Option<(String, String)>> {
        self.language.as_deref().map(choose::language).transpose()
    }

    /// The saved settings with only the changes of --set.
    pub fn preset(&self) -> Result<Option<Once>> {
        if self.set.is_empty() {
            return Ok(None);
        }
        let mut config = AppConfig::load()?;
        apply(&mut config, &self.set)?;
        Ok(Some(Once {
            config,
            warnings: Vec::new(),
        }))
    }

    /// For recordings and pictures. Nothing when nothing was asked for.
    pub fn settings(&self, feature: Feature) -> Result<Option<Once>> {
        let preset = self.preset()?;
        if self.language.is_none() && self.model.is_none() && self.on.is_none() {
            return Ok(preset);
        }
        let config = match preset {
            Some(preset) => preset.config,
            None => AppConfig::load()?,
        };
        let computer = Computer::new(crate::modules::inventory(&config), feature);
        self.once(config, &computer, feature).map(Some)
    }

    fn once(&self, config: AppConfig, computer: &Computer, feature: Feature) -> Result<Once> {
        let language = self.language()?;
        let code = language.as_ref().map(|(code, _)| code.as_str());
        let mut once = Once {
            warnings: Vec::new(),
            config,
        };
        let online = match feature {
            Feature::Ocr => !matches!(once.config.reading.ocr.provider, OcrProvider::LocalPaddle),
            _ => {
                let route = code.unwrap_or("single");
                once.config.speech.provider_for(route) == SpeechProvider::RemoteOpenAiCompatible
            }
        };
        if online && self.model.is_none() {
            anyhow::ensure!(
                self.on.is_none(),
                "an online service does this here, so --on needs --model"
            );
            return Ok(once);
        }
        let wanted = match &self.model {
            Some(wanted) => wanted.clone(),
            None => usual_model(&once.config, computer, feature, language.as_ref())?,
        };
        let model = computer.downloaded(&wanted)?;
        if let Some((code, name)) = &language {
            computer.check_language(model, code, name)?;
        }
        if self.model.is_none() && self.on.is_none() && feature == Feature::Stt {
            // The settings already say where the model of this language runs.
            return Ok(once);
        }
        let id = model["id"].as_str().unwrap_or_default().to_owned();
        let saved = choose::binding(&once.config, feature, &id);
        let on = self.on.as_deref();
        let place = if on.is_none() && saved.as_ref().is_some_and(|one| one.runtime.is_some()) {
            None
        } else {
            // A model that is in use already stays where it runs.
            let here = on
                .is_none()
                .then(|| here(&once.config, computer, feature, code, &id));
            Some(match here.flatten() {
                Some(place) => place,
                None => computer.place(model, on, &mut once.warnings)?,
            })
        };
        if feature == Feature::Ocr {
            let ocr = &mut once.config.reading.ocr;
            ocr.provider = OcrProvider::LocalPaddle;
            ocr.selection = Selection {
                mode: SelectionMode::SingleModel,
                single: Binding {
                    model: Some(id),
                    ..saved.unwrap_or_default()
                },
                ..Default::default()
            };
        } else {
            let speech = &mut once.config.speech;
            if speech.selection_mode != ModelSelectionMode::SingleModel {
                // The language of one model for everything was not chosen.
                speech.transcription_language = "auto".into();
            }
            speech.selection_mode = ModelSelectionMode::SingleModel;
            speech.single_model_filename = Some(id);
            speech.provider = SpeechProvider::Local;
        }
        if let Some(place) = place {
            choose::put(&mut once.config, feature, None, &place)?;
        }
        Ok(once)
    }
}

fn apply(config: &mut AppConfig, changes: &[String]) -> Result<()> {
    for change in changes {
        let (name, text) = change
            .split_once('=')
            .with_context(|| format!("\"{change}\" has no \"=\"; write --set NAME=VALUE"))?;
        let name = name.trim();
        // Nobody should have to put quotes around a text, or know which settings are texts.
        let text_wanted = config.get(name).is_ok_and(|now| now.is_string());
        let value = match serde_json::from_str(text) {
            Ok(value) if !text_wanted => value,
            _ => Value::from(text),
        };
        if let Err(error) = config.set([(name, value)]) {
            let similar = similar(config, name);
            if config.get(name).is_err() && !similar.is_empty() {
                bail!(
                    "there is no setting {name}. Similar: {}",
                    similar.join(", ")
                );
            }
            return Err(error).with_context(|| format!("--set {change}"));
        }
    }
    Ok(())
}

/// Settings with the last part of this name in theirs.
fn similar(config: &AppConfig, name: &str) -> Vec<String> {
    fn names(value: &Value, at: &str, all: &mut Vec<String>) {
        match value.as_object().filter(|inner| !inner.is_empty()) {
            Some(inner) => {
                for (key, value) in inner {
                    let dot = if at.is_empty() { "" } else { "." };
                    names(value, &format!("{at}{dot}{key}"), all);
                }
            }
            None => all.push(at.to_owned()),
        }
    }
    let mut all = Vec::new();
    names(
        &serde_json::to_value(config).unwrap_or_default(),
        "",
        &mut all,
    );
    let last = name.rsplit('.').next().unwrap_or(name).to_lowercase();
    all.retain(|one| !last.is_empty() && one.contains(&last));
    all.truncate(6);
    all
}

/// Where the settings run this model now, if they use it.
fn here(
    config: &AppConfig,
    computer: &Computer,
    feature: Feature,
    language: Option<&str>,
    model: &str,
) -> Option<Place> {
    if feature != Feature::Stt {
        return None;
    }
    if !choose::several(config, feature) {
        let same = config.speech.single_model_filename.as_deref() == Some(model);
        return same.then(|| computer.saved_place(config, feature, None))?;
    }
    let all = choose::per_language(config, feature);
    let mut same = all.iter().filter(|(_, one)| one == model);
    let own = same
        .clone()
        .find(|(code, _)| Some(code.as_str()) == language);
    let (code, _) = own.or_else(|| same.next())?;
    computer.saved_place(config, feature, Some(code))
}

/// The model the settings use. With one for each language, the language has to be known, unless
/// all of them have the same one.
fn usual_model(
    config: &AppConfig,
    computer: &Computer,
    feature: Feature,
    language: Option<&(String, String)>,
) -> Result<String> {
    let kind = if feature == Feature::Ocr {
        "ocr"
    } else {
        "stt"
    };
    let nothing = || {
        format!(
            "no model is chosen for this. Add --model with one of \"assets list --for {kind} --installed\""
        )
    };
    if !choose::several(config, feature) {
        let single = match feature {
            Feature::Ocr => &config.reading.ocr.selection.single.model,
            _ => &config.speech.single_model_filename,
        };
        return single.clone().with_context(nothing);
    }
    let all = choose::per_language(config, feature);
    if let Some((code, name)) = language {
        let own = all.into_iter().find(|(known, _)| known == code);
        return own.map(|(_, model)| model).with_context(|| {
            format!(
                "no model is chosen for {name}. {}",
                computer.advice(code, name, true)
            )
        });
    }
    let (_, first) = all.first().with_context(nothing)?;
    anyhow::ensure!(
        all.iter().all(|(_, model)| model == first),
        "each language has its own model here, so --on also needs --language or --model"
    );
    Ok(first.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::InferenceDevice;
    use serde_json::json;

    const NANO: &str = "cohere-transcribe-2-nano-q4_k.gguf";
    const BETTER: &str = "cohere-transcribe-2-nano-q8_0.gguf";

    fn computer(feature: Feature) -> Computer {
        let model = |id: &str, feature: &str, engine: &str, languages: Value| json!({"id": id, "feature": feature, "engine": engine, "installed": true, "languages": languages});
        let engine = |feature: &str, engine: &str, backend: &str, installed: bool| json!({"id": format!("{engine}-{backend}"), "feature": feature, "engine": engine, "backend": backend, "installed": installed, "action_asset": "nvidia-runtime"});
        let mut missing = model("canary-1b-v2-q4_k.gguf", "stt", "crispasr", json!(["fr"]));
        missing["installed"] = json!(false);
        Computer::without_cards(
            json!({
                "models": [
                    model(NANO, "stt", "crispasr", json!(["en", "ar"])),
                    model(BETTER, "stt", "crispasr", json!(["en", "ar"])),
                    missing,
                    model("paddle-ar-en", "ocr", "paddleocr", json!(["en", "ar"])),
                ],
                "runtimes": [
                    engine("stt", "crispasr", "cpu", true),
                    engine("stt", "crispasr", "vulkan", true),
                    engine("stt", "crispasr", "cuda", false),
                    json!({"id": "paddle-cpu", "feature": "ocr", "engine": "paddleocr", "backend": "cpu", "installed": true}),
                ],
                "vulkan_adapters": [{"id": "card", "name": "RTX", "kind": 1, "vendor_id": 0x10de}],
                "cpu_name": "A processor",
            }),
            feature,
        )
    }
    fn saved() -> AppConfig {
        let mut config = AppConfig::default();
        let speech = &mut config.speech;
        speech.selection_mode = ModelSelectionMode::FollowKeyboard;
        for code in ["en", "ar"] {
            speech
                .language_models
                .insert(code.into(), Some(NANO.into()));
            speech
                .language_devices
                .insert(code.into(), InferenceDevice::Cpu);
            speech
                .language_runtimes
                .insert(code.into(), Some("crispasr-cpu".into()));
        }
        config
    }
    fn ask(config: &AppConfig, language: &str, model: &str, on: &str) -> Result<Once> {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let wish = Wish {
            language: some(language),
            model: some(model),
            on: some(on),
            set: Vec::new(),
        };
        wish.once(config.clone(), &computer(Feature::Stt), Feature::Stt)
    }

    #[test]
    fn a_named_model_runs_where_it_was_asked_to() {
        for on in ["gpu", "vulkan", "card"] {
            let once = ask(&saved(), "en", BETTER, on).unwrap();
            let speech = &once.config.speech;
            assert_eq!(speech.model_filename_for("en"), Some(BETTER));
            assert_eq!(speech.inference_device, InferenceDevice::Gpu);
            assert_eq!(speech.vulkan_adapter.as_deref(), Some("card"));
            assert!(speech.runtime_dir.contains("crispasr-vulkan"));
            assert!(once.warnings.is_empty());
        }
        // Without a place, a model the settings use stays where it is. Others get the card.
        let device = |model| {
            let once = ask(&saved(), "", model, "").unwrap();
            once.config.speech.inference_device
        };
        assert_eq!(device(NANO), InferenceDevice::Cpu);
        assert_eq!(device(BETTER), InferenceDevice::Gpu);
        let once = ask(&saved(), "", BETTER, "cpu").unwrap();
        assert_eq!(once.config.speech.inference_device, InferenceDevice::Cpu);
        assert_eq!(once.config.speech.transcription_language, "auto");
        // It says how to get the engine, and runs on the card in the meantime.
        let once = ask(&saved(), "", BETTER, "cuda").unwrap();
        assert!(once.warnings[0].contains("assets install nvidia-runtime"));
        assert_eq!(once.config.speech.inference_device, InferenceDevice::Gpu);
    }

    #[test]
    fn the_chosen_model_can_run_elsewhere_without_being_named() {
        // Both languages have the same model, so nobody has to say which.
        let once = ask(&saved(), "", "", "vulkan").unwrap();
        assert_eq!(once.config.speech.model_filename_for(""), Some(NANO));
        assert_eq!(once.config.speech.inference_device, InferenceDevice::Gpu);
        let mut config = saved();
        let models = &mut config.speech.language_models;
        models.insert("ar".into(), Some(BETTER.into()));
        let error = ask(&config, "", "", "gpu").unwrap_err().to_string();
        assert!(error.contains("--language or --model"), "{error}");
        let once = ask(&config, "Arabic", "", "gpu").unwrap();
        assert_eq!(once.config.speech.model_filename_for("ar"), Some(BETTER));
        // Only a language: the settings stay in charge.
        assert_eq!(ask(&config, "ar", "", "").unwrap().config, config);
    }

    #[test]
    fn any_setting_can_be_changed_as_plain_text() {
        let set = |changes: &[&str]| {
            let mut config = saved();
            let changes: Vec<String> = changes.iter().map(|one| one.to_string()).collect();
            apply(&mut config, &changes).map(|()| config)
        };
        let config = set(&[
            "speech.processing_mode=one_shot",
            "speech.idle_worker_timeout_secs=5",
            "speech.watchdog.enabled=false",
            "cleanup.prompt=42",
        ])
        .unwrap();
        assert_eq!(config.speech.idle_worker_timeout_secs, 5);
        assert!(!config.speech.watchdog.enabled);
        // A text stays one, also when it looks like a number.
        assert_eq!(config.cleanup.prompt, "42");
        assert_eq!(
            serde_json::to_value(config.speech.processing_mode).unwrap(),
            "one_shot"
        );
        let error = |change| format!("{:#}", set(&[change]).unwrap_err());
        let wrong = error("idle_worker_timeout=5");
        assert!(wrong.contains("speech.idle_worker_timeout_secs"), "{wrong}");
        assert!(error("speech.processing_mode").contains("NAME=VALUE"));
        assert!(error("speech.processing_mode=fast").contains("--set"));
        // The limits of the settings file hold here too.
        assert!(error("speech.idle_worker_timeout_secs=0").contains("must be positive"));
    }

    #[test]
    fn a_few_words_are_enough_for_one_downloaded_model() {
        let once = ask(&saved(), "", "cohere q8", "gpu").unwrap();
        assert_eq!(once.config.speech.model_filename_for(""), Some(BETTER));
        // Two fit, so neither is taken.
        let error = ask(&saved(), "", "cohere", "").unwrap_err().to_string();
        assert!(error.contains(BETTER) && error.contains(NANO), "{error}");
    }

    #[test]
    fn what_is_impossible_is_refused_with_a_way_out() {
        let error = |language, model| {
            let asked = ask(&saved(), language, model, "");
            asked.unwrap_err().to_string()
        };
        let missing = error("", "canary-1b-v2-q4_k.gguf");
        assert!(missing.contains("assets install canary"), "{missing}");
        let french = error("fr", "");
        assert!(french.contains("no model is chosen for French"), "{french}");
        assert!(error("fr", BETTER).contains("has no French"));
    }

    #[test]
    fn an_online_service_gives_way_to_a_named_model() {
        let mut config = saved();
        config.speech.selection_mode = ModelSelectionMode::SingleModel;
        config.speech.provider = SpeechProvider::RemoteOpenAiCompatible;
        assert!(ask(&config, "", "", "gpu").is_err());
        assert_eq!(ask(&config, "fr", "", "").unwrap().config, config);
        let once = ask(&config, "", NANO, "").unwrap();
        assert_eq!(once.config.speech.provider, SpeechProvider::Local);
    }

    #[test]
    fn a_picture_model_gets_its_own_engine() {
        let wish = Wish {
            model: Some("paddle-ar-en".into()),
            on: Some("cpu".into()),
            ..Default::default()
        };
        let here = computer(Feature::Ocr);
        let once = wish.once(saved(), &here, Feature::Ocr).unwrap();
        let single = &once.config.reading.ocr.selection.single;
        assert_eq!(single.model.as_deref(), Some("paddle-ar-en"));
        assert_eq!(single.runtime.as_deref(), Some("paddle-cpu"));
    }
}
