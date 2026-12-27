//! The keyboard and the floating button of the Android app.
use super::*;
use smalltalkai::config::BarKey;

/// What most people look for, and the rest only when they ask for it.
pub(crate) fn keyboard_page(s: &App) -> El {
    let phone = &s.state["phone"];
    let ready = |name: &str| phone[name] == true;
    let more = s.selected("more") == "open";
    let mut parts = Vec::new();
    if !(ready("microphone") && ready("keyboard")) {
        parts.push(section(
            s,
            "win.start",
            "info",
            [
                step(
                    s,
                    "ask-mic",
                    ready("microphone"),
                    ["win.mic_ready", "win.mic_missing"],
                    ["", "win.allow"],
                    ["", "ask_microphone"],
                ),
                step(
                    s,
                    "ask-keyboard",
                    ready("keyboard"),
                    ["win.keyboard_ready", "win.keyboard_missing"],
                    ["win.switch_keyboard", "win.turn_on"],
                    ["choose_keyboard", "enable_keyboard"],
                ),
            ],
        ));
    }
    parts.extend([
        section(
            s,
            "win.top_bar",
            "bar",
            button_bar(s, "android.top_bar", "top-bar", TOP_BUTTONS),
        ),
        section(
            s,
            "win.typing",
            "keys",
            [
                toggle(s, "android.suggestions", "win.suggestions", true),
                toggle(s, "android.autocorrect", "win.autocorrect", true),
                toggle(s, "android.glide", "win.glide", true),
                toggle(
                    s,
                    "android.clipboard_history",
                    "win.clipboard_history",
                    true,
                ),
                toggle(s, "android.haptics", "win.haptics", true),
            ],
        ),
        section(s, "win.typing_look", "palette", typing_keys(s)),
        section(
            s,
            "win.voice_only",
            "mic",
            [
                note(t("win.voice_only_help")),
                toggle(s, "android.auto_start", "win.auto_start", true),
                toggle(s, "android.auto_return", "win.auto_return", true),
            ],
        ),
        bar([button(
            s,
            "keyboard-more",
            &t(if more {
                "win.keyboard_less"
            } else {
                "win.keyboard_more"
            }),
            "",
            true,
            move |s: &mut App, _| s.select("more", if more { "" } else { "open" }),
        )]),
    ]);
    if more {
        parts.extend(more_keyboard(s));
    }
    parts.push(section(
        s,
        "win.keyboard_credit",
        "info",
        [
            note(t("win.keyboard_credit_text")),
            bar([command(
                s,
                "keyboard-credit",
                "win.keyboard_credit_open",
                "",
                true,
                "platform-action",
                "keyboard_credit",
            )]),
        ],
    ));
    flow(s, parts)
}

pub(crate) fn more_keyboard(s: &App) -> [El; 4] {
    let suggests = *s.get("android.suggestions") == json!(true);
    [
        section(
            s,
            "win.more_typing",
            "keys",
            [
                toggle(s, "android.next_words", "win.next_words", suggests),
                toggle(
                    s,
                    "android.space_after_word",
                    "win.space_after_word",
                    suggests,
                ),
                toggle(s, "android.auto_caps", "win.auto_caps", true),
                toggle(s, "android.double_space", "win.double_space", true),
            ],
        ),
        section(
            s,
            "win.more_keys",
            "keys",
            [
                named(
                    "win.hold_delay",
                    true,
                    pick(
                        s,
                        "android.hold_delay",
                        "win.hold_delay",
                        &[
                            ("short", "win.hold_short"),
                            ("normal", "win.hold_normal"),
                            ("long", "win.hold_long"),
                        ],
                        true,
                    ),
                ),
                toggle(s, "android.ctrl_key", "win.ctrl_key", true),
                toggle(s, "android.emoji_key", "win.emoji_key", true),
                toggle(s, "android.arrow_keys", "win.arrow_keys", true),
                toggle(s, "android.tools_row", "win.tools_row", true),
                toggle(s, "android.slide_words", "win.slide_words", true),
                toggle(s, "android.key_symbols", "win.key_symbols", true),
                toggle(s, "android.key_popups", "win.key_popups", true),
                toggle(s, "android.key_sound", "win.key_sound", true),
                toggle(s, "android.eastern_digits", "win.eastern_digits", true),
            ],
        ),
        section(
            s,
            "win.typing_learn",
            "book",
            [
                toggle(s, "android.learn_words", "win.learn_words", true),
                faint(t("win.learn_hint")),
                bar([command(
                    s,
                    "forget-learned",
                    "win.forget_learned",
                    "",
                    true,
                    "platform-action",
                    "forget_learned",
                )]),
            ],
        ),
        section(
            s,
            "win.keyboard_languages",
            "keys",
            [models::keyboard_languages(s)],
        ),
    ]
}

/// What can stand in the row above the letters.
pub(crate) const TOP_BUTTONS: &[(&str, &str)] = &[
    ("talk", "win.bar_talk"),
    ("repeat", "win.bar_repeat"),
    ("emoji", "win.bar_emoji"),
    ("clipboard", "win.bar_clipboard"),
    ("language", "win.bar_language"),
    ("hand_left", "win.bar_hand_left"),
    ("hand_right", "win.bar_hand_right"),
    ("settings", "win.bar_settings"),
    ("undo", "win.bar_undo"),
    ("redo", "win.bar_redo"),
    ("select_all", "win.bar_select_all"),
    ("cut", "win.bar_cut"),
    ("copy", "win.bar_copy"),
    ("paste", "win.bar_paste"),
    ("escape", "win.bar_escape"),
    ("tab", "win.bar_tab"),
    ("ctrl", "win.bar_ctrl"),
    ("alt", "win.bar_alt"),
    ("shift", "win.bar_shift"),
    ("left", "win.bar_left"),
    ("right", "win.bar_right"),
    ("up", "win.bar_up"),
    ("down", "win.bar_down"),
    ("home", "win.bar_home"),
    ("end", "win.bar_end"),
];

/// What can stand above the letters in VR: also what only a desktop needs.
pub(crate) const VR_BUTTONS: &[(&str, &str)] = &[
    ("talk", "win.bar_talk"),
    ("repeat", "win.bar_repeat"),
    ("language", "win.bar_language"),
    ("emoji", "win.bar_emoji"),
    ("escape", "win.bar_escape"),
    ("tab", "win.bar_tab"),
    ("ctrl", "win.bar_ctrl"),
    ("alt", "win.bar_alt"),
    ("win", "win.bar_win"),
    ("shift", "Shift"),
    ("select_all", "win.bar_select_all"),
    ("undo", "win.bar_undo"),
    ("redo", "win.bar_redo"),
    ("cut", "win.bar_cut"),
    ("copy", "win.bar_copy"),
    ("paste", "win.bar_paste"),
    ("left", "win.bar_left"),
    ("up", "win.bar_up"),
    ("down", "win.bar_down"),
    ("right", "win.bar_right"),
    ("delete", "win.bar_delete"),
    ("insert", "win.bar_insert"),
    ("home", "win.bar_home"),
    ("end", "win.bar_end"),
    ("page_up", "win.bar_page_up"),
    ("page_down", "win.bar_page_down"),
    ("f1", "F1"),
    ("f2", "F2"),
    ("f3", "F3"),
    ("f4", "F4"),
    ("f5", "F5"),
    ("f6", "F6"),
    ("f7", "F7"),
    ("f8", "F8"),
    ("f9", "F9"),
    ("f10", "F10"),
    ("f11", "F11"),
    ("f12", "F12"),
    ("print_screen", "win.bar_print_screen"),
    ("menu", "win.bar_menu"),
    ("pause", "win.bar_pause"),
    ("caps_lock", "win.bar_caps_lock"),
    ("num_lock", "win.bar_num_lock"),
    ("scroll_lock", "win.bar_scroll_lock"),
    ("play_pause", "win.bar_play_pause"),
    ("previous", "win.bar_previous"),
    ("next", "win.bar_next"),
    ("mute", "win.bar_mute"),
    ("volume_down", "win.bar_volume_down"),
    ("volume_up", "win.bar_volume_up"),
];

/// The list with `name` there or not, or one place further on.
pub(crate) fn put_button(mut list: Vec<String>, name: &str, on: bool) -> Vec<String> {
    list.retain(|item| item != name);
    if on {
        list.push(name.to_owned());
    }
    list
}

pub(crate) fn move_button(mut list: Vec<String>, name: &str, later: bool) -> Vec<String> {
    if let Some(at) = list.iter().position(|item| item == name) {
        let to = if later { at + 1 } else { at.wrapping_sub(1) };
        if to < list.len() {
            list.swap(at, to);
        }
    }
    list
}

/// What is written on a button without a picture.
pub(crate) fn cap_words(name: &str) -> String {
    match name {
        "talk" => t("win.bar_talk"),
        "language" => "ع".into(),
        other => serde_json::from_value::<BarKey>(json!(other))
            .map_or_else(|_| String::new(), |key| key.label().into()),
    }
}

/// The row as it is on the keyboard, to press what should move or go, and below it what can be added.
/// The same for the phone and for VR.
pub(crate) fn button_bar(
    s: &App,
    path: &'static str,
    list: &'static str,
    buttons: &'static [(&'static str, &'static str)],
) -> Vec<El> {
    let now: Vec<String> = s
        .get(path)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect();
    let chosen = buttons
        .iter()
        .find(|button| button.0 == s.selected(list) && now.iter().any(|name| name == button.0));
    let cap = |&(name, words): &(&'static str, &'static str), on: bool| {
        let kept = now.clone();
        let there = now.iter().any(|item| item == name);
        keycap(
            s,
            &format!("{list}:{name}"),
            (&cap_words(name), &t(words)),
            KEY_ICONS.iter().find(|icon| icon.name == name),
            (name == "talk", on),
            move |s: &mut App, _| {
                if !there {
                    s.set(path, json!(put_button(kept.clone(), name, true)));
                }
                s.select(list, if on { "" } else { name });
            },
        )
    };
    // The keyboard goes from left to right in every language.
    let keys = |caps: Vec<El>| {
        row()
            .w_full()
            .dir(rune::Direction::Ltr)
            .flex_wrap()
            .gap(4.0)
            .children(caps)
    };
    let shown = now
        .iter()
        .filter_map(|name| buttons.iter().find(|button| button.0 == name))
        .map(|button| cap(button, chosen == Some(button)))
        .collect();
    let others: Vec<El> = buttons
        .iter()
        .filter(|button| !now.iter().any(|name| name == button.0))
        .map(|button| cap(button, false))
        .collect();
    let mut out = vec![col()
        .w_full()
        .padding(7.0)
        .child(bevel(Edge::Sunken, theme().field))
        .child(keys(shown))];
    if let Some(&(name, words)) = chosen {
        let step = |id: &str, label: &str, art: &str, later: bool| {
            let kept = now.clone();
            let next = move_button(now.clone(), name, later);
            keycap(
                s,
                id,
                (art, &format!("{}: {}", t(label), t(words))),
                None,
                (false, false),
                move |s: &mut App, _| {
                    if next != kept {
                        s.set(path, json!(next));
                    }
                },
            )
        };
        let kept = now.clone();
        out.push(note(t(words)));
        out.push(
            row()
                .w_full()
                .dir(rune::Direction::Ltr)
                .gap(6.0)
                .items_center()
                .child(step(
                    &format!("{list}-earlier"),
                    "win.move_earlier",
                    "◀",
                    false,
                ))
                .child(step(&format!("{list}-later"), "win.move_later", "▶", true))
                .child(button(
                    s,
                    &format!("{list}-remove"),
                    &t("win.bar_take_off"),
                    "",
                    true,
                    move |s: &mut App, _| {
                        s.set(path, json!(put_button(kept.clone(), name, false)));
                        s.select(list, "");
                    },
                )),
        );
    } else {
        out.push(faint(t("win.top_bar_hint")));
    }
    if !others.is_empty() {
        out.push(caption("win.bar_add"));
        out.push(keys(others));
    }
    out
}

pub(crate) const TYPING_LANGUAGES: [(&str, &str); 4] = [
    ("auto", "win.typing_auto"),
    ("both", "win.typing_both"),
    ("en", "win.typing_en"),
    ("ar", "win.typing_ar"),
];
pub(crate) fn typing_keys(s: &App) -> Vec<El> {
    let choose = |path: &'static str, name: &str, list: &[(&str, &str)]| {
        named(name, true, pick(s, path, name, list, true))
    };
    vec![
        choose(
            "android.typing_language",
            "win.typing_language",
            &TYPING_LANGUAGES,
        ),
        choose(
            "android.hand",
            "win.hand",
            &[
                ("full", "win.hand_full"),
                ("left", "win.hand_left"),
                ("right", "win.hand_right"),
            ],
        ),
        choose(
            "android.key_height",
            "win.key_height",
            &[
                ("low", "win.height_low"),
                ("normal", "win.height_normal"),
                ("tall", "win.height_tall"),
            ],
        ),
        toggle(s, "android.number_row", "win.number_row", true),
    ]
}

pub(crate) fn floating_page(s: &App) -> El {
    let phone = &s.state["phone"];
    let allowed = phone["floating_allowed"] == true;
    let on_screen = phone["floating_shown"] == true;
    let show = [
        "win.floating_on",
        if on_screen { "win.hide" } else { "win.show" },
    ];
    flow(
        s,
        [
            section(
                s,
                "win.floating",
                "screen",
                [
                    note(t("win.floating_help")),
                    step(
                        s,
                        "floating",
                        allowed,
                        [show[0], "win.floating_missing"],
                        [show[1], "win.allow"],
                        ["toggle_floating", "allow_floating"],
                    ),
                    faint(t("win.floating_restricted")).hidden(allowed),
                    bar([command(
                        s,
                        "app-info",
                        "win.app_info",
                        "",
                        true,
                        "platform-action",
                        "app_info",
                    )])
                    .hidden(allowed),
                    toggle(s, "android.float_copies", "win.float_copies", allowed),
                    named(
                        "win.float_shots",
                        allowed,
                        pick(
                            s,
                            "android.float_shots",
                            "win.float_shots",
                            &[
                                ("off", "win.off"),
                                ("read", "win.shots_read"),
                                ("copy", "win.shots_copy"),
                            ],
                            allowed,
                        ),
                    ),
                ],
            ),
            half(
                ["win.voices", "win.image_model"],
                models::link(s, "tts"),
                models::link(s, "ocr"),
            ),
        ],
    )
}
