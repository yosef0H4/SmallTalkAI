//! What "media speak" may be asked for beside the text. It is for that text only: the settings
//! stay as they are, and without a wish they decide everything.
use crate::admin::Feature;
use crate::choose::{self, Computer};
use crate::config::AppConfig;
use anyhow::{Context, Result};
use reader_core::routing::{Binding, RemoteRoute, SelectionMode};
use reader_core::SpeechProvider;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct VoiceWish {
    /// The language of the text, such as ar. It is read by the model you chose for it.
    #[arg(long)]
    pub language: Option<String>,
    /// Another downloaded model, by its ID or name in "assets list --for tts".
    #[arg(long)]
    pub model: Option<String>,
    /// Where the model runs: cpu, gpu, cuda, dawn, or an ID from the list.
    #[arg(long, value_name = "PLACE")]
    pub on: Option<String>,
}

/// The voice for one text.
#[derive(Debug)]
pub struct Voice {
    pub binding: Binding,
    pub warnings: Vec<String>,
}

impl VoiceWish {
    /// Nothing when nothing was asked for: the settings decide.
    pub fn voice(&self) -> Result<Option<Voice>> {
        let config = AppConfig::load()?;
        if self.language.is_none() && self.model.is_none() && self.on.is_none() {
            anyhow::ensure!(chosen(&config), NOTHING_CHOSEN);
            return Ok(None);
        }
        let inventory = crate::modules::inventory(&config);
        let computer = Computer::new(inventory, Feature::Tts);
        self.of(&config, &computer).map(Some)
    }

    fn of(&self, config: &AppConfig, computer: &Computer) -> Result<Voice> {
        let language = self.language.as_deref().map(choose::language).transpose()?;
        let speech = &config.reading.speech;
        let selection = &speech.selection;
        let several = selection.mode != SelectionMode::SingleModel;
        let everywhere_online = matches!(speech.provider, SpeechProvider::OpenAiCompatible { .. });
        let mut binding = if let Some(wanted) = &self.model {
            let id = computer.find(wanted)?["id"].as_str().unwrap_or_default();
            // The speaker and speed that were chosen for this model somewhere stay with it.
            let own = language.as_ref().filter(|_| several);
            let own = own.and_then(|(code, _)| selection.languages.get(code));
            let rest = selection.languages.values().filter(|_| several);
            let mut saved = own.into_iter().chain(rest).chain([&selection.single]);
            let saved = saved.find(|one| one.model.as_deref() == Some(id)).cloned();
            let mut binding = saved.unwrap_or_default();
            binding.model = Some(id.to_owned());
            // This model speaks, not an online service.
            binding.remote = Some(RemoteRoute::default());
            binding
        } else if !several {
            selection.single.clone()
        } else {
            let (code, name) = language.as_ref().context(
                "each language has its own model here, so --on also needs --language or --model",
            )?;
            let chosen = selection.languages.get(code).filter(|one| {
                one.model.is_some() || one.remote.as_ref().is_some_and(|remote| remote.enabled)
            });
            match chosen {
                Some(chosen) => chosen.clone(),
                // One service for every language.
                None if everywhere_online => Binding::default(),
                None => anyhow::bail!(
                    "no model is chosen for {name}. {}",
                    computer.advice(code, name, true)
                ),
            }
        };
        let online = match &binding.remote {
            Some(remote) => remote.enabled,
            None => everywhere_online,
        };
        let mut warnings = Vec::new();
        if online {
            anyhow::ensure!(
                self.on.is_none(),
                "an online service speaks here, so --on needs --model"
            );
        } else {
            let id = binding.model.as_deref().context(NOTHING_CHOSEN)?;
            let model = computer.downloaded(id)?;
            if let Some((code, name)) = &language {
                computer.check_language(model, code, name)?;
            }
            if self.on.is_some() || binding.runtime.is_none() {
                let place = computer.place(model, self.on.as_deref(), &mut warnings)?;
                choose::run_at(&mut binding, &place)?;
            }
        }
        if let Some((code, _)) = language {
            binding.language = Some(code);
        }
        Ok(Voice { binding, warnings })
    }
}

const NOTHING_CHOSEN: &str = "no model is chosen for reading aloud. \"assets list --for tts\" \
    names them, \"assets install ID\" gets one and \"assets use ID --for tts\" chooses it";

/// Whether anything could read aloud. If it can read this text is found out later.
fn chosen(config: &AppConfig) -> bool {
    let speech = &config.reading.speech;
    let selection = &speech.selection;
    let speaks = |one: &Binding| {
        one.model.is_some() || one.remote.as_ref().is_some_and(|remote| remote.enabled)
    };
    matches!(speech.provider, SpeechProvider::OpenAiCompatible { .. })
        || match selection.mode {
            SelectionMode::SingleModel => speaks(&selection.single),
            _ => selection.languages.values().any(speaks),
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn computer() -> Computer {
        let model = |id: &str, engine: &str, languages: Value| json!({"id": id, "feature": "tts", "engine": engine, "installed": true, "languages": languages});
        let runtime = |id: &str, engine: &str| json!({"id": id, "feature": "tts", "engine": engine, "backend": "cpu", "installed": true});
        let mut missing = model("kokoro", "sherpa", json!(["en", "fr"]));
        missing["installed"] = json!(false);
        Computer::without_cards(
            json!({
                "models": [
                    model("phonon", "phonon", json!(["en"])),
                    model("supertonic3", "sherpa", json!(["en", "ar"])),
                    missing,
                ],
                "runtimes": [runtime("phonon-cpu", "phonon"), runtime("sherpa-cpu", "sherpa")],
                "vulkan_adapters": [],
                "cpu_name": "A processor",
            }),
            Feature::Tts,
        )
    }
    fn bound(model: &str, runtime: &str, voice: Option<&str>) -> Binding {
        Binding {
            model: Some(model.into()),
            runtime: Some(runtime.into()),
            voice: voice.map(str::to_owned),
            ..Default::default()
        }
    }
    fn ask(config: &AppConfig, language: Option<&str>, model: Option<&str>) -> Result<Binding> {
        let wish = VoiceWish {
            language: language.map(str::to_owned),
            model: model.map(str::to_owned),
            on: None,
        };
        wish.of(config, &computer()).map(|voice| voice.binding)
    }

    #[test]
    fn a_language_is_read_by_the_model_that_was_chosen_for_it() {
        let mut config = AppConfig::default();
        let selection = &mut config.reading.speech.selection;
        selection.mode = SelectionMode::AutoDetect;
        let arabic = bound("supertonic3", "sherpa-cpu", Some("sid:3"));
        selection.languages.insert("ar".into(), arabic);
        let english = bound("phonon", "phonon-cpu", None);
        selection.languages.insert("en".into(), english);
        for name in ["ar", "Arabic", "ar-EG"] {
            let voice = ask(&config, Some(name), None).unwrap();
            assert_eq!(voice.model.as_deref(), Some("supertonic3"));
            assert_eq!(voice.voice.as_deref(), Some("sid:3"));
            assert_eq!(voice.language.as_deref(), Some("ar"));
        }
        // Nothing was chosen for French, and no model that is here speaks it.
        let error = ask(&config, Some("fr"), None).unwrap_err().to_string();
        assert!(error.contains("no model is chosen for French"), "{error}");
        assert!(error.contains("assets install kokoro"), "{error}");
        // The model that is named keeps the speaker that was chosen for it.
        let voice = ask(&config, None, Some("supertonic3")).unwrap();
        assert_eq!(voice.voice.as_deref(), Some("sid:3"));
        assert_eq!(voice.language, None);
    }

    #[test]
    fn a_model_without_the_language_is_refused_and_others_are_named() {
        let mut config = AppConfig::default();
        let selection = &mut config.reading.speech.selection;
        selection.mode = SelectionMode::SingleModel;
        selection.single = bound("phonon", "phonon-cpu", None);
        for model in [None, Some("phonon")] {
            let error = ask(&config, Some("ar"), model).unwrap_err().to_string();
            assert!(error.contains("has no Arabic, only English"), "{error}");
            assert!(error.contains("supertonic3"), "{error}");
        }
        assert!(ask(&config, Some("klingonish"), None).is_err());
        let error = ask(&config, None, Some("kokoro")).unwrap_err().to_string();
        assert!(error.contains("assets install kokoro"), "{error}");
        let voice = ask(&config, Some("ar"), Some("supertonic3")).unwrap();
        assert_eq!(voice.runtime.as_deref(), Some("sherpa-cpu"));
    }

    #[test]
    fn a_named_model_speaks_instead_of_an_online_service() {
        let mut config = AppConfig::default();
        config.reading.speech.provider = SpeechProvider::OpenAiCompatible {
            base_url: "http://server.example/v1".into(),
            model: "tts-1".into(),
            voice: "alloy".into(),
            format: "wav".into(),
            instructions: String::new(),
        };
        // The service knows its languages itself.
        let online = ask(&config, Some("ar"), None).unwrap();
        assert_eq!(online.remote, None);
        let here = ask(&config, None, Some("phonon")).unwrap();
        assert!(here.remote.is_some_and(|remote| !remote.enabled));
    }
}
