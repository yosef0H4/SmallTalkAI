use super::*;
#[test]
fn typing_speed_survives_the_slider() {
    for percent_now in 0..=99 {
        assert_eq!(
            percent(words_per_minute(f64::from(percent_now)) as f64),
            f64::from(percent_now)
        );
    }
}
/// Every button can be chosen, and the usual ones are among them.
#[test]
fn the_top_row_offers_every_button() {
    use smalltalkai::config::{BarKey, TopButton};
    for (name, _) in TOP_BUTTONS {
        serde_json::from_value::<TopButton>(json!(name)).unwrap();
    }
    for usual in TopButton::USUAL {
        let name = json!(usual);
        assert!(TOP_BUTTONS.iter().any(|button| name == button.0));
    }
    for (name, _) in VR_BUTTONS {
        serde_json::from_value::<BarKey>(json!(name)).unwrap();
        let drawn = KEY_ICONS.iter().any(|icon| icon.name == *name);
        assert!(drawn || !cap_words(name).is_empty(), "{name} is blank");
    }
    for usual in BarKey::USUAL {
        let name = json!(usual);
        assert!(VR_BUTTONS.iter().any(|button| name == button.0));
    }
}
#[test]
fn buttons_are_added_removed_and_moved() {
    let list = || ["emoji", "talk", "tab"].map(str::to_owned).to_vec();
    assert_eq!(put_button(list(), "talk", false), ["emoji", "tab"]);
    assert_eq!(
        put_button(list(), "undo", true),
        ["emoji", "talk", "tab", "undo"]
    );
    assert_eq!(move_button(list(), "talk", false), ["talk", "emoji", "tab"]);
    assert_eq!(move_button(list(), "talk", true), ["emoji", "tab", "talk"]);
    assert_eq!(move_button(list(), "emoji", false), list());
    assert_eq!(move_button(list(), "tab", true), list());
}
#[test]
fn search_finds_settings_in_both_languages() {
    assert!(search("key")
        .iter()
        .any(|found| (found.0, found.1) == (1, 2)));
    words::set_arabic(true);
    assert!(search("مفتاح")
        .iter()
        .any(|found| (found.0, found.1) == (1, 2)));
    assert!(!search("key").is_empty());
    words::set_arabic(false);
}
#[test]
fn every_setting_a_page_names_exists() {
    let config = serde_json::to_value(smalltalkai::config::AppConfig::default()).unwrap();
    for page in &PAGES {
        let areas = AREAS.iter().flat_map(|area| area.1);
        for key in page.tabs.iter().flat_map(|tab| tab.2).chain(areas) {
            // A list that is empty by default is left out of the file.
            let known = key.starts_with("android.")
                || key.starts_with("voice.")
                || !crate::state::at(&config, key).is_null()
                || [
                    "speech.single_model_filename",
                    "speech.remote_languages",
                    "reading.playback.output_device",
                    "subtitles.model",
                    "subtitles.runtime",
                    "subtitles.graphics_card",
                    "subtitles.app",
                    "reading.read_along.sequence",
                    "reading.read_along.advance_key",
                ]
                .contains(key);
            assert!(known, "{key}");
        }
    }
    for (_, path, _) in SHORTCUTS {
        assert!(crate::state::at(&config, path).is_string(), "{path}");
    }
}
#[test]
fn recorded_keys_read_like_a_shortcut() {
    let event = |key: &str, down: bool| json!({"key":key,"down":down,"at_ms":0});
    assert_eq!(
        key_names(&[
            event("ControlLeft", true),
            event("KeyA", true),
            event("KeyA", false),
            event("ControlLeft", false)
        ]),
        "Ctrl + A"
    );
    assert_eq!(key_names(&[event("ArrowRight", true)]), "Right");
    assert!(
        known_key("Digit1") && known_key("F12") && !known_key("F13") && !known_key("BrowserBack")
    );
}
