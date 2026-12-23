//! Kokoro's voices, shared with Settings. A voice was trained on one language, so the
//! voice decides the pronunciation. The first voice of a language is its default.
//! Japanese is absent because Sherpa drops its kanji. Chinese has its own dictionary;
//! its `accent` reads the foreign words inside it.
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
pub struct Voice {
    pub id: String,
    /// Position in `voices.bin`.
    pub speaker: i32,
    pub language: String,
    /// The pronunciation rules this voice was trained with: a file in `espeak-ng-data/lang`,
    /// where plain `en` is British.
    pub accent: String,
}

pub fn voices() -> &'static [Voice] {
    static VOICES: OnceLock<Vec<Voice>> = OnceLock::new();
    VOICES.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../../assets/catalog/kokoro-voices.json"
        ))
        .expect("the bundled voice list is valid")
    })
}

pub fn find(id: &str) -> Option<&'static Voice> {
    voices().iter().find(|voice| voice.id == id)
}

/// The chosen voice when it speaks `language`, otherwise that language's default voice.
pub fn voice_for(chosen: Option<&str>, language: &str) -> &'static str {
    chosen
        .and_then(find)
        .filter(|voice| voice.language == language)
        .or_else(|| voices().iter().find(|voice| voice.language == language))
        .unwrap_or(&voices()[0])
        .id
        .as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_language_has_a_voice_and_the_choice_is_kept_only_for_its_language() {
        let registry = crate::routing::registry();
        let model = registry.models.iter().find(|m| m.id == "kokoro").unwrap();
        for language in &model.languages {
            assert!(
                voices().iter().any(|voice| &voice.language == language),
                "{language}"
            );
        }
        for voice in voices() {
            assert!(model.languages.contains(&voice.language));
        }
        assert_eq!(voice_for(Some("bf_emma"), "en"), "bf_emma");
        assert_eq!(voice_for(Some("bf_emma"), "fr"), "ff_siwis");
        assert_eq!(voice_for(None, "en"), "af_heart");
    }
}
