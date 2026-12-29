//! Starts using a model: which engine it gets and where it runs. For Settings and the command line.
use crate::admin::Feature;
use crate::config::{AppConfig, InferenceDevice, ModelSelectionMode};
use crate::places::{self, Place};
use anyhow::{Context, Result};
use reader_core::routing::{self, SelectionMode};
use serde::Serialize;
use serde_json::{json, Value};

/// The kind of model a feature uses, as in the inventory.
fn kind(feature: Feature) -> &'static str {
    match feature {
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => "stt",
        Feature::Tts | Feature::Say | Feature::LiveTalk => "tts",
        Feature::Ocr => "ocr",
    }
}

/// The voice or picture choice a feature uses now. One without its own shares that of reading aloud.
fn selection(config: &AppConfig, feature: Feature) -> Option<&routing::Selection> {
    let reading = &config.reading;
    let usual = &reading.speech.selection;
    match feature {
        Feature::Tts => Some(usual),
        Feature::Say => Some(reading.say.selection.as_ref().unwrap_or(usual)),
        Feature::LiveTalk => Some(reading.live_talk.selection.as_ref().unwrap_or(usual)),
        Feature::Ocr => Some(&reading.ocr.selection),
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => None,
    }
}

fn own_selection(config: &mut AppConfig, feature: Feature) -> Option<&mut routing::Selection> {
    let reading = &mut config.reading;
    let usual = &mut reading.speech.selection;
    match feature {
        Feature::Tts => Some(usual),
        // Its first own voice starts from the ones that read aloud.
        Feature::Say => Some(reading.say.selection.get_or_insert_with(|| usual.clone())),
        Feature::LiveTalk => {
            let own = &mut reading.live_talk.selection;
            Some(own.get_or_insert_with(|| usual.clone()))
        }
        Feature::Ocr => Some(&mut reading.ocr.selection),
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => None,
    }
}

/// Whether each language has a model of its own.
fn several(config: &AppConfig, feature: Feature) -> bool {
    match selection(config, feature) {
        Some(selection) => selection.mode != SelectionMode::SingleModel,
        None => {
            feature == Feature::Stt
                && config.speech.selection_mode != ModelSelectionMode::SingleModel
        }
    }
}

/// The engines and cards of this computer, for one feature.
pub struct Computer {
    modules: Value,
    dawn: Value,
    kind: &'static str,
}
impl Computer {
    pub fn new(modules: Value, feature: Feature) -> Self {
        let kind = kind(feature);
        let dawn = if kind == "stt" {
            Value::Null
        } else {
            json!(crate::modules::scan_webgpu_adapters())
        };
        Self {
            modules,
            dawn,
            kind,
        }
    }
    fn model(&self, id: &str) -> Option<&Value> {
        let mut models = self.modules["models"].as_array()?.iter();
        models.find(|model| model["feature"] == self.kind && model["id"] == id)
    }
    fn places(&self, engine: &str) -> Vec<Place> {
        let phone = cfg!(target_os = "android");
        places::places(&self.modules, &self.dawn, self.kind, engine, phone)
    }
    /// What to type for each place, and its name.
    pub fn names(&self, engine: &str) -> Value {
        let places = self.places(engine);
        let named = places.iter();
        named
            .map(|one| (places::word(&places, one), json!(one.name)))
            .collect()
    }
    /// Where the model of a feature runs, as something to type.
    pub fn runs_on(&self, config: &AppConfig, feature: Feature) -> Option<String> {
        let (places, at) = self.now(config, feature, None)?;
        Some(places::word(&places, &places[at]))
    }
    /// Where a model could run, and which of these it does: the one for `language`, or the one for
    /// everything. Nothing when that is not how the feature chooses.
    fn now(
        &self,
        config: &AppConfig,
        feature: Feature,
        language: Option<&str>,
    ) -> Option<(Vec<Place>, usize)> {
        if several(config, feature) != language.is_some() {
            return None;
        }
        let registry = routing::registry();
        let runtime_at = |folder: &std::path::Path| {
            crate::modules::stt_runtime_at(&registry, folder).map(|runtime| runtime.id.clone())
        };
        let (model, on_cpu, runtime, card) = if let Some(words) = feature.words() {
            let own = words.of(config);
            let model = crate::subtitles::model(own).to_owned();
            let found = crate::modules::subtitles_runtime(config, own);
            let runtime = found.and_then(|(folder, _)| runtime_at(&folder));
            let on_cpu = own.device == InferenceDevice::Cpu;
            (model, on_cpu, runtime, own.graphics_card.clone())
        } else if let Some(selection) = selection(config, feature) {
            let one = language.map_or(Some(&selection.single), |code| {
                selection.languages.get(code)
            })?;
            let card = one.webgpu_adapter.map(|index| format!("webgpu:{index}"));
            let on_cpu = one.device == routing::Device::Cpu;
            (one.model.clone()?, on_cpu, one.runtime.clone(), card)
        } else {
            let speech = &config.speech;
            let model = match language {
                Some(code) => speech.language_models.get(code)?.clone()?,
                None => speech.single_model_filename.clone()?,
            };
            let path = config.model_dir_path().join(&model);
            let code = language.unwrap_or_default();
            let folder = crate::modules::stt_runtime_for_model(config, code, &path);
            let runtime = folder.and_then(|folder| runtime_at(&folder));
            let own = speech.language_devices.get(code).copied();
            let on_cpu = own.unwrap_or(speech.inference_device) == InferenceDevice::Cpu;
            (model, on_cpu, runtime, speech.vulkan_adapter.clone())
        };
        let places = self.places(self.model(&model)?["engine"].as_str()?);
        let now = places::current(&places, on_cpu, runtime.as_deref(), card.as_deref())?;
        let at = places.iter().position(|one| one == now)?;
        Some((places, at))
    }
}

/// Saves where a model runs, as the "Runs on" list of the app does.
fn put(feature: Feature, language: Option<&str>, place: &Place) -> Result<()> {
    let device = if place.id == "cpu" {
        InferenceDevice::Cpu
    } else {
        InferenceDevice::Gpu
    };
    let vulkan = (place.backend == "vulkan").then(|| place.id.clone());
    AppConfig::update(|config| {
        if let Some(words) = feature.words() {
            let listener = words.of_mut(config);
            listener.device = device;
            listener.runtime = Some(place.runtime.clone());
            listener.graphics_card = vulkan;
        } else if let Some(selection) = own_selection(config, feature) {
            let one = match language {
                Some(code) => selection.languages.entry(code.to_owned()).or_default(),
                None => &mut selection.single,
            };
            one.runtime = Some(place.runtime.clone());
            one.device = match device {
                InferenceDevice::Cpu => routing::Device::Cpu,
                InferenceDevice::Gpu => routing::Device::Gpu,
            };
            one.webgpu_adapter = place.webgpu.map(u32::try_from).transpose()?;
        } else if let Some(code) = language {
            let (speech, code) = (&mut config.speech, code.to_owned());
            speech
                .language_runtimes
                .insert(code.clone(), Some(place.runtime.clone()));
            speech.language_devices.insert(code, device);
            speech.vulkan_adapter = vulkan.or(speech.vulkan_adapter.take());
        } else {
            let registry = routing::registry();
            let runtime = registry.runtimes.iter().find(|r| r.id == place.runtime);
            let folder = runtime
                .and_then(crate::modules::stt_runtime_path)
                .context("the engine has no folder")?;
            config.speech.runtime_dir = folder.to_string_lossy().into_owned();
            config.speech.inference_device = device;
            if vulkan.is_some() {
                config.speech.vulkan_adapter = vulkan;
            }
        }
        Ok(())
    })
}

#[derive(Debug, Serialize)]
pub struct Used {
    using: String,
    /// Empty when the engine of the model is not known.
    runs_on: String,
    can_run_on: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Why a place that was asked for is not among those that are there.
fn why_not(computer: &Computer, engine: &str, model: &str, wish: &str) -> String {
    let backend = if wish == "dawn" { "webgpu" } else { wish };
    let runtimes = computer.modules["runtimes"]
        .as_array()
        .into_iter()
        .flatten();
    let missing = runtimes
        .filter(|one| one["feature"] == computer.kind && one["engine"] == engine)
        .find(|one| one["backend"] == backend && one["installed"] != true)
        .and_then(|one| one["action_asset"].as_str());
    match missing {
        Some(asset) => format!(
            "{model} needs an engine for {wish} that is not downloaded; \"assets install {asset}\" gets it"
        ),
        None => format!("{model} cannot run on {wish} here"),
    }
}

/// Uses a downloaded model. When it cannot run where `wish` says, it runs where it can, and a
/// warning tells so. With `language`, only the model of that language changes.
pub fn use_model(
    feature: Feature,
    id: &str,
    language: Option<&str>,
    wish: Option<&str>,
) -> Result<Used> {
    crate::modules::fit_computer()?;
    let before = AppConfig::load()?;
    let computer = Computer::new(crate::modules::inventory(&before), feature);
    let model = computer
        .model(id)
        .context("there is no such model for this; \"assets list --for ...\" names them")?;
    anyhow::ensure!(
        model["installed"] == true,
        "{id} is not downloaded; \"assets install {id}\" gets it"
    );
    let engine = model["engine"].as_str().unwrap_or_default();
    let places = computer.places(engine);
    anyhow::ensure!(
        !places.is_empty(),
        "{id} needs the engine {engine}, which is not downloaded; \"assets list\" names it under \"runtimes\""
    );
    let mut warnings = Vec::new();
    let language = language.map(routing::primary);
    let language = language.as_deref();
    if let Some(code) = language {
        anyhow::ensure!(
            several(&before, feature),
            "one model is used for every language here. Set \"{}\" in the settings file first",
            match feature {
                Feature::Stt => "speech.selection_mode\" to \"follow_keyboard",
                Feature::Ocr => "reading.ocr.selection.mode\" to \"follow_keyboard",
                Feature::Say => "reading.say.selection.mode\" to \"auto_detect",
                Feature::LiveTalk => "reading.live_talk.selection.mode\" to \"auto_detect",
                Feature::Tts => "reading.speech.selection.mode\" to \"auto_detect",
                _ => anyhow::bail!("this always uses one model; leave out --language"),
            }
        );
        let known = model["languages"].as_array();
        anyhow::ensure!(
            known.is_none_or(|all| all.is_empty() || all.iter().any(|one| one == code)),
            "{id} does not know the language {code}"
        );
    } else if several(&before, feature) {
        warnings.push(format!(
            "each language had its own model; now {id} is used for all of them. \
             --language changes only one"
        ));
    }
    let was = computer.now(&before, feature, language);
    let was = was.map(|(mut places, at)| places.swap_remove(at));
    match language {
        Some(code) => {
            select_for(feature, code, id)?;
            let same = was
                .as_ref()
                .and_then(|was| places::wished(&places, &was.id));
            let place = same.or_else(|| usual(&places)).context("no place")?;
            put(feature, language, place)?;
        }
        None => select(feature, id)?,
    }
    let gpu = |place: &Place| place.id != "cpu";
    if let Some(wish) = wish {
        let place = places::wished(&places, wish).or_else(|| {
            let why = why_not(&computer, engine, id, &wish.trim().to_lowercase());
            let other = usual(&places)?;
            warnings.push(format!("{why}. It runs on {}", other.name));
            Some(other)
        });
        put(feature, language, place.context("no place")?)?;
    }
    let now = computer.now(&AppConfig::load()?, feature, language);
    let now = now.map(|(mut places, at)| places.swap_remove(at));
    if let (None, Some(was), Some(now)) = (wish, &was, &now) {
        if gpu(was) && !gpu(now) {
            warnings.push(format!(
                "{id} cannot run on {}. It runs on {}",
                was.name, now.name
            ));
        }
    }
    Ok(Used {
        using: id.to_owned(),
        runs_on: now.map_or_else(String::new, |now| places::word(&places, &now)),
        can_run_on: computer.names(engine),
        warnings,
    })
}

/// The graphics card when there is a real one, else the processor.
fn usual(places: &[Place]) -> Option<&Place> {
    places::wished(places, "gpu")
        .filter(|card| !card.built_in)
        .or_else(|| places::wished(places, "cpu"))
        .or(places.first())
}

/// A model on this computer takes over from an online service, whose settings are kept.
fn leave_online(config: &mut AppConfig, feature: Feature, language: Option<&str>) {
    use reader_core::{OcrProvider, SpeechProvider};
    let reading = &mut config.reading;
    match (feature, language) {
        (Feature::Stt, None) => config.speech.provider = crate::config::SpeechProvider::Local,
        (Feature::Stt, Some(code)) => {
            if let Some(route) = config.speech.remote_languages.get_mut(code) {
                route.enabled = false;
            }
        }
        (Feature::Tts, _) => {
            if matches!(
                reading.speech.provider,
                SpeechProvider::OpenAiCompatible { .. }
            ) {
                let local = SpeechProvider::LocalKokoro;
                let online = std::mem::replace(&mut reading.speech.provider, local);
                reading.speech.saved_remote = Some(online);
            }
        }
        (Feature::Ocr, _) if !matches!(reading.ocr.provider, OcrProvider::LocalPaddle) => {
            let local = OcrProvider::LocalPaddle;
            let online = std::mem::replace(&mut reading.ocr.provider, local);
            reading.ocr.saved_remote = Some(online);
        }
        _ => {}
    }
}

/// Gives one language another model. Where it runs is saved after this.
fn select_for(feature: Feature, language: &str, model: &str) -> Result<()> {
    AppConfig::update(|config| {
        let code = language.to_owned();
        if let Some(selection) = own_selection(config, feature) {
            let one = routing::Binding {
                model: Some(model.to_owned()),
                ..Default::default()
            };
            selection.languages.insert(code, one);
        } else {
            let models = &mut config.speech.language_models;
            models.insert(code, Some(model.to_owned()));
        }
        leave_online(config, feature, Some(language));
        Ok(())
    })
}

/// Whether the model before this one could not have used a graphics card.
fn had_no_choice(config: &AppConfig, feature: Feature) -> bool {
    let registry = routing::registry();
    let before = selection(config, feature).and_then(|one| one.single.model.as_deref());
    let model = registry
        .models
        .iter()
        .find(|model| Some(&*model.id) == before);
    model.is_some_and(|model| {
        let mut runtimes = registry.runtimes.iter();
        !runtimes.any(|runtime| runtime.engine == model.engine && runtime.backend != "cpu")
    })
}

/// Uses a model for everything a feature does, and an engine that is installed. Nothing is
/// downloaded.
pub(crate) fn select(feature: Feature, model: &str) -> Result<()> {
    crate::modules::fit_computer()?;
    let before = AppConfig::load()?;
    select_model(feature, model)?;
    if feature.words().is_some() {
        return Ok(());
    }
    crate::modules::persist_auto_select(model)?;
    // The processor was not chosen, it was all there was. New models start on the graphics card.
    if !cfg!(target_os = "android") && feature != Feature::Ocr && had_no_choice(&before, feature) {
        let computer = Computer::new(crate::modules::inventory(&before), feature);
        let engine = computer.model(model).map(|one| &one["engine"]);
        let places = computer.places(engine.and_then(Value::as_str).unwrap_or_default());
        if let Some(card) = usual(&places).filter(|place| place.id != "cpu") {
            put(feature, None, card)?;
        }
    }
    Ok(())
}

/// The engine stays if it can run the model.
fn select_model(feature: Feature, model: &str) -> Result<()> {
    let feature_id = match feature {
        Feature::Stt | Feature::Subtitles | Feature::LiveTalkHearing => {
            let file = crate::models::catalog_for_config(&AppConfig::load()?)
                .into_iter()
                .find(|item| item.file == model)
                .map(|item| item.file)
                .context("unknown STT model ID; use \"assets list\"")?;
            return AppConfig::update(|config| {
                if let Some(words) = feature.words() {
                    let listener = words.of_mut(config);
                    // The recommended model is the default, so a better one later is used by itself.
                    listener.model = (file != crate::subtitles::RECOMMENDED).then_some(file);
                    listener.runtime = None;
                    listener.language = "auto".into();
                    return Ok(());
                }
                config.speech.selection_mode = ModelSelectionMode::SingleModel;
                config.speech.single_model_filename = Some(file);
                leave_online(config, feature, None);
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
        .context("unknown model ID for this feature; use \"assets list\"")?;
    AppConfig::update(|config| {
        let selection = own_selection(config, feature).context("not a voice or picture model")?;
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
        leave_online(config, feature, None);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_here_takes_over_from_an_online_service_and_its_settings_stay() {
        let mut config = AppConfig::default();
        let online = reader_core::SpeechProvider::OpenAiCompatible {
            base_url: "http://server.example/v1".into(),
            model: "tts-1".into(),
            voice: "alloy".into(),
            format: "wav".into(),
            instructions: String::new(),
        };
        config.reading.speech.provider = online.clone();
        config.speech.provider = crate::config::SpeechProvider::RemoteOpenAiCompatible;
        // The typing window has a voice of its own, so reading aloud stays online.
        leave_online(&mut config, Feature::Say, None);
        assert_eq!(config.reading.speech.provider, online);
        leave_online(&mut config, Feature::Tts, None);
        let speech = &config.reading.speech;
        assert_eq!(speech.provider, reader_core::SpeechProvider::LocalKokoro);
        assert_eq!(speech.saved_remote.as_ref(), Some(&online));
        leave_online(&mut config, Feature::Stt, None);
        assert_eq!(config.speech.provider, crate::config::SpeechProvider::Local);
    }
}
