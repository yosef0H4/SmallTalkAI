use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DevicePreference {
    #[default]
    Cpu,
    Gpu,
}
impl DevicePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpeechProvider {
    #[default]
    LocalKokoro,
    LocalSupertonic,
    OpenAiCompatible {
        base_url: String,
        model: String,
        voice: String,
        format: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        instructions: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OcrProvider {
    #[default]
    LocalPaddle,
    OpenAiCompatible {
        base_url: String,
        model: String,
        api: OcrApi,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prompt: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OcrApi {
    #[default]
    ChatCompletions,
    Responses,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub speech: SpeechSettings,
    pub ocr: OcrSettings,
    pub playback: PlaybackSettings,
    pub say: SaySettings,
    pub live_talk: LiveTalkSettings,
    pub read_along: ReadAlongSettings,
    pub shortcuts: ShortcutSettings,
    pub selection_copy: SelectionCopySettings,
    pub selection_copy_overrides: Vec<SelectionCopyOverride>,
    pub privacy: PrivacySettings,
    pub server: ServerSettings,
    pub request_budgets: crate::request_budget::RequestBudgets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReadAlongAction {
    #[default]
    Key,
    Click,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadAlongSettings {
    /// Prefetch the next page while the current page is being spoken.
    pub prefetch: bool,
    /// Allow Windows to send window-targeted page turns while another app has focus.
    pub background_advance: bool,
    /// Key used to advance to the next page in key-action mode.
    pub advance_key: String,
    /// Recorded physical events; absent values retain the existing key assignment.
    pub sequence: Option<crate::recorded_action::RecordedAction>,
    /// How the user triggers a page advance: a key press or a click.
    pub action: ReadAlongAction,
    /// Delay after an advance action before OCR starts, in milliseconds.
    pub delay_ms: u16,
    /// Maximum number of OCR retries after an advance action.
    pub retry_count: u8,
}

impl Default for ReadAlongSettings {
    fn default() -> Self {
        Self {
            prefetch: true,
            background_advance: true,
            advance_key: "Space".into(),
            sequence: None,
            action: ReadAlongAction::Key,
            delay_ms: 900,
            retry_count: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeechRouteDefaults {
    pub provider: SpeechProvider,
    pub key_slot: Option<String>,
    pub use_feature_key: bool,
    pub fallback_to_local: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeechSettings {
    pub processing_mode: crate::processing::ProcessingMode,
    pub excluded_words: Vec<String>,
    #[serde(skip)]
    pub route_defaults: Option<SpeechRouteDefaults>,
    pub saved_remote: Option<SpeechProvider>,
    pub key_slot: Option<String>,
    pub use_feature_key: bool,
    pub selection: crate::routing::Selection,
    pub provider: SpeechProvider,
    /// Retry transient remote failures, then use the installed local speech assignment.
    pub fallback_to_local: bool,
    pub voice: String,
    pub language: String,
    pub speed: f32,
    pub device: DevicePreference,
    pub model_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub worker_library: Option<PathBuf>,
}

impl Default for SpeechSettings {
    fn default() -> Self {
        Self {
            processing_mode: Default::default(),
            excluded_words: Vec::new(),
            route_defaults: None,
            saved_remote: None,
            key_slot: None,
            use_feature_key: true,
            selection: crate::routing::Selection {
                mode: crate::routing::SelectionMode::AutoDetect,
                ..Default::default()
            },
            provider: SpeechProvider::default(),
            fallback_to_local: true,
            voice: "af_heart".into(),
            language: "en-us".into(),
            speed: 1.0,
            device: DevicePreference::Cpu,
            model_dir: data_dir().join("models/kokoro-multi-lang-v1_0"),
            runtime_dir: data_dir().join("runtime"),
            worker_library: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrSettings {
    pub saved_remote: Option<OcrProvider>,
    pub idle_timeout_secs: u16,
    pub selection: crate::routing::Selection,
    pub provider: OcrProvider,
    /// Retry transient remote failures, then use the installed local OCR assignment.
    pub fallback_to_local: bool,
    pub language: String,
    pub model_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub device: DevicePreference,
    pub worker_library: Option<PathBuf>,
}

impl Default for OcrSettings {
    fn default() -> Self {
        Self {
            saved_remote: None,
            selection: Default::default(),
            idle_timeout_secs: 300,
            provider: OcrProvider::default(),
            fallback_to_local: true,
            language: "eng".into(),
            model_dir: data_dir().join("../assets/paddle-ar-en"),
            runtime_dir: data_dir().join("../assets/sherpa-cpu"),
            device: DevicePreference::Cpu,
            worker_library: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    /// Seconds the TTS worker may remain ready after a job.
    pub keep_warm_seconds: u16,
    /// Saved playback endpoint ID. None follows the system default.
    pub output_device: Option<String>,
    pub max_buffer_seconds: u8,
    pub sentence_gap_ms: u16,
    pub auto_dismiss_seconds: u8,
    /// Silence before the first words, for calls and headphones that wake up slowly.
    #[serde(skip)]
    pub lead_ms: u16,
    /// Plays on all of these and nowhere else, instead of on `output_device`: words meant for a
    /// call must never come out of another device.
    #[serde(skip)]
    pub only_on: Option<Vec<String>>,
}

/// What the typing box does about a word that looks misspelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Spelling {
    Off,
    /// A red line under it.
    #[default]
    Mark,
    /// The likely word is written instead.
    Fix,
}

/// The box that says what is typed into it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaySettings {
    /// Its own voices. None uses those that read aloud.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<crate::routing::Selection>,
    /// It speaks on both of these, such as a virtual cable that a call uses as its microphone, and
    /// headphones. Which is which does not matter. None is silent.
    pub output_device: Option<String>,
    pub second_output_device: Option<String>,
    pub lead_ms: u16,
    /// How it says things, apart from how text is read aloud: another voice may need other rules.
    pub speed_percent: u16,
    /// Leaves out links, code and symbols.
    pub clean_text: bool,
    pub currency_words: bool,
    pub excluded_words: Vec<String>,
    /// Keeps the box open and ready for the next words.
    pub keep_open: bool,
    /// New words wait for those being said. Otherwise they take their place, like changing your
    /// mind in the middle of a sentence.
    pub finish_first: bool,
    pub spelling: Spelling,
    /// Shows words to choose from while one is typed.
    pub suggest_words: bool,
    /// Sentences for one press. None offers those that come with the app.
    pub phrases: Option<Vec<String>>,
}

/// How live talking speaks. What it listens to and shows is in the "live_talk" section of the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTalkSettings {
    /// Its own voices. None uses those that read aloud.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<crate::routing::Selection>,
    /// As in the typing box. Both are silent at first: from the speakers, the microphone would
    /// hear the voice again.
    pub output_device: Option<String>,
    pub second_output_device: Option<String>,
    pub speed_percent: u16,
    pub excluded_words: Vec<String>,
}
impl Default for LiveTalkSettings {
    fn default() -> Self {
        Self {
            selection: None,
            output_device: None,
            second_output_device: None,
            speed_percent: 100,
            excluded_words: Vec::new(),
        }
    }
}
impl LiveTalkSettings {
    /// The same choices, as the typing box knows them.
    fn as_say(&self) -> SaySettings {
        SaySettings {
            selection: self.selection.clone(),
            output_device: self.output_device.clone(),
            second_output_device: self.second_output_device.clone(),
            speed_percent: self.speed_percent,
            excluded_words: self.excluded_words.clone(),
            ..SaySettings::default()
        }
    }
}

impl Default for SaySettings {
    fn default() -> Self {
        Self {
            selection: None,
            output_device: None,
            second_output_device: Some(SYSTEM_DEFAULT.into()),
            lead_ms: 0,
            speed_percent: 100,
            clean_text: true,
            currency_words: true,
            excluded_words: Vec::new(),
            keep_open: false,
            finish_first: false,
            spelling: Spelling::default(),
            suggest_words: true,
            phrases: None,
        }
    }
}

impl SaySettings {
    pub const LEAD_MS: std::ops::RangeInclusive<u16> = 0..=2000;
    pub const PHRASES: usize = 50;
    pub const PHRASE_LENGTH: usize = 300;
    fn validate(&self) -> Result<()> {
        if let Some(selection) = &self.selection {
            selection.validate(crate::routing::Feature::Tts)?;
        }
        if !Self::LEAD_MS.contains(&self.lead_ms) {
            bail!("say.lead_ms must be at most 2000 milliseconds");
        }
        if !(50..=200).contains(&self.speed_percent) {
            bail!("say.speed_percent must be between 50 and 200");
        }
        if self.excluded_words.len() > 500 {
            bail!("say.excluded_words may have at most 500 entries");
        }
        let phrases = self.phrases.as_deref().unwrap_or_default();
        if phrases.len() > Self::PHRASES
            || phrases.iter().any(|phrase| {
                phrase.trim().is_empty() || phrase.chars().count() > Self::PHRASE_LENGTH
            })
        {
            bail!("say.phrases may have at most 50 entries, each with 1 to 300 characters");
        }
        Ok(())
    }
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            keep_warm_seconds: 300,
            output_device: None,
            max_buffer_seconds: 8,
            sentence_gap_ms: 120,
            auto_dismiss_seconds: 2,
            lead_ms: 0,
            only_on: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutSettings {
    pub read_selection: String,
    pub read_region: String,
    pub read_along: String,
    pub copy_region: String,
    pub listen_clipboard: String,
    pub say: String,
    /// The quick sentences that have keys, which say them from any app.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub phrases: std::collections::BTreeMap<String, String>,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            read_selection: "None".into(),
            read_region: "None".into(),
            read_along: "None".into(),
            copy_region: "None".into(),
            listen_clipboard: "None".into(),
            say: "None".into(),
            phrases: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SelectionCopyShortcut {
    #[default]
    CtrlInsert,
    CtrlC,
    CtrlShiftC,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SelectionCopyBackend {
    #[default]
    Auto,
    Accessibility,
    Native,
    Wtype,
    Ydotool,
    Xdotool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectionCopySettings {
    pub backend: SelectionCopyBackend,
    pub shortcut: SelectionCopyShortcut,
    pub allow_clipboard_copy: bool,
    pub show_clipboard_notice: bool,
}

impl Default for SelectionCopySettings {
    fn default() -> Self {
        Self {
            backend: SelectionCopyBackend::Auto,
            shortcut: SelectionCopyShortcut::CtrlInsert,
            allow_clipboard_copy: true,
            show_clipboard_notice: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionCopyOverride {
    pub app_id: String,
    pub shortcut: SelectionCopyShortcut,
    #[serde(default)]
    pub backend: Option<SelectionCopyBackend>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacySettings {
    pub hide_text_in_notifications: bool,
    #[serde(default)]
    pub log_content: bool,
    /// Copies that a password manager or a private browser window marked as private.
    pub read_private_copies: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            hide_text_in_notifications: true,
            log_content: false,
            read_private_copies: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    pub enabled: bool,
    pub listen: String,
    pub allow_remote: bool,
    pub max_clients: u8,
    pub max_text_bytes: usize,
    pub max_image_pixels: u32,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: "127.0.0.1:8765".into(),
            allow_remote: false,
            max_clients: 4,
            max_text_bytes: 1_048_576,
            max_image_pixels: 20_000_000,
        }
    }
}

impl ServerSettings {
    pub fn bind_address(&self) -> anyhow::Result<std::net::SocketAddr> {
        let address = self
            .listen
            .trim()
            .parse::<std::net::SocketAddr>()
            .map_err(|_| {
                anyhow::anyhow!("Enter a local interface IP and port, such as 127.0.0.1:8765")
            })?;
        anyhow::ensure!(
            !address.ip().is_unspecified(),
            "Choose a specific interface IP for the API server"
        );
        anyhow::ensure!(
            self.allow_remote || address.ip().is_loopback(),
            "Enable network access to bind to a non-loopback interface"
        );
        Ok(address)
    }
}

impl AppConfig {
    /// Every choice of models: for pictures, for reading aloud, and for the typing box when it
    /// has its own.
    pub fn selections_mut(
        &mut self,
    ) -> impl Iterator<Item = (crate::routing::Feature, &mut crate::routing::Selection)> {
        use crate::routing::Feature;
        [
            Some((Feature::Ocr, &mut self.ocr.selection)),
            Some((Feature::Tts, &mut self.speech.selection)),
            self.say.selection.as_mut().map(|own| (Feature::Tts, own)),
            self.live_talk
                .selection
                .as_mut()
                .map(|own| (Feature::Tts, own)),
        ]
        .into_iter()
        .flatten()
    }
    /// See [`crate::routing::Selection::fit`].
    pub fn fit(&mut self) -> Vec<String> {
        self.selections_mut()
            .flat_map(|(feature, selection)| selection.fit(feature))
            .collect()
    }
    /// Whether the app has to make a microphone of its own.
    pub fn wants_microphone(&self) -> bool {
        [
            &self.say.output_device,
            &self.say.second_output_device,
            &self.live_talk.output_device,
            &self.live_talk.second_output_device,
        ]
        .into_iter()
        .any(|device| device.as_deref() == Some(OWN_MICROPHONE))
    }
    /// The settings as live talking uses them.
    pub fn for_live_talk(mut self) -> Self {
        self.say = self.live_talk.as_say();
        self.for_say()
    }
    /// The settings as the typing box uses them: the same reader with its own voice and output.
    pub fn for_say(mut self) -> Self {
        let say = self.say.clone();
        if let Some(selection) = say.selection {
            self.speech.selection = selection;
        }
        let voices = &mut self.speech.selection;
        for voice in std::iter::once(&mut voices.single).chain(voices.languages.values_mut()) {
            voice.speed_percent = Some(say.speed_percent);
            voice.clean_text = say.clean_text;
            voice.currency_words = say.currency_words;
        }
        self.speech.excluded_words = say.excluded_words;
        let mut devices: Vec<String> = [say.output_device, say.second_output_device]
            .into_iter()
            .flatten()
            .collect();
        devices.dedup();
        self.playback.lead_ms = say.lead_ms;
        self.playback.only_on = Some(devices);
        self
    }

    pub fn selection_copy_shortcut(&self, app_id: Option<&str>) -> SelectionCopyShortcut {
        app_id
            .and_then(|identity| {
                self.selection_copy_overrides
                    .iter()
                    .find(|rule| rule.app_id.eq_ignore_ascii_case(identity))
            })
            .map(|rule| rule.shortcut)
            .unwrap_or(self.selection_copy.shortcut)
    }

    pub fn selection_copy_backend(&self, app_id: Option<&str>) -> SelectionCopyBackend {
        app_id
            .and_then(|identity| {
                self.selection_copy_overrides
                    .iter()
                    .find(|rule| rule.app_id.eq_ignore_ascii_case(identity))
            })
            .and_then(|rule| rule.backend)
            .unwrap_or(self.selection_copy.backend)
    }

    fn validate_selection_copy_overrides(&self) -> Result<()> {
        if self.selection_copy_overrides.len() > 64 {
            bail!("at most 64 selection copy overrides are allowed");
        }
        let mut seen = std::collections::HashSet::new();
        for rule in &self.selection_copy_overrides {
            if rule.app_id.is_empty()
                || rule.app_id.len() > 128
                || rule.app_id.trim() != rule.app_id
                || rule.app_id.chars().any(char::is_control)
            {
                bail!(
                    "selection copy app identity must contain 1 to 128 bytes without surrounding whitespace or control characters"
                );
            }
            if !seen.insert(rule.app_id.to_ascii_lowercase()) {
                bail!("duplicate selection copy override for {}", rule.app_id);
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        self.say.validate()?;
        self.live_talk.as_say().validate().context("live_talk")?;
        self.speech
            .selection
            .validate(crate::routing::Feature::Tts)?;
        self.ocr.selection.validate(crate::routing::Feature::Ocr)?;
        self.validate_selection_copy_overrides()?;
        let budgets = self.request_budgets;
        for (name, value, max) in [
            ("connect", budgets.connect, 30),
            ("queue", budgets.queue, 300),
            ("cold model load", budgets.cold_model_load, 600),
            ("warm model load", budgets.warm_model_load, 300),
            ("warm inference", budgets.warm_inference, 600),
            ("stream inactivity", budgets.stream_inactivity, 300),
            ("total", budgets.total, 1800),
        ] {
            if value.as_secs() == 0 || value.subsec_nanos() != 0 || value.as_secs() > max {
                bail!("request {name} timeout must be a whole number of seconds from 1 to {max}");
            }
        }
        if budgets.total < budgets.cold_model_load
            || budgets.total < budgets.warm_model_load
            || budgets.total < budgets.warm_inference
            || budgets.total < budgets.stream_inactivity
        {
            bail!("request total timeout must be at least every individual request timeout");
        }
        if !self.speech.speed.is_finite() || !(0.5..=2.0).contains(&self.speech.speed) {
            bail!("speech speed must be between 0.5 and 2.0");
        }
        if self.playback.keep_warm_seconds > 3600 {
            bail!("keep-warm duration must be at most 3600 seconds");
        }
        if !(1..=8).contains(&self.playback.max_buffer_seconds) {
            bail!("audio buffer must be between one and eight seconds");
        }
        if self.playback.sentence_gap_ms > 2_000 {
            bail!("sentence gap must be at most 2000 milliseconds");
        }
        if self.read_along.delay_ms > 10_000 {
            bail!("read-along delay must be at most 10000 milliseconds");
        }
        if let Some(sequence) = &self.read_along.sequence {
            sequence.validate()?;
        }
        if self.read_along.retry_count > 5 {
            bail!("read-along retries must be at most 5");
        }
        if self.read_along.advance_key.trim().is_empty()
            || self.read_along.advance_key.len() > 32
            || self.read_along.advance_key.chars().any(char::is_control)
        {
            bail!("read-along advance key must contain 1 to 32 printable characters");
        }
        if self.server.max_text_bytes == 0 || self.server.max_text_bytes > 1_048_576 {
            bail!("server text limit must be between 1 byte and 1 MiB");
        }
        if self.server.max_image_pixels == 0 || self.server.max_image_pixels > 20_000_000 {
            bail!("server image limit must be between 1 and 20 megapixels");
        }
        for (name, value) in [
            ("voice", &self.speech.voice),
            ("speech language", &self.speech.language),
            ("OCR language", &self.ocr.language),
        ] {
            if value.trim().is_empty() || value.len() > 128 {
                bail!("{name} must contain 1 to 128 bytes");
            }
        }
        anyhow::ensure!(
            self.speech.excluded_words.len() <= 500
                && self
                    .speech
                    .excluded_words
                    .iter()
                    .all(|word| word.chars().count() <= 128 && !word.contains(['\n', '\r', '\0'])),
            "Use at most 500 excluded entries, each up to 128 characters on one line"
        );
        if let Some(slot) = &self.speech.key_slot {
            crate::secrets::validate_slot(slot)?;
        }
        if let SpeechProvider::OpenAiCompatible {
            base_url,
            model,
            instructions,
            ..
        } = &self.speech.provider
        {
            crate::provider_url::operation(base_url, "audio/speech")?;
            crate::provider_prompts::validate(instructions)?;
            validate_remote(base_url, model)?;
        }
        if let OcrProvider::OpenAiCompatible {
            base_url,
            model,
            api,
            prompt,
        } = &self.ocr.provider
        {
            crate::provider_url::operation(
                base_url,
                if *api == OcrApi::Responses {
                    "responses"
                } else {
                    "chat/completions"
                },
            )?;
            validate_remote(base_url, model)?;
            crate::provider_prompts::validate(prompt)?;
        }
        Ok(())
    }
}

fn validate_remote(base_url: &str, model: &str) -> Result<()> {
    let parsed = crate::provider_url::parse(base_url)?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        bail!("provider URL must use HTTP or HTTPS and include a host");
    }
    if model.trim().is_empty() || model.len() > 256 {
        bail!("provider model name is invalid");
    }
    Ok(())
}

pub fn data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("SMALLTALKAI_READER_DATA") {
        return PathBuf::from(path);
    }
    #[cfg(target_os = "android")]
    if let Some(home) = crate::phone::home() {
        return home.join("reader");
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("smalltalkai/reader")
}

pub fn config_path() -> PathBuf {
    std::env::var_os("SMALLTALKAI_READER_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::config_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("smalltalkai/config.json")
        })
}

/// Where the app speaks for its own microphone on Linux: a sound output whose monitor is
/// the microphone other apps see.
pub const OWN_MICROPHONE: &str = "pulseaudio:smalltalkai_voice";
/// As a sound output: whatever the system uses.
pub const SYSTEM_DEFAULT: &str = "default";

/// Reads the "reading" section of the settings file. The host app is the only writer.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
    last_good: Arc<Mutex<Option<(FileStamp, AppConfig)>>>,
    reads_for: ReadsFor,
}
/// Who speaks with these settings.
#[derive(Debug, Clone, Copy)]
enum ReadsFor {
    Reading,
    Say,
    LiveTalk,
}

type FileStamp = Option<(std::time::SystemTime, u64)>;

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            last_good: Default::default(),
            reads_for: ReadsFor::Reading,
        }
    }
    /// The same file, read the way the typing box uses it.
    pub fn for_say(&self) -> Self {
        Self {
            reads_for: ReadsFor::Say,
            ..self.clone()
        }
    }
    /// The same file, read the way live talking uses it.
    pub fn for_live_talk(&self) -> Self {
        Self {
            reads_for: ReadsFor::LiveTalk,
            ..self.clone()
        }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// While the file has a mistake, a running reader keeps its last good settings.
    pub fn load(&self) -> Result<AppConfig> {
        let config = self.load_file()?;
        Ok(match self.reads_for {
            ReadsFor::Reading => config,
            ReadsFor::Say => config.for_say(),
            ReadsFor::LiveTalk => config.for_live_talk(),
        })
    }
    fn load_file(&self) -> Result<AppConfig> {
        let stamp = fs::metadata(&self.path)
            .and_then(|file| Ok((file.modified()?, file.len())))
            .ok();
        let mut last_good = self
            .last_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, config)) = last_good
            .as_ref()
            .filter(|(saved, _)| stamp.is_some() && *saved == stamp)
        {
            return Ok(config.clone());
        }
        match (self.read(), last_good.as_ref()) {
            (Ok(config), _) => {
                *last_good = Some((stamp, config.clone()));
                Ok(config)
            }
            (Err(_), Some((_, config))) => Ok(config.clone()),
            (Err(error), None) => Err(error),
        }
    }
    fn read(&self) -> Result<AppConfig> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct File {
            reading: AppConfig,
        }
        let raw = match fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(AppConfig::default())
            }
            Err(error) => return Err(error).context("reading config"),
        };
        let mut file: File =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).context("parsing config")?;
        file.reading.fit();
        file.reading.validate()?;
        Ok(file.reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typing_box_has_its_own_voice_and_output_and_leaves_reading_alone() {
        let mut config = AppConfig::default();
        config.speech.excluded_words = vec!["hello".into()];
        config.playback.output_device = Some("speakers".into());
        let same = config.clone().for_say();
        assert_eq!(
            same.speech.selection.single.voice,
            config.speech.selection.single.voice
        );
        let on = |config: AppConfig| config.playback.only_on.expect("chosen devices");
        assert_eq!(on(same.clone()), [SYSTEM_DEFAULT]);
        assert_eq!(config.playback.only_on, None, "reading may use another one");
        assert!(same.speech.excluded_words.is_empty());

        // How it says things is its own, for every voice, whoever's voice that is.
        config.speech.selection.single.clean_text = true;
        config.speech.selection.languages = [("ar".into(), Default::default())].into();
        config.say.clean_text = false;
        config.say.speed_percent = 130;
        config.say.excluded_words = vec!["um".into()];
        let own = config.clone().for_say().speech;
        for voice in [&own.selection.single, &own.selection.languages["ar"]] {
            assert!(!voice.clean_text && voice.currency_words);
            assert_eq!(voice.speed_percent, Some(130));
        }
        assert_eq!(own.excluded_words, ["um"]);
        assert!(config.speech.selection.single.clean_text);
        config.say = SaySettings::default();

        config.say.output_device = Some("cable".into());
        config.say.lead_ms = 300;
        let mut own = crate::routing::Selection::default();
        own.single.voice = Some("af_bella".into());
        config.say.selection = Some(own.clone());
        let box_ = config.clone().for_say();
        assert_eq!(box_.speech.selection.single.voice, own.single.voice);
        assert_eq!(on(box_.clone()), ["cable", SYSTEM_DEFAULT]);
        assert_eq!(box_.playback.lead_ms, 300);
        config.say.second_output_device = Some("cable".into());
        assert_eq!(on(config.clone().for_say()), ["cable"], "never twice");
        // What only the box uses is never saved with the reading settings.
        let saved = serde_json::to_string(&box_.playback).unwrap();
        assert!(!saved.contains("only_on"));

        // Live talking has places of its own, and none at first.
        let live = |config: &AppConfig| on(config.clone().for_live_talk());
        assert!(live(&config).is_empty() && !config.wants_microphone());
        config.live_talk.second_output_device = Some(OWN_MICROPHONE.into());
        assert_eq!(live(&config), [OWN_MICROPHONE]);
        assert!(config.wants_microphone());
        config.live_talk.speed_percent = 120;
        let voice = config.clone().for_live_talk().speech.selection.single;
        assert_eq!(voice.speed_percent, Some(120));

        config.say.phrases = Some(vec![" ".into()]);
        assert!(config.validate().is_err());
    }

    #[test]
    fn new_server_requires_opt_in_and_defaults_to_loopback() {
        let mut config: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(!config.server.enabled);
        assert_eq!(config.server.listen, "127.0.0.1:8765");
        assert!(!config.server.allow_remote);
        config.server.enabled = true;
        config.validate().unwrap();

        let explicit: ServerSettings = serde_json::from_value(serde_json::json!({
            "listen": "192.0.2.5:8765",
            "allow_remote": true
        }))
        .unwrap();
        assert_eq!(explicit.listen, "192.0.2.5:8765");
        assert!(explicit.allow_remote);
    }

    #[test]
    fn read_along_accepts_an_explicit_key_without_a_recorded_sequence() {
        let mut value = serde_json::to_value(AppConfig::default()).unwrap();
        value["read_along"]["advance_key"] = "Ctrl+PageDown".into();
        value["read_along"]["sequence"] = serde_json::Value::Null;
        let config: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(config.read_along.advance_key, "Ctrl+PageDown");
        assert!(config.read_along.sequence.is_none());
        config.validate().unwrap();
    }
    #[test]
    fn voice_retention_defaults_to_five_minutes_and_allows_one_hour() {
        let mut config = AppConfig::default();
        assert_eq!(config.playback.keep_warm_seconds, 300);
        config.playback.keep_warm_seconds = 3600;
        config.validate().unwrap();
        config.playback.keep_warm_seconds = 3601;
        assert!(config.validate().is_err());
    }

    #[test]
    fn remote_fallback_defaults_on_and_request_budgets_round_trip_as_seconds() {
        let config = AppConfig::default();
        assert!(config.speech.fallback_to_local);
        assert!(config.ocr.fallback_to_local);
        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(value["request_budgets"]["connect_timeout_secs"], 3);
        assert_eq!(value["request_budgets"]["queue_timeout_secs"], 30);
        assert_eq!(
            value["request_budgets"]["cold_model_load_timeout_secs"],
            180
        );
        assert_eq!(value["request_budgets"]["warm_model_load_timeout_secs"], 30);
        assert_eq!(value["request_budgets"]["warm_inference_timeout_secs"], 60);
        assert_eq!(
            value["request_budgets"]["stream_inactivity_timeout_secs"],
            60
        );
        assert_eq!(value["request_budgets"]["total_timeout_secs"], 300);
        let round_trip: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(round_trip.request_budgets, config.request_budgets);
        round_trip.validate().unwrap();
    }

    #[test]
    fn read_along_defaults_are_enabled_only_by_an_explicit_action_and_are_bounded() {
        let mut config = AppConfig::default();
        assert_eq!(config.read_along, ReadAlongSettings::default());
        assert_eq!(config.shortcuts.read_along, "None");
        config.validate().unwrap();
        config.read_along.retry_count = 6;
        assert!(config.validate().is_err());
        config.read_along.retry_count = 5;
        config.read_along.delay_ms = 10_001;
        assert!(config.validate().is_err());
    }

    #[test]
    fn selection_copy_requires_exact_explicit_app_override() {
        let config = AppConfig {
            selection_copy_overrides: vec![
                SelectionCopyOverride {
                    backend: None,
                    app_id: "Konsole".into(),
                    shortcut: SelectionCopyShortcut::CtrlShiftC,
                },
                SelectionCopyOverride {
                    backend: None,
                    app_id: "Editor".into(),
                    shortcut: SelectionCopyShortcut::CtrlC,
                },
            ],
            ..AppConfig::default()
        };
        config.validate().unwrap();
        assert_eq!(
            config.selection_copy_shortcut(Some("konsole")),
            SelectionCopyShortcut::CtrlShiftC
        );
        assert_eq!(
            config.selection_copy_shortcut(Some("Editor")),
            SelectionCopyShortcut::CtrlC
        );
        for identity in [None, Some("Konsole child"), Some("unknown terminal")] {
            assert_eq!(
                config.selection_copy_shortcut(identity),
                SelectionCopyShortcut::CtrlInsert
            );
        }
        let round_trip: AppConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(
            round_trip.selection_copy_overrides,
            config.selection_copy_overrides
        );
    }

    #[test]
    fn selection_copy_rejects_ambiguous_or_invalid_rules() {
        let mut config = AppConfig::default();
        for identity in [
            "",
            " leading",
            "trailing ",
            "bad\nidentity",
            "bad\0identity",
        ] {
            config.selection_copy_overrides = vec![SelectionCopyOverride {
                backend: None,
                app_id: identity.into(),
                shortcut: SelectionCopyShortcut::CtrlC,
            }];
            assert!(config.validate().is_err());
        }
        config.selection_copy_overrides = vec![
            SelectionCopyOverride {
                backend: None,
                app_id: "Editor".into(),
                shortcut: SelectionCopyShortcut::CtrlC,
            },
            SelectionCopyOverride {
                backend: None,
                app_id: "editor".into(),
                shortcut: SelectionCopyShortcut::CtrlShiftC,
            },
        ];
        assert!(config.validate().is_err());
    }

    #[test]
    fn independent_remote_profiles_validate_and_round_trip() {
        let mut config = AppConfig::default();
        config.speech.provider = SpeechProvider::OpenAiCompatible {
            base_url: "https://voice.example/v1".into(),
            model: "voice".into(),
            voice: "alloy".into(),
            format: "wav".into(),
            instructions: String::new(),
        };
        config.ocr.provider = OcrProvider::OpenAiCompatible {
            base_url: "https://vision.example/v1".into(),
            model: "vision".into(),
            api: OcrApi::Responses,
            prompt: String::new(),
        };
        config.validate().unwrap();
        let encoded = serde_json::to_string(&config).unwrap();
        let decoded: AppConfig = serde_json::from_str(&encoded).unwrap();
        assert_ne!(decoded.speech.provider, SpeechProvider::LocalKokoro);
        assert_ne!(decoded.ocr.provider, OcrProvider::LocalPaddle);
    }

    #[test]
    fn store_reads_its_section_and_names_the_wrong_line() {
        let temp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(temp.path().join("config.json"));
        assert_eq!(store.load().unwrap(), AppConfig::default());
        fs::write(
            store.path(),
            r#"{"general":{},"reading":{"playback":{"keep_warm_seconds":60}}}"#,
        )
        .unwrap();
        assert_eq!(store.load().unwrap().playback.keep_warm_seconds, 60);
        fs::write(
            store.path(),
            "{\"reading\":{\n\"playback\":{\"keep_warm_seconds\":\"x\"}}}",
        )
        .unwrap();
        assert_eq!(store.load().unwrap().playback.keep_warm_seconds, 60);
        let fresh = ConfigStore::new(store.path());
        assert!(format!("{:#}", fresh.load().unwrap_err()).contains("line 2"));
    }

    #[test]
    fn config_rejects_unsafe_provider_urls_and_limits() {
        let mut config = AppConfig::default();
        config.speech.provider = SpeechProvider::OpenAiCompatible {
            base_url: "file:///etc/passwd".into(),
            model: "v".into(),
            voice: "x".into(),
            format: "pcm".into(),
            instructions: String::new(),
        };
        assert!(config.validate().is_err());
        config.speech.provider = SpeechProvider::LocalKokoro;
        config.playback.max_buffer_seconds = 9;
        assert!(config.validate().is_err());
    }

    #[test]
    fn current_reader_shortcuts_deserialize() {
        let custom: ShortcutSettings = serde_json::from_value(serde_json::json!({
            "read_selection": "Meta+R", "read_region": "Meta+O",
            "read_along": "Meta+A", "listen_clipboard": "Meta+C", "copy_region": "Meta+Shift+O"
        }))
        .unwrap();
        assert_eq!(custom.read_selection, "Meta+R");
        assert_eq!(custom.read_region, "Meta+O");
        assert_eq!(custom.read_along, "Meta+A");
        assert_eq!(custom.listen_clipboard, "Meta+C");
        assert_eq!(custom.copy_region, "Meta+Shift+O");
    }
}
