//! Generation-time preparation after routing; input remains unchanged for detection.
use crate::routing::Binding;

fn digit(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '٠'..='٩' => Some(c as u32 - '٠' as u32),
        '۰'..='۹' => Some(c as u32 - '۰' as u32),
        _ => None,
    }
}

fn dollar_token(token: &str, language: &str) -> Option<String> {
    let end = token.trim_end_matches(['.', ',', '!', '?', ':', ';', '؟', '،', '؛']);
    let punctuation = &token[end.len()..];
    let digits = end.strip_prefix('$').or_else(|| end.strip_suffix('$'))?;
    let count = digits.chars().count();
    if !(1..=6).contains(&count) {
        return None;
    }
    let mut value = 0u32;
    for (i, c) in digits.chars().enumerate() {
        let n = digit(c)?;
        if i == 0 && n == 0 && count > 1 {
            return None;
        }
        value = value * 10 + n;
    }
    let words = match language {
        "en" => format!("{digits} {}", if value == 1 { "dollar" } else { "dollars" }),
        "ar" if value == 1 => "دولار واحد".to_owned(),
        "ar" if value == 2 => "دولاران".to_owned(),
        "ar" => format!(
            "{} {}",
            arabic_small_integer(value).unwrap_or_else(|| digits.to_owned()),
            if (3..=10).contains(&(value % 100)) {
                "دولارات"
            } else {
                "دولار"
            }
        ),
        _ => return None,
    };
    Some(format!("{words}{punctuation}"))
}

// Small standalone amounts have unambiguous Arabic wording. Larger numbers
// remain digits for the model; this is not a general date/number normalizer.
fn arabic_small_integer(value: u32) -> Option<String> {
    const ONES: [&str; 11] = [
        "صفر",
        "واحد",
        "اثنان",
        "ثلاثة",
        "أربعة",
        "خمسة",
        "ستة",
        "سبعة",
        "ثمانية",
        "تسعة",
        "عشرة",
    ];
    const TENS: [&str; 10] = [
        "",
        "",
        "عشرون",
        "ثلاثون",
        "أربعون",
        "خمسون",
        "ستون",
        "سبعون",
        "ثمانون",
        "تسعون",
    ];
    match value {
        0..=10 => Some(ONES[value as usize].into()),
        11 => Some("أحد عشر".into()),
        12 => Some("اثنا عشر".into()),
        13..=19 => Some(format!("{} عشر", ONES[(value % 10) as usize])),
        20..=99 if value.is_multiple_of(10) => Some(TENS[(value / 10) as usize].into()),
        20..=99 => Some(format!(
            "{} و{}",
            ONES[(value % 10) as usize],
            TENS[(value / 10) as usize]
        )),
        _ => None,
    }
}

fn slash_words(token: &str) -> Option<String> {
    let end = token.trim_end_matches(['.', ',', '!', '?', ':', ';', '؟', '،', '؛']);
    let punctuation = &token[end.len()..];
    let (left, right) = end.split_once('/')?;
    if left.is_empty()
        || right.is_empty()
        || !left.chars().all(char::is_alphabetic)
        || !right.chars().all(char::is_alphabetic)
    {
        return None;
    }
    Some(format!("{left}, {right}{punctuation}"))
}

fn omit_pronunciations(text: &str) -> String {
    static PRONUNCIATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\([ \t]*/[^/\x60\r\n]{1,120}/[ \t]*\)|/[^/\s\x60][^/\x60\r\n]{0,119}/")
            .unwrap()
    });
    let mut in_code = false;
    let mut result = String::with_capacity(text.len());
    let mut position = 0;
    for span in PRONUNCIATION.find_iter(text) {
        let before = &text[position..span.start()];
        in_code = code_after(before, in_code);
        result.push_str(before);
        let is_ipa = span
            .as_str()
            .chars()
            .any(|c| matches!(c, '\u{0250}'..='\u{02af}' | 'ˈ' | 'ˌ' | 'ː'));
        let bracketed = span.as_str().starts_with('(');
        let bounded = text[..span.start()]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
            && text[span.end()..].chars().next().is_none_or(|c| {
                c.is_whitespace() || matches!(c, '.' | ',' | ':' | ';' | '?' | '!')
            });
        position = span.end();
        if !in_code && is_ipa && (bracketed || bounded) {
            if result.ends_with([' ', '\t']) && text[position..].starts_with([' ', '\t']) {
                position += 1;
            }
        } else {
            result.push_str(span.as_str());
        }
    }
    result.push_str(&text[position..]);
    result
}

/// Whether the text after this one is in inline code.
fn code_after(text: &str, mut in_code: bool) -> bool {
    let mut in_ticks = false;
    for c in text.chars() {
        if c == '`' {
            if !in_ticks {
                in_code = !in_code;
            }
            in_ticks = true;
        } else {
            in_ticks = false;
        }
    }
    in_code
}

/// The marks around a block of code.
fn fences(text: &str) -> impl Iterator<Item = regex::Match<'_>> {
    static FENCE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new("`{3,}").unwrap());
    FENCE.find_iter(text)
}

/// Whether the text after this one is in a block of code.
pub fn in_block_after(text: &str, in_block: bool) -> bool {
    in_block ^ (fences(text).count() % 2 == 1)
}

fn without_blocks(text: &str, mut in_block: bool) -> String {
    let mut result = String::with_capacity(text.len());
    let mut position = 0;
    for fence in fences(text) {
        if !in_block {
            result.push_str(&text[position..fence.start()]);
            result.push(' ');
        }
        in_block = !in_block;
        position = fence.end();
    }
    if !in_block {
        result.push_str(&text[position..]);
    }
    result
}

/// Leaves only marks that come in pairs, so half a block in a selection does not silence the rest.
/// A text that is nothing but code loses them all: then the code is what the user wants to hear.
pub fn settle_blocks(text: &str) -> String {
    let count = fences(text).count();
    if count == 0 {
        return text.to_owned();
    }
    let only_code = count.is_multiple_of(2) && !has_words(&without_blocks(text, false));
    let mut result = String::with_capacity(text.len());
    let mut position = 0;
    for (index, fence) in fences(text).enumerate() {
        if only_code || (count % 2 == 1 && index + 1 == count) {
            result.push_str(&text[position..fence.start()]);
            result.push(' ');
            position = fence.end();
        }
    }
    result.push_str(&text[position..]);
    result
}

fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// `[words](address)` becomes its words, and an address by itself goes.
fn without_links(text: &str) -> String {
    static NAMED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"!?\[([^\[\]]*)\]\([^()\s]+\)").unwrap());
    static BARE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)<?\b(?:(?:https?|ftp|file)://|www\.)[^\s<>`]+>?").unwrap()
    });
    let text = NAMED.replace_all(text, "$1");
    let mut result = String::with_capacity(text.len());
    let mut position = 0;
    for link in BARE.find_iter(&text) {
        result.push_str(&text[position..link.start()]);
        // What closes the sentence or the bracket around the address stays.
        let address = link.as_str().trim_end_matches([
            '.', ',', '!', '?', ':', ';', ')', ']', '}', '"', '\'', '*', '_', '؟', '،', '؛', '”',
            '’', '»',
        ]);
        position = link.start() + address.len();
        if text[position..].starts_with(['.', ',', '!', '?', ':', ';', '؟', '،', '؛']) {
            result.truncate(result.trim_end().len());
        }
    }
    result.push_str(&text[position..]);
    result
}

/// Takes the marks for bold, italic and crossed out from a word: `**so**,` becomes `so,`.
fn without_emphasis(token: &str) -> String {
    static DOUBLE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\*{2,}|~{2,}").unwrap());
    let token = DOUBLE.replace_all(token, "");
    let marks = |c: char| matches!(c, '*' | '_');
    let token = token.trim_start_matches(marks);
    let word = token.trim_end_matches(|c: char| !c.is_alphanumeric());
    let after: String = token[word.len()..].chars().filter(|c| !marks(*c)).collect();
    format!("{word}{after}")
}

/// Takes out what stands for an empty place in a question: `____`, `......` or a stretched Arabic
/// line. An underscore between words, as in `my_name`, is a space. No voice should say its name.
fn without_blanks(text: &str) -> String {
    static DOTS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[.…]{4,}").unwrap());
    let text = text.replace('_', " ").replace('ـ', "");
    DOTS.replace_all(&text, "…").into_owned()
}

/// Whether something without letters is worth saying: punctuation, which makes a pause, or a sign
/// that has a name. A line, an arrow, a bullet or an emoji only makes a voice produce noise.
fn sayable(token: &str) -> bool {
    let mut chars = token.chars();
    let single = chars.next().is_some() && chars.next().is_none();
    let pause = |c: char| ".,!?:;…\"'()؟،؛«»“”‘’".contains(c);
    token.chars().all(pause)
        || single
            && token.contains([
                '-', '–', '—', '=', '+', '<', '>', '%', '&', '×', '÷', '$', '€', '£',
            ])
}

fn clean_words(text: &str, language: &str, model: &str, binding: &Binding) -> String {
    let mut result = String::with_capacity(text.len());
    let mut token = String::new();
    let mut code = false;
    let flush = |token: &mut String, result: &mut String, code: &mut bool| {
        if token.is_empty() {
            return;
        }
        let next_code = code_after(token, *code);
        if *code || token.contains('`') {
            // A name in inline code is part of the sentence. Only its marks are silent.
            result.push_str(&token.replace('`', ""));
        } else {
            let plain = without_emphasis(token);
            let prepared = if model == "kokoro" && binding.lowercase {
                plain.to_lowercase()
            } else {
                plain
            };
            let prepared = if model == "supertonic3" {
                prepared
                    .chars()
                    .map(|c| match c {
                        '۰'..='۹' => {
                            char::from_u32('0' as u32 + c as u32 - '۰' as u32).unwrap_or(c)
                        }
                        _ => c,
                    })
                    .collect::<String>()
            } else {
                prepared
            };
            let converted = (if binding.currency_words && matches!(model, "kokoro" | "supertonic3")
            {
                dollar_token(&prepared, language)
            } else {
                None
            })
            .or_else(|| slash_words(&prepared))
            .or_else(|| (!has_words(&prepared) && !sayable(&prepared)).then(String::new));
            result.push_str(converted.as_deref().unwrap_or(&prepared));
        }
        *code = next_code;
        token.clear();
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut token, &mut result, &mut code);
            result.push(c);
        } else {
            token.push(c);
        }
    }
    flush(&mut token, &mut result, &mut code);
    let result = without_blanks(&result);
    // Without a word a voice makes a sound of its own.
    if has_words(&result) {
        result
    } else {
        String::new()
    }
}

pub fn normalize(text: &str, model: &str, language: &str, binding: &Binding) -> String {
    normalize_with_context(text, model, language, binding, false)
}

#[cfg(test)]
#[test]
fn skips_inline_ipa_and_prose_slashes_on_each_speech_route() {
    let text = "Sherlock Holmes (/ˈʃɜːrlɒk ˈhoʊmz/) is here and / or there.";
    let binding = Binding::default();
    for model in ["kokoro", "supertonic3", ""] {
        assert_eq!(
            normalize(text, model, "en", &binding)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            "Sherlock Holmes is here and or there."
        );
    }
    let literal = Binding {
        clean_text: false,
        ..binding.clone()
    };
    assert_eq!(normalize(text, "kokoro", "en", &literal), text);
    assert_eq!(
        normalize("`/ˈfəʊ/` and 1/2", "kokoro", "en", &binding),
        "/ˈfəʊ/ and 1/2"
    );
}

pub fn normalize_with_context(
    text: &str,
    model: &str,
    language: &str,
    binding: &Binding,
    starts_in_code: bool,
) -> String {
    if !binding.clean_text {
        return text.to_owned();
    }
    let primary = language.split(['-', '_']).next().unwrap_or("");
    let text = without_links(&without_blocks(text, starts_in_code));
    clean_words(
        &omit_pronunciations(&text),
        &primary.to_ascii_lowercase(),
        model,
        binding,
    )
}

/// Literal, case-insensitive whole-word/phrase removal; original OCR text is retained by callers.
pub fn exclude_words(text: &str, words: &[String]) -> String {
    let mut entries: Vec<_> = words
        .iter()
        .map(|word| word.trim())
        .filter(|word| !word.is_empty())
        .collect();
    entries.sort_by_key(|word| std::cmp::Reverse(word.len()));
    if entries.is_empty() {
        return text.to_owned();
    }
    let pattern = entries
        .iter()
        .map(|word| regex::escape(word))
        .collect::<Vec<_>>()
        .join("|");
    let Ok(expression) = regex::RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
    else {
        return text.to_owned();
    };
    static WORD: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\w").unwrap());
    let word_char = |c: char| {
        let mut bytes = [0; 4];
        WORD.is_match(c.encode_utf8(&mut bytes))
    };
    let mut result = String::with_capacity(text.len());
    let mut end = 0;
    for found in expression.find_iter(text) {
        let first = found.as_str().chars().next().unwrap();
        let last = found.as_str().chars().next_back().unwrap();
        if (word_char(first)
            && text[..found.start()]
                .chars()
                .next_back()
                .is_some_and(word_char))
            || (word_char(last) && text[found.end()..].chars().next().is_some_and(word_char))
        {
            continue;
        }
        result.push_str(&text[end..found.start()]);
        end = found.end();
    }
    result.push_str(&text[end..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excluded_words_are_literal_case_insensitive_and_preserve_word_boundaries() {
        let words = vec![
            "Ann".into(),
            "مرحبا".into(),
            "do not read".into(),
            "a+b".into(),
        ];
        assert_eq!(
            exclude_words("ANN, annual. مرحبا بالعالم. Do Not Read this a+b.", &words),
            ", annual.  بالعالم.  this ."
        );
        assert_eq!(exclude_words("unchanged", &[]), "unchanged");
        assert_eq!(exclude_words("everything", &["everything".into()]), "");
    }

    #[test]
    fn emphasis_markers_are_silent_only_when_cleanup_is_enabled() {
        let source = "* I wrote **backend code** for your three tasks. **T22:**";
        let binding = Binding::default();
        for model in ["kokoro", "supertonic3"] {
            assert_eq!(
                normalize(source, model, "en", &binding),
                " I wrote backend code for your three tasks. T22:"
            );
            assert_eq!(
                normalize(
                    "`*literal*` 2*3 the **step**, _so_ snake_case",
                    model,
                    "en",
                    &binding
                ),
                "*literal* 2*3 the step, so snake case"
            );
            assert_eq!(
                normalize(
                    source,
                    model,
                    "en",
                    &Binding {
                        clean_text: false,
                        ..binding.clone()
                    }
                ),
                source
            );
        }
    }
    #[test]
    fn lowercase_is_opt_in_and_kokoro_only() {
        let mut binding = Binding::default();
        let input = "NASA TEST 123! مرحبا";
        assert_eq!(normalize(input, "kokoro", "en", &binding), input);
        binding.lowercase = true;
        assert_eq!(
            normalize(input, "kokoro", "en", &binding),
            "nasa test 123! مرحبا"
        );
        assert_eq!(normalize(input, "supertonic3", "ar", &binding), input);
    }
    #[test]
    fn dollar_amounts_respect_language_and_boundaries() {
        let binding = Binding {
            currency_words: true,
            ..Default::default()
        };
        assert_eq!(
            normalize("$1 $2 5$.", "kokoro", "en-US", &binding),
            "1 dollar 2 dollars 5 dollars."
        );
        assert_eq!(
            normalize("١$ ٢$ ٥$ ١١$ ١٠٣$", "supertonic3", "ar", &binding),
            "دولار واحد دولاران خمسة دولارات أحد عشر دولار ١٠٣ دولارات"
        );
        let unchanged = "$PATH $5.20 5.20$ 01$ -5$ 1234567$ 03/04/2026 abc5$";
        assert_eq!(normalize(unchanged, "kokoro", "en", &binding), unchanged);
        assert_eq!(normalize("`5$`", "kokoro", "en", &binding), "5$");
        assert_eq!(normalize("5$", "kokoro", "fr", &binding), "5$");
        assert_eq!(normalize("5$", "remote", "en", &binding), "5$");
        assert_eq!(
            normalize("5$", "kokoro", "en", &Binding::default()),
            "5 dollars"
        );
        assert_eq!(
            normalize("0$ 10$ 21$ 99$ 100$", "supertonic3", "ar", &binding),
            "صفر دولار عشرة دولارات واحد وعشرون دولار تسعة وتسعون دولار 100 دولار"
        );
    }
    #[test]
    fn cleanup_slashes_conservatively_and_can_be_disabled() {
        let binding = Binding::default();
        assert_eq!(
            normalize(
                "heap/data word/word. ذاكرة/بيانات",
                "kokoro",
                "en",
                &binding
            ),
            "heap, data word, word. ذاكرة, بيانات"
        );
        let literal = "/home/user x/y/z 3/4 03/04/2026 -heap/data heap/data$";
        assert_eq!(normalize(literal, "kokoro", "en", &binding), literal);
        assert_eq!(
            normalize("`heap/data`", "kokoro", "en", &binding),
            "heap/data"
        );
        let disabled = Binding {
            clean_text: false,
            lowercase: true,
            ..Default::default()
        };
        let source = "NASA heap/data 5$ ۱۲۳";
        assert_eq!(normalize(source, "kokoro", "en", &disabled), source);
        assert_eq!(normalize(source, "supertonic3", "ar", &disabled), source);
    }
    /// What the voice gets for each planned part of a text.
    fn spoken(source: &str) -> Vec<String> {
        crate::text::plan_units(source, 240)
            .unwrap()
            .iter()
            .map(|unit| {
                let binding = Binding::default();
                let text = normalize_with_context(
                    &unit.text,
                    "kokoro",
                    "en",
                    &binding,
                    unit.starts_in_code,
                );
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|text| !text.is_empty())
            .collect()
    }
    #[test]
    fn a_block_of_code_is_skipped_also_when_it_is_empty_or_long() {
        assert_eq!(
            spoken(
                "===\nHere **AC is the middle step**, so.\nIt passes through AC:\n\n```\n\n```\n"
            ),
            ["Here AC is the middle step, so.", "It passes through AC:"]
        );
        let long = format!(
            "Before. ```rust {} heap.data 5$! ``` After it.",
            "word. ".repeat(100)
        );
        assert_eq!(spoken(&long), ["Before.", "After it."]);
    }
    #[test]
    fn half_a_block_silences_nothing_and_code_alone_is_read() {
        assert_eq!(spoken("Look: ``` all of this"), ["Look: all of this"]);
        assert_eq!(spoken("the end ``` and after"), ["the end and after"]);
        assert_eq!(spoken("```\nLDA ADS\n```"), ["LDA ADS"]);
    }
    #[test]
    fn links_are_skipped_and_their_words_are_kept() {
        assert_eq!(
            spoken("See [the guide](https://a.test/b?c=1), or https://a.test/x.y. Then (www.a.test) go."),
            ["See the guide, or.", "Then () go."]
        );
        assert!(spoken("https://example.test/a/b").is_empty());
        let long = format!(
            "Read [this](https://a.test/?{}). Next.",
            "x=1&!".repeat(200)
        );
        assert_eq!(spoken(&long), ["Read this.", "Next."]);
    }
    #[test]
    fn symbols_without_words_never_reach_the_voice() {
        for only in ["===", "--- ***", "→", "• | #", "` `", "😀", "?!", "\"."] {
            assert!(spoken(only).is_empty(), "{only}");
        }
        assert_eq!(
            spoken("## Title — a → b | c 😀 • PTR = ADS & 2 + 2"),
            ["Title — a b c PTR = ADS & 2 + 2"]
        );
        assert_eq!(spoken("السعر ← ٥ ==="), ["السعر ٥"]);
    }
    #[test]
    fn blanks_and_underscores_are_never_read() {
        let rest = "is a transformation from instruction code bits to address in";
        for blank in ["______", "_ _ _ _", "(____)", "`____`", "__ ____"] {
            let said = spoken(&format!("{blank} {rest}\ncontrol memory")).join(" ");
            assert!(said.ends_with(&format!("{rest} control memory")), "{said}");
            assert!(!said.contains('_'), "{said}");
        }
        assert_eq!(
            spoken("The ____ is____a `my_name` and __init__, or 1.____ 2.____"),
            ["The is a my name and init, or 1. 2."]
        );
        assert_eq!(spoken("The .......... is here").join(" "), "The … is here");
        assert_eq!(
            spoken("______ هو تحويل ـــــــ التعليمة"),
            ["هو تحويل التعليمة"]
        );
        assert!(spoken("____").is_empty() && spoken("ـــــ").is_empty());
    }
    #[test]
    fn supertonic_maps_extended_arabic_indic_digits() {
        let binding = Binding::default();
        assert_eq!(
            normalize("۱۲۳ ١٢٣", "supertonic3", "ar", &binding),
            "123 ١٢٣"
        );
        assert_eq!(normalize("۱۲۳", "kokoro", "ar", &binding), "۱۲۳");
    }
}
