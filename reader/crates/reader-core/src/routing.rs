//! Shared engine capabilities and language routing. No runtime loading or desktop access.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};

/// How often Supertonic refines its sound when nobody chose a number. With 8 or 12 it takes
/// longer, and DNSMOS, which rates speech as listeners do, heard no difference in 80 sentences.
pub const SUPERTONIC_STEPS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Stt,
    Tts,
    Ocr,
}
impl Feature {
    pub fn id(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Tts => "tts",
            Self::Ocr => "ocr",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SelectionMode {
    #[default]
    SingleModel,
    FollowKeyboard,
    AutoDetect,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    #[default]
    Cpu,
    Gpu,
}
pub const WEBGPU_ADAPTER_ENV: &str = "SMALLTALKAI_WEBGPU_ADAPTER_INDEX";
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    pub base_url: String,
    pub model: String,
    pub voice: String,
    pub format: String,
    pub key_slot: Option<String>,
    pub timeout_ms: u64,
}
impl Default for Connection {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            base_url: String::new(),
            model: String::new(),
            voice: String::new(),
            format: "wav".into(),
            key_slot: None,
            timeout_ms: 60_000,
        }
    }
}
impl Connection {
    pub fn validate(&self, feature: Feature) -> Result<()> {
        let operation = if feature == Feature::Stt {
            "audio/transcriptions"
        } else {
            "audio/speech"
        };
        let url = crate::provider_url::operation(&self.base_url, operation)?;
        crate::provider_prompts::validate(&self.prompt)?;
        if feature == Feature::Stt {
            crate::provider_url::validate_stt_transport(&url)?;
        }
        anyhow::ensure!(
            self.model.len() <= 256 && self.voice.len() <= 256,
            "Remote model or voice is too long"
        );
        anyhow::ensure!(
            matches!(self.format.as_str(), "wav" | "pcm"),
            "Remote speech format must be wav or pcm"
        );
        anyhow::ensure!(
            (1000..=300000).contains(&self.timeout_ms),
            "Remote timeout must be between 1000 and 300000 milliseconds"
        );
        if let Some(slot) = &self.key_slot {
            crate::secrets::validate_slot(slot)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RemoteRoute {
    pub enabled: bool,
    pub primary: Connection,
    pub fallback_to_local: bool,
}
impl RemoteRoute {
    pub fn validate(&self, feature: Feature) -> Result<()> {
        if self.enabled {
            self.primary.validate(feature)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteRoute>,
    pub device: Device,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webgpu_adapter: Option<u32>,
    pub runtime: Option<String>,
    pub model: Option<String>,
    pub voice: Option<String>,
    /// The language "one model" reads in; `None` or `auto` detects it from the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub steps: Option<u32>,
    pub speed_percent: Option<u16>,
    pub lowercase: bool,
    pub currency_words: bool,
    pub clean_text: bool,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            remote: None,
            device: Device::Cpu,
            webgpu_adapter: None,
            runtime: None,
            model: None,
            voice: None,
            language: None,
            steps: None,
            speed_percent: None,
            lowercase: false,
            currency_words: true,
            clean_text: true,
        }
    }
}
impl Binding {
    pub fn webgpu_adapter_index(&self) -> Option<u32> {
        (self.device == Device::Gpu
            && matches!(
                self.runtime.as_deref(),
                Some("sherpa-webgpu" | "paddle-webgpu")
            ))
        .then_some(self.webgpu_adapter)
        .flatten()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Selection {
    pub mode: SelectionMode,
    pub single: Binding,
    pub languages: BTreeMap<String, Binding>,
}
impl Selection {
    pub fn binding(&self, language: Option<&str>) -> Binding {
        match self.mode {
            SelectionMode::SingleModel => self.single.clone(),
            SelectionMode::FollowKeyboard | SelectionMode::AutoDetect => language
                .and_then(|l| self.languages.get(&primary(l)))
                .cloned()
                .unwrap_or_default(),
        }
    }
    /// Gives every model an engine that can run it: on the processor, where each of them works.
    /// Returns what was changed, for people who write the settings file by hand.
    pub fn fit(&mut self, feature: Feature) -> Vec<String> {
        let registry = registry();
        let mut notes = Vec::new();
        for binding in std::iter::once(&mut self.single).chain(self.languages.values_mut()) {
            let chosen = binding.runtime.as_deref();
            let runtimes = || registry.runtimes.iter().filter(|r| r.feature == feature);
            let Some(runtime) = runtimes().find(|r| Some(&*r.id) == chosen) else {
                continue;
            };
            let model = binding.model.as_deref().and_then(|id| {
                let mut models = registry.models.iter().filter(|m| m.feature == feature);
                models.find(|m| m.id == id)
            });
            let fits = model.is_none_or(|model| model.engine == runtime.engine);
            if fits && (binding.device != Device::Gpu || runtime.backend != "cpu") {
                continue;
            }
            let engine = model.map_or(&runtime.engine, |model| &model.engine);
            let Some(cpu) = runtimes().find(|r| r.engine == *engine && r.backend == "cpu") else {
                continue;
            };
            notes.push(if fits {
                format!(
                    "{} runs only on the processor, so \"gpu\" is not used",
                    cpu.id
                )
            } else {
                format!(
                    "{} cannot run on {}, so it runs on the processor with {}",
                    model.map_or("this model", |model| &model.id),
                    runtime.id,
                    cpu.id
                )
            });
            binding.runtime = Some(cpu.id.clone());
            binding.device = Device::Cpu;
            binding.webgpu_adapter = None;
        }
        notes
    }
    /// The language chosen for "one model", which ends all guessing.
    pub fn fixed_language(&self) -> Option<&str> {
        self.single
            .language
            .as_deref()
            .filter(|language| self.mode == SelectionMode::SingleModel && *language != "auto")
    }
    pub fn validate(&self, feature: Feature) -> Result<()> {
        anyhow::ensure!(
            self.mode != SelectionMode::AutoDetect || feature == Feature::Tts,
            "Text language detection is only available for TTS"
        );
        anyhow::ensure!(self.languages.len() <= 128, "Too many keyboard assignments");
        for (lang, binding) in self
            .languages
            .iter()
            .map(|(l, b)| (l.as_str(), b))
            .chain([("single", &self.single)])
        {
            anyhow::ensure!(
                !binding.lowercase
                    || (feature == Feature::Tts && binding.model.as_deref() == Some("kokoro")),
                "Lowercase text is only supported by Kokoro"
            );
            if let Some(remote) = &binding.remote {
                remote.validate(feature)?;
            }
            if let Some(speed) = binding.speed_percent {
                anyhow::ensure!(
                    feature == Feature::Tts && (50..=200).contains(&speed),
                    "Speech speed must be between 50 and 200 percent and requires TTS"
                );
            }
            if binding.voice.is_some() || binding.steps.is_some() {
                anyhow::ensure!(feature == Feature::Tts, "Voice options require a TTS model");
                match binding.model.as_deref() {
                    Some("kokoro") => {
                        anyhow::ensure!(
                            binding.steps.is_none(),
                            "Steps are only supported by Supertonic"
                        );
                        if let Some(voice) = binding.voice.as_deref() {
                            anyhow::ensure!(
                                crate::kokoro::find(voice).is_some(),
                                "Unsupported Kokoro voice"
                            );
                        }
                    }
                    Some("supertonic3") => {
                        if let Some(voice) = binding.voice.as_deref() {
                            anyhow::ensure!(
                                (0..10).any(|id| voice == format!("sid:{id}")),
                                "Unsupported Supertonic voice"
                            );
                        }
                        anyhow::ensure!(
                            binding.steps.is_none_or(|steps| (5..=12).contains(&steps)),
                            "Supertonic steps must be between 5 and 12"
                        );
                    }
                    Some(id) if crate::speakers::of(id).is_some() => {
                        anyhow::ensure!(
                            binding.steps.is_none(),
                            "Steps are only supported by Supertonic"
                        );
                        anyhow::ensure!(
                            binding
                                .voice
                                .as_deref()
                                .is_none_or(|voice| crate::speakers::find(id, voice).is_some()),
                            "This model has no voice with that name"
                        );
                    }
                    Some(id) if crate::own::is_id(feature, id) => {
                        anyhow::ensure!(
                            binding.steps.is_none(),
                            "Steps are only supported by Supertonic"
                        );
                        anyhow::ensure!(
                            binding.voice.as_deref().is_none_or(|voice| voice
                                .strip_prefix("sid:")
                                .is_some_and(|id| id.parse::<u16>().is_ok())),
                            "A voice of an added model is written as sid:0, sid:1 and so on"
                        );
                    }
                    _ => anyhow::bail!("Voice options require a supported TTS model"),
                }
            }
            anyhow::ensure!(
                !lang.is_empty()
                    && lang.len() <= 32
                    && lang
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "Invalid keyboard language"
            );
            if let Some(id) = &binding.runtime {
                let runtime = registry()
                    .runtimes
                    .into_iter()
                    .find(|r| r.id == *id && r.feature == feature)
                    .context("Unsupported runtime")?;
                anyhow::ensure!(
                    binding.device != Device::Gpu || runtime.backend != "cpu",
                    "Selected runtime supports CPU only"
                );
                if let Some(model) = binding
                    .model
                    .as_ref()
                    .filter(|id| !crate::own::is_id(feature, id))
                {
                    let model = registry()
                        .models
                        .into_iter()
                        .find(|m| m.id == *model && m.feature == feature)
                        .context("Unsupported model")?;
                    anyhow::ensure!(
                        runtime.engine == model.engine,
                        "Runtime and model are incompatible"
                    );
                }
            }
            if let Some(id) = &binding.model {
                // The folder of an added model can be deleted at any time.
                anyhow::ensure!(
                    crate::own::is_id(feature, id)
                        || registry()
                            .models
                            .iter()
                            .any(|m| m.id == *id && m.feature == feature),
                    "Unsupported model"
                );
            }
        }
        Ok(())
    }
}
pub fn primary(language: &str) -> String {
    language
        .split(['-', '_'])
        .next()
        .unwrap_or(language)
        .to_ascii_lowercase()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Runtime {
    pub id: String,
    pub feature: Feature,
    pub engine: String,
    pub backend: String,
    pub label: String,
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_assets: BTreeMap<String, String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub feature: Feature,
    pub engine: String,
    pub label: String,
    pub languages: Vec<String>,
    pub asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paddle: Option<crate::paddle::PaddleProfile>,
    /// Its speakers by name. Those of Kokoro and Supertonic are listed elsewhere.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voices: Vec<String>,
    /// Added by hand, so `asset` is its folder. See [`crate::own`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// Added by hand, and its makers do not allow earning money with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private_only: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registry {
    pub runtimes: Vec<Runtime>,
    pub models: Vec<Model>,
}
pub fn registry() -> Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    let mut registry = REGISTRY.get_or_init(read_registry).clone();
    registry.models.extend(crate::own::models());
    registry
}

fn read_registry() -> Registry {
    let mut registry: Registry =
        serde_json::from_str(include_str!("../../../../assets/catalog/modules.json"))
            .expect("validated module registry");
    for model in &mut registry.models {
        let speakers = crate::speakers::of(&model.id).unwrap_or_default();
        model.voices = speakers.iter().map(|voice| voice.id.clone()).collect();
    }
    for runtime in &mut registry.runtimes {
        if let Some(asset) = runtime.platform_assets.get(std::env::consts::OS) {
            runtime.asset = Some(asset.clone());
        }
    }
    registry
        .runtimes
        .retain(|runtime| runtime.asset.is_some() || runtime.platform_assets.is_empty());
    #[cfg(target_os = "android")]
    registry.runtimes.retain(|runtime| {
        runtime
            .asset
            .as_deref()
            .is_some_and(|id| bundled_asset(id).is_some())
    });
    registry
}

#[derive(Deserialize)]
pub(crate) struct AssetReceipt {
    id: String,
    sha256: String,
    pub(crate) required: Vec<String>,
    #[serde(default)]
    pub(crate) dependencies: Vec<String>,
}

pub(crate) fn asset_receipt(id: &str) -> Option<&'static AssetReceipt> {
    static CATALOG: OnceLock<Vec<AssetReceipt>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            serde_json::from_str(include_str!("../../../../assets/catalog/downloads.json"))
                .expect("validated asset catalog")
        })
        .iter()
        .find(|asset| asset.id == id)
}

pub fn asset_installed(id: &str, assets: &std::path::Path) -> bool {
    // A folder somebody added is only in the registry while it is complete.
    let own = std::path::Path::new(id);
    if own.is_absolute() {
        return own.is_dir();
    }
    bundled_asset(id).is_some() || receipt_matches(id, &assets.join(id))
}

pub(crate) fn runtime_asset_installed(id: &str, assets: &std::path::Path) -> bool {
    // The app package holds complete runtimes, and only those.
    if cfg!(target_os = "android") {
        return bundled_asset(id).is_some();
    }
    asset_installed(id, assets)
        && asset_receipt(id).is_some_and(|asset| {
            asset
                .dependencies
                .iter()
                .all(|id| asset_installed(id, assets))
        })
}

fn receipt_matches(id: &str, directory: &std::path::Path) -> bool {
    let Some(asset) = asset_receipt(id) else {
        return false;
    };
    std::fs::read_to_string(directory.join(".verified"))
        .is_ok_and(|receipt| receipt == asset.sha256)
        && asset
            .required
            .iter()
            .all(|file| directory.join(file).exists())
}

/// Android installs every native file of the app, workers included, in one folder. Its path
/// changes with each update, so what the settings keep for a dictation runtime is a name.
#[cfg(target_os = "android")]
pub fn bundled_asset(id: &str) -> Option<std::path::PathBuf> {
    let native = crate::phone::native()?;
    let named = |file: &str| {
        native
            .join(file)
            .is_file()
            .then(|| std::path::Path::new("/android").join(id))
    };
    match id {
        "sherpa-cpu" => Some(native),
        "crispasr-cpu" => named("libcrispasr.so"),
        "crispasr-vulkan" => named("libggml-vulkan.so"),
        "parakeet-cpu" => named("libparakeet.so"),
        _ => None,
    }
}

#[cfg(not(target_os = "android"))]
pub fn bundled_asset(id: &str) -> Option<std::path::PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let folder = executable.parent()?;
    let mut places = vec![folder.join("bundled-runtimes")];
    // A program started from `target/release` uses the runtimes the checkout has already made.
    if let (Some("debug" | "release"), Some(checkout)) = (
        folder.file_name().and_then(|name| name.to_str()),
        folder.ancestors().nth(2),
    ) {
        places.push(checkout.join(format!(
            "artifacts/bundled-runtimes-{}",
            std::env::consts::OS
        )));
    }
    places
        .into_iter()
        .map(|place| place.join(id))
        .find(|directory| receipt_matches(id, directory) || bundled_dawn_matches(id, directory))
}

#[cfg(not(target_os = "android"))]
fn bundled_dawn_matches(id: &str, directory: &std::path::Path) -> bool {
    matches!(id, "paddle-webgpu-linux" | "paddle-webgpu-windows")
        && std::fs::read_to_string(directory.join(".verified")).is_ok_and(|receipt| {
            receipt == "source:onnxruntime:fab30a46491a40f5e4c968b80e8a59acbbb91b53"
        })
        && asset_receipt(id).is_some_and(|asset| {
            asset
                .required
                .iter()
                .all(|file| directory.join(file).is_file())
        })
}

pub fn asset_directory(id: &str, assets: &std::path::Path) -> std::path::PathBuf {
    bundled_asset(id).unwrap_or_else(|| assets.join(id))
}

pub fn bundled_default(feature: Feature) -> Option<Runtime> {
    let id = match feature {
        Feature::Stt if cfg!(target_os = "android") => "crispasr-cpu",
        Feature::Stt => "parakeet-vulkan",
        Feature::Tts => "sherpa-cpu",
        Feature::Ocr => "paddle-cpu",
    };
    registry().runtimes.into_iter().find(|runtime| {
        runtime.id == id
            && runtime
                .asset
                .as_deref()
                .is_some_and(|id| bundled_asset(id).is_some())
    })
}

pub fn runtime_installed(runtime: &Runtime, assets: &std::path::Path) -> bool {
    match &runtime.asset {
        Some(id) => runtime_asset_installed(id, assets),
        None => false,
    }
}
pub fn resolve(
    selection: &Selection,
    feature: Feature,
    language: Option<&str>,
    assets: &std::path::Path,
) -> Result<(Runtime, Model)> {
    selection.validate(feature)?;
    let binding = selection.binding(language);
    let registry = registry();
    let runtime = binding.runtime.as_ref().and_then(|id| {
        registry
            .runtimes
            .iter()
            .find(|r| r.id == *id && r.feature == feature)
    });
    let model = binding.model.as_ref().and_then(|id| {
        registry
            .models
            .iter()
            .find(|r| r.id == *id && r.feature == feature)
    });
    let default = if binding.runtime.is_none() {
        bundled_default(feature)
    } else {
        None
    };
    let runtime = runtime.or(default.as_ref());
    let runtime_ready = runtime.is_some_and(|r| runtime_installed(r, assets));
    let model_ready = model.is_some_and(|m| asset_installed(&m.asset, assets));
    anyhow::ensure!(
        runtime_ready && model_ready,
        "{}: runtime {} · model {}{}. Open Settings.",
        feature.id().to_uppercase(),
        if runtime_ready { "✓" } else { "missing" },
        if model_ready { "✓" } else { "missing" },
        match language {
            Some(code) if selection.mode != SelectionMode::SingleModel =>
                format!(" for the language \"{code}\""),
            _ => String::new(),
        }
    );
    let runtime = runtime.unwrap().clone();
    let model = model.unwrap().clone();
    if selection.mode != SelectionMode::SingleModel {
        let code = primary(language.context("Keyboard language unavailable")?);
        anyhow::ensure!(
            model.languages.is_empty() || model.languages.contains(&code),
            "{} model does not support keyboard language {code}",
            feature.id().to_uppercase()
        );
    }
    Ok((runtime, model))
}

impl From<Device> for crate::DevicePreference {
    fn from(device: Device) -> Self {
        match device {
            Device::Cpu => Self::Cpu,
            Device::Gpu => Self::Gpu,
        }
    }
}

impl crate::AppConfig {
    /// Speculate using a configured language only; never create a general route.
    pub fn prewarm_config(&self, feature: Feature, language: Option<&str>) -> Result<Self> {
        if feature != Feature::Tts || self.speech.selection.mode != SelectionMode::AutoDetect {
            return self.routed(feature, language);
        }
        let complete = |binding: &&Binding| binding.runtime.is_some() && binding.model.is_some();
        let (language, _) = self
            .speech
            .selection
            .languages
            .get_key_value("en")
            .filter(|(_, binding)| complete(binding))
            .or_else(|| {
                self.speech
                    .selection
                    .languages
                    .iter()
                    .find(|(_, binding)| complete(binding))
            })
            .context("TTS: choose a runtime and model for a language in Settings")?;
        self.routed(feature, Some(language))
    }
    pub fn routed_text(&self, text: &str, keyboard: Option<&str>) -> Result<Self> {
        let language = if self.speech.selection.mode == SelectionMode::FollowKeyboard {
            keyboard.unwrap_or(&self.speech.language).to_owned()
        } else {
            crate::language::resolve(text)
        };
        self.routed_guess(text, &language)
    }
    /// Routes text whose language is a guess. A voice that lacks that language still
    /// reads the text when it knows the letters.
    pub fn routed_guess(&self, text: &str, language: &str) -> Result<Self> {
        self.routed(Feature::Tts, Some(language)).or_else(|error| {
            crate::language::latin(text)
                .then(|| self.routed(Feature::Tts, Some("en")).ok())
                .flatten()
                .ok_or(error)
        })
    }
    pub fn routed(&self, feature: Feature, language: Option<&str>) -> Result<Self> {
        let mut config = self.clone();
        let defaults = self.speech.route_defaults.clone().unwrap_or_else(|| {
            crate::config::SpeechRouteDefaults {
                provider: self.speech.provider.clone(),
                key_slot: self.speech.key_slot.clone(),
                use_feature_key: self.speech.use_feature_key,
                fallback_to_local: self.speech.fallback_to_local,
            }
        });
        config.speech.provider = defaults.provider.clone();
        config.speech.key_slot = defaults.key_slot.clone();
        config.speech.use_feature_key = defaults.use_feature_key;
        config.speech.fallback_to_local = defaults.fallback_to_local;
        config.speech.route_defaults = Some(defaults);
        let binding = self.speech.selection.binding(language);
        let fixed = (feature == Feature::Tts)
            .then(|| self.speech.selection.fixed_language())
            .flatten();
        let language = fixed.or(language);
        let mut explicit_remote = false;
        if feature == Feature::Tts {
            if let Some(remote) = &binding.remote {
                if remote.enabled {
                    explicit_remote = true;
                    remote.validate(feature)?;
                    config.speech.provider = crate::SpeechProvider::OpenAiCompatible {
                        base_url: remote.primary.base_url.clone(),
                        model: remote.primary.model.clone(),
                        voice: remote.primary.voice.clone(),
                        format: remote.primary.format.clone(),
                        instructions: remote.primary.prompt.clone(),
                    };
                    config.speech.key_slot = remote.primary.key_slot.clone();
                    config.speech.use_feature_key = false;
                    config.speech.fallback_to_local = remote.fallback_to_local;
                } else {
                    config.speech.provider = crate::SpeechProvider::LocalKokoro;
                }
            }
            if matches!(
                config.speech.provider,
                crate::SpeechProvider::OpenAiCompatible { .. }
            ) {
                if config.speech.fallback_to_local {
                    let mut local = self.clone();
                    local.speech.route_defaults = None;
                    local.speech.provider = crate::SpeechProvider::LocalKokoro;
                    local.speech.selection.mode = SelectionMode::SingleModel;
                    local.speech.selection.single = binding.clone();
                    local.speech.selection.single.remote = None;
                    match local.routed(feature, language) {
                        Ok(local) => {
                            config.speech.model_dir = local.speech.model_dir;
                            config.speech.runtime_dir = local.speech.runtime_dir;
                            config.speech.device = local.speech.device;
                            config.speech.voice = local.speech.voice;
                        }
                        Err(_) if explicit_remote => {
                            config.speech.model_dir =
                                crate::config::data_dir().join("unconfigured-local-fallback");
                            config.speech.runtime_dir = config.speech.model_dir.clone();
                        }
                        Err(_) => {}
                    }
                }
                config.speech.selection.single = binding;
                config.speech.language = language
                    .map(primary)
                    .unwrap_or_else(|| self.speech.language.clone());
                return Ok(config);
            }
        }
        let assets = crate::config::data_dir()
            .parent()
            .context("Reader data has no parent")?
            .join("assets");
        match feature {
            Feature::Tts
                if matches!(
                    config.speech.provider,
                    crate::SpeechProvider::LocalKokoro | crate::SpeechProvider::LocalSupertonic
                ) =>
            {
                let (runtime, model) = resolve(&self.speech.selection, feature, language, &assets)?;
                config.speech.key_slot = None;
                config.speech.runtime_dir = asset_directory(
                    &runtime.asset.context("Speech runtime has no asset")?,
                    &assets,
                );
                config.speech.model_dir = assets.join(model.asset);
                let binding = self.speech.selection.binding(language);
                config.speech.selection.single = binding.clone();
                config.speech.speed = f32::from(binding.speed_percent.unwrap_or(100)) / 100.0;
                config.speech.device = if runtime.backend == "cpu" {
                    crate::DevicePreference::Cpu
                } else {
                    binding.device.into()
                };
                config.speech.language = language
                    .map(primary)
                    .unwrap_or_else(|| self.speech.language.clone());
                if model.id == "supertonic3" {
                    config.speech.provider = crate::SpeechProvider::LocalSupertonic;
                    config.speech.voice = binding.voice.clone().unwrap_or_else(|| "sid:0".into());
                } else if model.own {
                    config.speech.provider = crate::SpeechProvider::LocalKokoro;
                    config.speech.voice = binding.voice.clone().unwrap_or_else(|| "sid:0".into());
                } else if let Some(speakers) = crate::speakers::of(&model.id) {
                    config.speech.provider = crate::SpeechProvider::LocalKokoro;
                    config.speech.voice = binding
                        .voice
                        .clone()
                        .unwrap_or_else(|| speakers[0].id.clone());
                } else {
                    config.speech.provider = crate::SpeechProvider::LocalKokoro;
                    config.speech.voice = crate::kokoro::voice_for(
                        binding.voice.as_deref(),
                        &primary(&config.speech.language),
                    )
                    .into();
                }
                anyhow::ensure!(
                    model.languages.is_empty()
                        || model.languages.contains(&primary(&config.speech.language)),
                    "{} has no voice for the language \"{}\"; choose another model for it",
                    model.label,
                    config.speech.language
                );
            }
            Feature::Ocr => {
                let local = matches!(self.ocr.provider, crate::OcrProvider::LocalPaddle);
                if !local && !self.ocr.fallback_to_local {
                    return Ok(config);
                }
                let (runtime, model) =
                    match resolve(&self.ocr.selection, feature, language, &assets) {
                        Ok(assignment) => assignment,
                        Err(error) if local => return Err(error),
                        Err(_) => return Ok(config),
                    };
                config.ocr.model_dir = assets.join(&model.asset);
                config.ocr.runtime_dir =
                    asset_directory(&runtime.asset.context("OCR runtime has no asset")?, &assets);
                let binding = self.ocr.selection.binding(language);
                config.ocr.selection.single = binding.clone();
                config.ocr.device = binding.device.into();
            }
            _ => {}
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_language_routing_selects_independent_remote_models_voices_and_keys() {
        let mut config = crate::AppConfig::default();
        config.speech.selection.mode = SelectionMode::AutoDetect;
        for language in ["en", "ar"] {
            config.speech.selection.languages.insert(
                language.into(),
                Binding {
                    remote: Some(RemoteRoute {
                        enabled: true,
                        primary: Connection {
                            base_url: format!("https://{language}.example/v1"),
                            model: format!("{language}-tts"),
                            voice: format!("{language}-voice"),
                            key_slot: Some(format!("tts.{language}.primary")),
                            ..Default::default()
                        },
                        fallback_to_local: false,
                    }),
                    ..Default::default()
                },
            );
        }
        config.validate().unwrap();
        let ar = config.routed(Feature::Tts, Some("ar")).unwrap();
        let en = ar.routed(Feature::Tts, Some("en")).unwrap();
        assert_eq!(ar.speech.key_slot.as_deref(), Some("tts.ar.primary"));
        assert_eq!(en.speech.key_slot.as_deref(), Some("tts.en.primary"));
        assert!(!en.speech.use_feature_key);
        match en.speech.provider {
            crate::SpeechProvider::OpenAiCompatible {
                model,
                voice,
                base_url,
                ..
            } => {
                assert_eq!(model, "en-tts");
                assert_eq!(voice, "en-voice");
                assert_eq!(base_url, "https://en.example/v1");
            }
            _ => panic!("expected remote route"),
        }
        assert!(
            ar.routed(Feature::Tts, Some("fr")).is_err(),
            "an unassigned language must not inherit the preceding remote server"
        );
        assert_eq!(config.speech.selection.mode, SelectionMode::AutoDetect);
    }

    #[test]
    fn automatic_languages_never_inherit_a_general_assignment() {
        let selection: Selection = serde_json::from_value(serde_json::json!({
            "mode":"auto_detect",
            "single":{"runtime":"sherpa-cpu","model":"kokoro"},
            "languages":{"en":{"runtime":"sherpa-cpu","model":"kokoro","speed_percent":130}}
        }))
        .unwrap();
        assert_eq!(selection.binding(Some("ar")), Binding::default());
        assert_eq!(selection.binding(None), Binding::default());
        assert_eq!(
            selection.binding(Some("en-US")).model.as_deref(),
            Some("kokoro")
        );
    }
    #[test]
    fn language_routes_have_no_implicit_fallback() {
        let mut selection = Selection {
            mode: SelectionMode::FollowKeyboard,
            ..Default::default()
        };
        selection.languages.insert(
            "en".into(),
            Binding {
                device: Device::Cpu,
                runtime: Some("sherpa-cpu".into()),
                model: Some("kokoro".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            selection.binding(Some("en-US")).model.as_deref(),
            Some("kokoro")
        );
        assert_eq!(selection.binding(Some("ar")), Binding::default());
        selection.validate(Feature::Tts).unwrap();
        assert!(selection.validate(Feature::Ocr).is_err());
    }
    #[test]
    fn language_speed_is_independent_and_validated() {
        let mut selection = Selection {
            mode: SelectionMode::AutoDetect,
            ..Default::default()
        };
        selection.languages.insert(
            "ar".into(),
            Binding {
                speed_percent: Some(90),
                ..Default::default()
            },
        );
        selection.languages.insert(
            "en".into(),
            Binding {
                speed_percent: Some(130),
                ..Default::default()
            },
        );
        assert_eq!(selection.binding(Some("en-US")).speed_percent, Some(130));
        assert_eq!(selection.binding(Some("ar")).speed_percent, Some(90));
        let value = serde_json::to_value(&selection).unwrap();
        assert_eq!(
            serde_json::from_value::<Selection>(value).unwrap(),
            selection
        );
        selection.validate(Feature::Tts).unwrap();
        selection.languages.get_mut("ar").unwrap().speed_percent = Some(201);
        assert!(selection.validate(Feature::Tts).is_err());
        selection.languages.get_mut("ar").unwrap().speed_percent = Some(49);
        assert!(selection.validate(Feature::Tts).is_err());
        assert_eq!(
            serde_json::from_str::<Binding>("{}").unwrap().speed_percent,
            None
        );
        let ocr = Selection {
            single: Binding {
                speed_percent: Some(100),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(ocr.validate(Feature::Ocr).is_err());
    }
    #[test]
    fn follow_keyboard_ocr_uses_english_and_arabic_paddle_models() {
        let assets = tempfile::tempdir().unwrap();
        let registry = registry();
        let runtime_asset = registry
            .runtimes
            .iter()
            .find(|r| r.id == "paddle-cpu")
            .unwrap()
            .asset
            .clone()
            .unwrap();
        let mut selection = Selection {
            mode: SelectionMode::FollowKeyboard,
            ..Default::default()
        };
        for (language, model) in [("en", "paddle-pp-ocrv6-small-rec"), ("ar", "paddle-ar-en")] {
            let asset = &registry
                .models
                .iter()
                .find(|m| m.id == model)
                .unwrap()
                .asset;
            for id in [runtime_asset.as_str(), asset.as_str()] {
                let receipt = asset_receipt(id).unwrap();
                let directory = assets.path().join(id);
                std::fs::create_dir_all(&directory).unwrap();
                std::fs::write(directory.join(".verified"), &receipt.sha256).unwrap();
                for file in &receipt.required {
                    let path = directory.join(file);
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, []).unwrap();
                }
            }
            selection.languages.insert(
                language.into(),
                Binding {
                    device: Device::Cpu,
                    runtime: Some("paddle-cpu".into()),
                    model: Some(model.into()),
                    ..Default::default()
                },
            );
        }
        let resolved = |keyboard| {
            resolve(&selection, Feature::Ocr, Some(keyboard), assets.path())
                .map(|(_, model)| model.id)
        };
        assert_eq!(resolved("en-US").unwrap(), "paddle-pp-ocrv6-small-rec");
        assert_eq!(resolved("ar-SA").unwrap(), "paddle-ar-en");
        // PP-OCRv6 does not cover Arabic, so it can never be bound to Arabic.
        let v6 = registry
            .models
            .iter()
            .find(|m| m.id == "paddle-pp-ocrv6-small-rec")
            .unwrap();
        assert!(!v6.languages.iter().any(|l| l == "ar"));
        assert!(resolved("ja-JP").is_err());
    }
    #[test]
    fn incompatible_pair_is_rejected() {
        let s = Selection {
            single: Binding {
                device: Device::Cpu,
                runtime: Some("sherpa-cpu".into()),
                model: Some("ocr-eng".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(s.validate(Feature::Tts).is_err());
    }

    #[test]
    fn a_model_on_an_engine_that_cannot_run_it_goes_to_the_processor() {
        let on_card = |model: &str| Binding {
            device: Device::Gpu,
            runtime: Some("sherpa-webgpu".into()),
            webgpu_adapter: Some(1),
            model: Some(model.into()),
            ..Default::default()
        };
        let mut selection = Selection {
            single: on_card("phonon"),
            languages: BTreeMap::from([("ar".into(), on_card("supertonic3"))]),
            ..Default::default()
        };
        assert!(selection.validate(Feature::Tts).is_err());
        assert_eq!(selection.fit(Feature::Tts).len(), 1);
        selection.validate(Feature::Tts).unwrap();
        assert_eq!(selection.single.runtime.as_deref(), Some("phonon-cpu"));
        assert_eq!(selection.single.device, Device::Cpu);
        assert_eq!(selection.languages["ar"], on_card("supertonic3"));
        // An engine without a graphics card that is told to use one.
        selection.single.device = Device::Gpu;
        assert_eq!(selection.fit(Feature::Tts).len(), 1);
        assert_eq!(selection.single.device, Device::Cpu);
        assert!(selection.fit(Feature::Tts).is_empty());
    }

    #[test]
    fn a_chosen_language_ends_guessing_only_for_one_model() {
        let mut selection = Selection::default();
        selection.single.language = Some("auto".into());
        assert_eq!(selection.fixed_language(), None);
        selection.single.language = Some("es".into());
        assert_eq!(selection.fixed_language(), Some("es"));
        let mut config = crate::AppConfig::default();
        config.speech.provider = crate::SpeechProvider::OpenAiCompatible {
            base_url: "http://server.example/v1".into(),
            model: "tts-1".into(),
            voice: "alloy".into(),
            format: "wav".into(),
            instructions: String::new(),
        };
        config.speech.fallback_to_local = false;
        config.speech.selection = selection.clone();
        let route = config.routed_text("Almost homee", Some("ar")).unwrap();
        assert_eq!(route.speech.language, "es");
        selection.mode = SelectionMode::AutoDetect;
        assert_eq!(selection.fixed_language(), None);
    }

    #[test]
    fn speech_options_round_trip_and_are_validated_per_model() {
        let old: Binding = serde_json::from_str(r#"{"model":"kokoro"}"#).unwrap();
        assert_eq!(old.voice, None);
        assert_eq!(old.steps, None);
        assert!(!old.lowercase);
        assert!(old.currency_words);
        assert!(old.clean_text);
        let serialized = serde_json::to_value(&old).unwrap();
        assert_eq!(serialized["clean_text"], true);
        assert_eq!(serde_json::from_value::<Binding>(serialized).unwrap(), old);
        let mut selection = Selection {
            single: Binding {
                model: Some("supertonic3".into()),
                voice: Some("sid:9".into()),
                steps: Some(12),
                ..Default::default()
            },
            ..Default::default()
        };
        let value = serde_json::to_value(&selection).unwrap();
        assert_eq!(value["single"]["voice"], "sid:9");
        assert_eq!(value["single"]["steps"], 12);
        assert_eq!(
            serde_json::from_value::<Selection>(value).unwrap(),
            selection
        );
        assert!(selection.validate(Feature::Tts).is_ok());
        selection.single.steps = Some(13);
        assert!(selection.validate(Feature::Tts).is_err());
        selection.single.steps = Some(5);
        selection.single.voice = Some("af_heart".into());
        assert!(selection.validate(Feature::Tts).is_err());
        selection.single.model = Some("kokoro".into());
        assert!(selection.validate(Feature::Tts).is_err());
        selection.single.steps = None;
        assert!(selection.validate(Feature::Tts).is_ok());
        selection.single.lowercase = true;
        assert!(selection.validate(Feature::Tts).is_ok());
        selection.single.model = Some("supertonic3".into());
        selection.single.voice = None;
        assert!(selection.validate(Feature::Tts).is_err());
        assert!(selection.validate(Feature::Ocr).is_err());
    }
}
