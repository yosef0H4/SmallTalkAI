//! How one text is read, when it is not the usual way. The saved settings stay as they are.
use crate::processing::ProcessingMode;
use crate::routing::{Binding, Selection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processing_mode: Option<ProcessingMode>,
    /// Reads all of the text, whatever its language is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<Box<Binding>>,
}

impl crate::AppConfig {
    /// The settings for one text.
    pub fn with(mut self, options: &ReadOptions) -> Self {
        if let Some(mode) = options.processing_mode {
            self.speech.processing_mode = mode;
        }
        if let Some(voice) = &options.voice {
            self.speech.route_defaults = None;
            self.speech.selection = Selection {
                single: (**voice).clone(),
                ..Default::default()
            };
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::SelectionMode;

    #[test]
    fn a_voice_for_one_text_replaces_the_voices_of_all_languages() {
        let mut saved = crate::AppConfig::default();
        saved.speech.selection.mode = SelectionMode::AutoDetect;
        let voice = Binding {
            model: Some("supertonic3".into()),
            language: Some("ar".into()),
            ..Default::default()
        };
        let options = ReadOptions {
            voice: Some(Box::new(voice.clone())),
            ..Default::default()
        };
        let once = saved.clone().with(&options);
        // The language that was asked for ends all guessing, also between sentences.
        assert_eq!(once.speech.selection.fixed_language(), Some("ar"));
        assert_eq!(once.speech.selection.binding(Some("en")), voice);
        assert_eq!(once.speech.processing_mode, saved.speech.processing_mode);
        assert_eq!(saved.clone().with(&ReadOptions::default()), saved);
    }

    #[test]
    fn a_request_without_options_is_still_understood() {
        let options: ReadOptions =
            serde_json::from_str(r#"{"processing_mode":null,"id":"x"}"#).unwrap();
        assert_eq!(options, ReadOptions::default());
    }
}
