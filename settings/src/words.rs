//! Interface text, from the same catalogs the tray, overlay and Android app use.
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::LazyLock;

type Catalog = HashMap<String, String>;
fn catalog(parts: [&str; 2]) -> Catalog {
    let mut all = Catalog::new();
    for part in parts {
        all.extend(serde_json::from_str::<Catalog>(part).expect("valid catalog"));
    }
    all
}
static EN: LazyLock<Catalog> = LazyLock::new(|| {
    catalog([
        include_str!("../../assets/locales/desktop.en.json"),
        include_str!("../../assets/locales/en.json"),
    ])
});
static AR: LazyLock<Catalog> = LazyLock::new(|| {
    catalog([
        include_str!("../../assets/locales/desktop.ar.json"),
        include_str!("../../assets/locales/ar.json"),
    ])
});
/// Language code to its English, Arabic and own name.
static LANGUAGES: LazyLock<HashMap<String, [String; 3]>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/locales/languages.json"))
        .expect("valid language names")
});

thread_local! { static ARABIC: Cell<bool> = const { Cell::new(false) }; }

pub fn set_arabic(on: bool) {
    ARABIC.with(|cell| cell.set(on));
}
pub fn arabic() -> bool {
    ARABIC.with(Cell::get)
}

fn find(id: &str) -> Option<&'static str> {
    let own = if arabic() { AR.get(id) } else { None };
    own.or_else(|| EN.get(id)).map(String::as_str)
}

pub fn has(id: &str) -> bool {
    find(id).is_some()
}

/// The text for `id`. Anything that is not an id, such as a device name, comes back as it is.
pub fn t(id: &str) -> String {
    find(id).unwrap_or(id).to_owned()
}
pub fn english(id: &str) -> String {
    EN.get(id).cloned().unwrap_or_else(|| id.to_owned())
}
pub fn with(id: &str, args: &[(&str, &str)]) -> String {
    let mut text = t(id);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// The translation a backend answer names, if it names one this version knows.
pub fn response(id: Option<&str>, args: &Value) -> Option<String> {
    let mut text = find(id?)?.to_owned();
    let parsed;
    let args = match args {
        Value::String(raw) => {
            parsed = serde_json::from_str(raw).unwrap_or(Value::Null);
            &parsed
        }
        other => other,
    };
    for (name, value) in args.as_object().into_iter().flatten() {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        text = text.replace(&format!("{{{name}}}"), &value);
    }
    Some(text)
}

/// "ar", "Arabic", "Arabic (ar)" and "pt-br" all name a language.
pub fn language(name: &str) -> String {
    let clean = name.trim();
    let code = clean
        .rsplit_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .unwrap_or(clean);
    let names = LANGUAGES
        .get(code)
        .or_else(|| LANGUAGES.get(&code.to_lowercase()))
        .or_else(|| LANGUAGES.get(code.split('-').next().unwrap_or(code)))
        .or_else(|| {
            LANGUAGES
                .values()
                .find(|names| names[0].eq_ignore_ascii_case(clean))
        });
    names.map_or_else(
        || name.to_owned(),
        |names| names[usize::from(arabic())].clone(),
    )
}
/// A language's English name.
pub fn english_language(code: &str) -> &'static str {
    LANGUAGES.get(code).map_or("", |names| &names[0])
}
/// A language's name in itself, so typing "العربية" also finds Arabic.
pub fn own_name(code: &str) -> &'static str {
    LANGUAGES.get(code).map_or("", |names| &names[2])
}
/// Folds case and the Arabic letters people type in more than one way.
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !matches!(*c, '\u{064B}'..='\u{065F}' | '\u{0640}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            '٠'..='٩' => char::from(b'0' + (c as u32 - 0x0660) as u8),
            other => other,
        })
        .collect()
}
/// Whether every word of `query` is somewhere in `text`.
pub fn matches(query: &str, text: &str) -> bool {
    let text = fold(text);
    fold(query)
        .split_whitespace()
        .all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    #[test]
    fn both_languages_have_the_same_texts() {
        let missing: Vec<_> = super::EN
            .keys()
            .filter(|id| !super::AR.contains_key(*id))
            .collect();
        assert!(missing.is_empty(), "missing in Arabic: {missing:?}");
    }
    /// Every quoted name such as "win.stop" in this crate has a text.
    #[test]
    fn every_text_used_exists() {
        for source in [
            include_str!("kit.rs"),
            include_str!("main.rs"),
            include_str!("models.rs"),
            include_str!("pages.rs"),
            include_str!("platform.rs"),
            include_str!("state.rs"),
        ] {
            for id in source
                .split('"')
                .filter(|part| part.starts_with("win.") && !part.contains([' ', '{']))
            {
                assert!(super::EN.contains_key(id), "{id}");
            }
        }
    }
    #[test]
    fn languages_are_found_by_any_of_their_names() {
        assert_eq!(super::language("Arabic (ar)"), "Arabic");
        assert_eq!(super::language("en"), "English");
        assert!(super::matches("العربيه", super::own_name("ar")));
    }
}
