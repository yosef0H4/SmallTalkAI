//! Transcript text transforms shared by the Linux shell and the Android keyboard.
//! The Windows shell applies the same rules in `ahk/lib/TextTransform.ahk`.
//!
//! This file has no crate dependencies so other crates can compile it with `#[path]`.

/// Sentence punctuation removed by "Remove punctuation", including the Arabic
/// and full-width forms a multilingual model emits.
const PUNCTUATION: &str = ".,!?;:…،؛؟。、，！？；：";

/// Capitalizes the standalone pronoun "i" (including "i'm", "i'll") in lowercased text.
pub fn capitalize_lone_i(text: &str) -> String {
    let word = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(index, &ch)| {
            let before = index.checked_sub(1).map(|i| chars[i]);
            if ch == 'i' && !word(before) && !word(chars.get(index + 1).copied()) {
                'I'
            } else {
                ch
            }
        })
        .collect()
}

/// Applies the output settings to a transcript. Trailing spacing is left to the caller.
pub fn transform_transcript(
    text: &str,
    remove_punctuation: bool,
    lowercase: bool,
    capitalize_i: bool,
) -> String {
    let mut text = text.trim().to_owned();
    if remove_punctuation {
        text.retain(|ch| !PUNCTUATION.contains(ch));
    }
    if lowercase {
        text = text.to_lowercase();
        if capitalize_i {
            text = capitalize_lone_i(&text);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_lone_pronoun_capitalized() {
        assert_eq!(
            capitalize_lone_i("i think i'm sure, iris. in it i go."),
            "I think I'm sure, iris. in it I go."
        );
        assert_eq!(capitalize_lone_i("hi"), "hi");
    }

    #[test]
    fn transforms_follow_the_settings() {
        let text = " I think, I'm sure! ";
        assert_eq!(
            transform_transcript(text, false, false, true),
            "I think, I'm sure!"
        );
        assert_eq!(
            transform_transcript(text, false, true, true),
            "I think, I'm sure!"
        );
        assert_eq!(
            transform_transcript(text, false, true, false),
            "i think, i'm sure!"
        );
        assert_eq!(
            transform_transcript(text, true, true, true),
            "I think I'm sure"
        );
        assert_eq!(
            transform_transcript("مرحبا، كيف؟", true, false, true),
            "مرحبا كيف"
        );
    }
}
