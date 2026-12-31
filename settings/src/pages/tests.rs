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
        .any(|found| (found.page, found.tab, found.area) == (1, 0, "win.cleanup")));
    words::set_arabic(true);
    assert!(search("مفتاح")
        .iter()
        .any(|found| (found.page, found.tab, found.area) == (1, 0, "win.cleanup")));
    assert!(!search("key").is_empty());
    words::set_arabic(false);
}
#[test]
fn every_setting_a_page_names_exists() {
    let config = serde_json::to_value(smalltalkai::config::AppConfig::default()).unwrap();
    for page in &PAGES {
        let areas = page.tabs.iter().flat_map(|tab| tab.2);
        for key in areas.flat_map(|id| {
            let area = AREAS.iter().find(|area| area.id == *id);
            area.unwrap_or_else(|| panic!("{id} is not in the list"))
                .keys
        }) {
            // A list that is empty by default is left out of the file.
            let known = key.starts_with("android.")
                || key.starts_with("voice.")
                || !crate::state::at(&config, key).is_null()
                || [
                    "speech.single_model_filename",
                    "speech.remote_languages",
                    "reading.playback.output_device",
                    "reading.say.output_device",
                    "reading.say.selection",
                    "reading.live_talk.output_device",
                    "reading.live_talk.second_output_device",
                    "reading.live_talk.selection",
                    "live_talk.subtitles.model",
                    "live_talk.subtitles.runtime",
                    "live_talk.subtitles.graphics_card",
                    "reading.say.phrases",
                    "reading.shortcuts.phrases",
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
    for Shortcut { path, .. } in SHORTCUTS {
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
/// An unplugged device stays chosen, under a name that says so; one that is there is listed once.
#[test]
fn an_unplugged_device_is_not_shown_as_a_number() {
    let names = |chosen: Value| -> Vec<String> {
        let devices = vec![choice(Value::Null, "Usual"), choice("a", "Desk")];
        let shown = with_chosen(devices, &chosen, true).into_iter();
        shown.map(|device| device.name).collect()
    };
    assert_eq!(names(Value::Null), ["Usual", "Desk"]);
    assert_eq!(names(json!("a")), ["Usual", "Desk"]);
    let gone = names(json!("wasapi:{0.0}"));
    assert_eq!(gone[..2], ["Usual", "Desk"]);
    assert!(gone.len() == 3 && !gone[2].contains("wasapi"));
}
/// A sentence keeps its keys while it stays, and no two things have the same ones.
#[test]
fn sentences_have_shortcuts_of_their_own() {
    let mut s = App::new(None, None);
    s.set("reading.say.phrases", json!(["Yes. No.", "Bye."]));
    let (yes, bye) = (phrase_path("Yes. No."), phrase_path("Bye."));
    assert_eq!(assign_shortcut(&mut s, &yes, "Ctrl+Alt+1"), Ok(()));
    assert!(assign_shortcut(&mut s, &bye, "ctrl+alt+1").is_err());
    assert!(assign_shortcut(&mut s, "general.record_hotkey", "Ctrl+Alt+1").is_err());
    assert_eq!(assign_shortcut(&mut s, &bye, "Ctrl+Alt+2"), Ok(()));
    assert_eq!(keys_of(&s, &yes), "Ctrl+Alt+1");
    // Without the sentence its keys are free again.
    s.set("reading.say.phrases", json!(["Bye."]));
    assert_eq!(
        assign_shortcut(&mut s, "general.record_hotkey", "Ctrl+Alt+1"),
        Ok(())
    );
    set_keys(&mut s, &bye, "None");
    assert_eq!(s.get("reading.shortcuts.phrases"), &json!({}));
}
/// The app and the desktop call each shortcut what the list here says.
#[test]
fn shortcuts_have_the_names_the_app_uses() {
    let mut s = App::new(None, None);
    for one in SHORTCUTS {
        s.set(one.path, json!("Ctrl+Alt+F9"));
        let config: smalltalkai::config::AppConfig =
            serde_json::from_value(s.config.clone()).unwrap();
        let reader = &config.reading.shortcuts;
        let mut all = smalltalkai::shortcuts::configured(&config, Some(reader));
        let found = all.find(|(_, keys)| *keys == "Ctrl+Alt+F9").unwrap().0;
        assert_eq!(found, one.id, "{}", one.path);
        s.set(one.path, json!("None"));
    }
}
/// Where the desktop keeps the keys they are only shown, as the desktop has them.
#[test]
fn keys_the_desktop_keeps_are_not_changed_here() {
    crate::platform::LOOK_AS.with(|name| name.set(Some("linux")));
    let mut s = App::new(None, None);
    s.dialog = None;
    let mut tx = Tx::default();
    let record = "general.record_hotkey";
    s.set("reading.say.phrases", json!(["Yes.", "Bye."]));
    s.set("general.linux_hotkey_backend", json!("portal"));
    s.set(record, json!("Meta+Shift+Z"));
    let yes = smalltalkai::shortcuts::phrase_id("Yes.");
    s.state = json!({
        "linux_hotkeys": {"requested": "portal", "status": "active", "desktop_keys": true},
        "shortcut_state": {"record": "Meta+F9", yes: "Meta+1"},
    });
    assert_eq!(keys_now(&s, record), "Meta + F9");
    assert_eq!(keys_now(&s, "general.cancel_hotkey"), t("win.none"));
    assert_eq!(keys_now(&s, &phrase_path("Yes.")), "Meta + 1");
    change_keys(&mut s, record, &mut tx);
    assert!(s.dialog.is_none() && s.is("setup-keys"));
    assert_eq!(s.str(record), "Meta+Shift+Z");
    // A sentence without a shortcut asks for one by being saved. The desktop then asks for its keys.
    s.busy.clear();
    change_keys(&mut s, &phrase_path("Bye."), &mut tx);
    assert!(s.dialog.is_none() && !s.is("setup-keys"));
    let saved = s.get("reading.shortcuts.phrases")["Bye."].clone();
    assert_eq!(saved, smalltalkai::shortcuts::KEPT_BY_DESKTOP);
    assert_eq!(keys_now(&s, &phrase_path("Bye.")), t("win.none"));
    // Hyprland and X11 take theirs from Settings.
    s.state["linux_hotkeys"]["desktop_keys"] = json!(false);
    assert_eq!(keys_now(&s, record), "Meta + Shift + Z");
    change_keys(&mut s, record, &mut tx);
    assert!(s.dialog.is_some());
    // Something else was chosen since the app last said how it is.
    s.set("general.linux_hotkey_backend", json!("desktop"));
    assert!(desktop_keys(&s));
    crate::platform::LOOK_AS.with(|name| name.set(None));
}
/// The list of all shortcuts has each group once, and "Reset this page" covers what a page shows.
#[test]
fn shortcuts_are_shown_and_reset_where_they_belong() {
    let mut groups: Vec<usize> = SHORTCUTS.iter().map(|one| one.place().0).collect();
    groups.dedup();
    let mut once = groups.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(groups.len(), once.len(), "{groups:?}");
    for one in SHORTCUTS {
        for area in [one.area, "win.shortcuts"] {
            let mut places = PAGES.iter().enumerate().flat_map(|(page, tabs)| {
                (0..tabs.tabs.len()).map(move |tab| (page, tab, tabs.tabs[tab].0))
            });
            let (page, tab, _) = places.find(|place| place.2 == area).expect(area);
            assert!(reset_keys(page, tab).contains(&one.path), "{}", one.path);
        }
        // Only what belongs to no page is nowhere but in the list of all.
        assert_eq!(one.group.is_empty(), one.area == "win.shortcuts");
        assert!(one.group.is_empty() || shortcuts_in(one.group).any(|path| path == one.path));
        let (page, tab) = one.place();
        let found = search(&t(one.name));
        let there = |found: &Found| (found.page, found.tab) == (page, tab);
        let found = found.iter().any(|it| there(it) && it.name == t(one.name));
        assert!(found, "{}", one.name);
    }
}
/// A press anywhere in the big box starts the typing there, not only one on its first line.
#[test]
fn the_text_box_takes_a_press_in_its_empty_part() {
    for size in [(900.0, 640.0), (412.0, 860.0)] {
        let app = crate::app(|| App::new(None, None));
        let mut rt = app.headless_runtime(size, rune::Env::new(false, 1.0));
        rt.update(|s, _| {
            s.dialog = None;
            s.visit("win.text_and_files");
        });
        (0..3).for_each(|_| {
            rt.frame(0.1);
        });
        let elements = rt.elements();
        let field = elements
            .iter()
            .find(|one| one.key.as_deref() == Some("text"));
        let [_, _, _, height] = field.expect("the text box").rect;
        assert!(height > 150.0, "only {height} of the box takes a press");
        rt.try_click("text").unwrap();
        rt.frame(0.1);
        assert_eq!(rt.state.typing.as_deref(), Some("text"));
    }
}
/// Looking at the captions of a recording loses nothing that was changed in its text.
#[test]
fn another_format_keeps_what_was_changed() {
    let app = crate::app(|| App::new(None, None));
    let mut rt = app.headless_runtime((900.0, 640.0), rune::Env::new(false, 1.0));
    rt.update(|s, _| {
        s.dialog = None;
        s.set("general.transcript_format", json!("srt"));
        sample_transcript(s);
        assert!(s.text.starts_with("1\n00:00:02,000 --> "), "{}", s.text);
        s.text.push_str("mine");
        s.show_as(Format::Text);
        assert_eq!(s.text, s.plain_text());
        s.text = "Corrected.".into();
        s.show_as(Format::Srt);
        assert!(s.text.ends_with("mine"));
        // Reading aloud says the corrected words, not the times.
        assert_eq!(s.plain_text(), "Corrected.");
        s.show_as(Format::Text);
        assert_eq!(s.text, "Corrected.");
        // Without times there is nothing to choose.
        s.show_transcript(String::from("Only words.").into());
        assert!(s.transcript.is_none() && s.text == "Only words.");
    });
}
/// What is found is scrolled to, also at the end of a long page.
#[test]
fn a_found_setting_is_on_the_screen() {
    let app = crate::app(|| App::new(None, None));
    let mut rt = app.headless_runtime((900.0, 640.0), rune::Env::new(false, 1.0));
    rt.update(|s, _| {
        s.dialog = None;
        s.edit("find").replace_text("screenshot");
    });
    (0..3).for_each(|_| {
        rt.frame(0.1);
    });
    rt.try_click("found:0").unwrap();
    (0..20).for_each(|_| {
        rt.frame(0.1);
    });
    let elements = rt.elements();
    let key = area_key("win.picture");
    let found = elements.iter().find(|one| one.key.as_deref() == Some(&key));
    let [_, _, _, height] = found.expect("the group").visible;
    assert!(height > 40.0, "only {height} of it is on the screen");
}
