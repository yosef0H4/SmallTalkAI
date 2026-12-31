//! Shortcuts: one list for the page that shows them all and for each page they belong to.
use super::*;
use smalltalkai::shortcuts::KEPT_BY_DESKTOP;

/// Something that can be done with a shortcut.
pub struct Shortcut {
    /// What the app and the desktop call it.
    pub id: &'static str,
    pub name: &'static str,
    /// Where its keys are saved.
    pub path: &'static str,
    /// The page (tab) it belongs to.
    pub area: &'static str,
    /// The group on a page that has what it does, and so its keys too.
    pub group: &'static str,
}
const fn shortcut(
    id: &'static str,
    name: &'static str,
    path: &'static str,
    area: &'static str,
    group: &'static str,
) -> Shortcut {
    Shortcut {
        id,
        name,
        path,
        area,
        group,
    }
}
/// The page that shows every shortcut.
const ALL: &str = "win.shortcuts";
#[rustfmt::skip]
pub const SHORTCUTS: &[Shortcut] = &[
    shortcut("shortcuts", "win.key_show", "general.show_shortcuts_hotkey", ALL, ""),
    shortcut("cancel", "win.key_cancel", "general.cancel_hotkey", ALL, ""),
    shortcut("retry", "win.key_retry", "general.retry_delivery_hotkey", ALL, ""),
    shortcut("record", "win.key_record", "general.record_hotkey", "win.dictation", "win.talking"),
    shortcut("delivery", "win.key_delivery", "general.toggle_delivery_hotkey", "win.dictation", "win.delivery"),
    shortcut("cleanup", "win.key_cleanup", "general.toggle_cleanup_hotkey", "win.dictation", "win.cleanup"),
    shortcut("subtitles", "win.key_subtitles", "general.subtitles_hotkey", "win.subtitles", "win.subtitles"),
    shortcut("subtitles-lock", "win.key_subtitles_lock", "general.subtitles_lock_hotkey", "win.subtitles", "win.subs_lock"),
    shortcut("read-selection", "win.key_selection", "reading.shortcuts.read_selection", "win.read_aloud", "win.reading_now"),
    shortcut("listen-clipboard", "win.key_copies", "reading.shortcuts.listen_clipboard", "win.read_aloud", "win.reading_now"),
    shortcut("say", "win.key_say", "reading.shortcuts.say", "win.say", "win.say"),
    shortcut("live-talk", "win.key_live_talk", "general.live_talk_hotkey", "win.live_talk", "win.live_talk"),
    shortcut("copy-region", "win.copy_screen", "reading.shortcuts.copy_region", "win.screen_to_text", "win.from_screen"),
    shortcut("read-region", "win.read_screen", "reading.shortcuts.read_region", "win.screen_to_text", "win.from_screen"),
    shortcut("read-along", "win.start_along", "reading.shortcuts.read_along", "win.screen_to_text", "win.along"),
];

impl Shortcut {
    /// The page and tab it belongs to.
    pub fn place(&self) -> (usize, usize) {
        place_of(self.area)
    }
}

/// Where the shortcuts of `area` are saved.
pub fn shortcut_paths(area: &str) -> impl Iterator<Item = &'static str> + '_ {
    SHORTCUTS
        .iter()
        .filter(move |shortcut| shown(ALL) && (area == ALL || shortcut.area == area))
        .map(|shortcut| shortcut.path)
}
/// Where the shortcuts that are next to what they do in `group` are saved.
pub fn shortcuts_in(group: &str) -> impl Iterator<Item = &'static str> + '_ {
    SHORTCUTS
        .iter()
        .filter(move |shortcut| shown(ALL) && shortcut.group == group)
        .map(|shortcut| shortcut.path)
}

/// Before the text of a quick sentence, where another shortcut has its path.
const PHRASE: &str = "phrase:";
const PHRASES: &str = "reading.shortcuts.phrases";
pub(crate) fn phrase_path(phrase: &str) -> String {
    format!("{PHRASE}{phrase}")
}
pub(crate) fn keys_of<'a>(s: &'a App, path: &str) -> &'a str {
    match path.strip_prefix(PHRASE) {
        Some(phrase) => s.get(PHRASES)[phrase].as_str().unwrap_or("None"),
        None => s.str(path),
    }
}
pub(crate) fn set_keys(s: &mut App, path: &str, keys: &str) {
    let Some(phrase) = path.strip_prefix(PHRASE) else {
        return s.set(path, json!(keys));
    };
    // Sentences that are gone take their keys with them.
    let there = s.phrases();
    let mut all = s.get(PHRASES).as_object().cloned().unwrap_or_default();
    all.retain(|other, _| other != phrase && there.contains(other));
    if !keys.eq_ignore_ascii_case("none") {
        all.insert(phrase.to_owned(), json!(keys));
    }
    s.set(PHRASES, Value::Object(all));
}
/// Whether the desktop keeps the keys, as KDE and GNOME do on Wayland. Then they can only be changed
/// there, and are only shown here.
pub(crate) fn desktop_keys(s: &App) -> bool {
    if crate::platform::name() != "linux" {
        return false;
    }
    let chosen = s.str("general.linux_hotkey_backend");
    let now = &s.state["linux_hotkeys"];
    match now["desktop_keys"].as_bool() {
        Some(kept) if now["requested"] == chosen => kept,
        _ => chosen != "x11",
    }
}
/// The keys something really has: the desktop's where it keeps them, and otherwise the saved ones.
pub(crate) fn keys_now(s: &App, path: &str) -> String {
    if !desktop_keys(s) {
        return keys_shown(keys_of(s, path));
    }
    if s.state["linux_hotkeys"]["status"] == "needs_setup" {
        return t("win.keys_in_desktop");
    }
    keys_shown(kept_keys(s, path).unwrap_or_default())
}
/// The keys the desktop says something has.
fn kept_keys<'a>(s: &'a App, path: &str) -> Option<&'a str> {
    let kept = &s.state["shortcut_state"];
    match path.strip_prefix(PHRASE) {
        Some(phrase) => kept[smalltalkai::shortcuts::phrase_id(phrase)].as_str(),
        None => {
            let mut all = SHORTCUTS.iter();
            kept[all.find(|shortcut| shortcut.path == path)?.id].as_str()
        }
    }
}
pub(crate) fn shortcut_name(path: &str) -> Option<String> {
    if let Some(phrase) = path.strip_prefix(PHRASE) {
        return Some(phrase.to_owned());
    }
    let mut all = SHORTCUTS.iter();
    all.find(|shortcut| shortcut.path == path)
        .map(|shortcut| t(shortcut.name))
}
/// Quick sentences that have keys.
fn phrases_with_keys(s: &App) -> impl Iterator<Item = String> + '_ {
    let all = s.phrases().into_iter();
    all.map(|phrase| phrase_path(&phrase))
        .filter(|path| !keys_of(s, path).eq_ignore_ascii_case("none"))
}

/// The keys of one shortcut, for next to what it does. `label` is "win.shortcut" where only one
/// thing is there, and otherwise the name of the shortcut.
pub(crate) fn keys_row(s: &App, label: &str, path: &'static str) -> El {
    if !shown(ALL) {
        return nothing();
    }
    let name = shortcut_name(path).unwrap_or_default();
    let keys = keys_now(s, path);
    let change = button(
        s,
        &format!("key:{path}"),
        &format!("{keys}…"),
        "",
        true,
        move |s, tx| change_keys(s, path, tx),
    );
    labeled(&t(label), true, change.label(format!("{name}: {keys}")))
}

pub(crate) fn keys_shown(keys: &str) -> String {
    if keys.eq_ignore_ascii_case("none") || keys.is_empty() || keys == KEPT_BY_DESKTOP {
        return t("win.none");
    }
    keys.replace("CapsLock", "Caps Lock").replace('+', " + ")
}

pub(crate) fn shortcuts_page(s: &App) -> El {
    let mut rows = Vec::new();
    let mut group = None;
    for shortcut @ Shortcut { name, path, .. } in SHORTCUTS {
        let page = shortcut.place().0;
        if group.replace(page) != Some(page) {
            let everywhere = shortcut.area == ALL;
            let heading = if everywhere {
                "win.everywhere"
            } else {
                PAGES[page].name
            };
            rows.push(entry("", vec![t(heading)]));
        }
        rows.push(entry(*path, vec![t(name), keys_now(s, path)]));
    }
    let sentences: Vec<String> = phrases_with_keys(s).collect();
    if !sentences.is_empty() {
        rows.push(entry("", vec![t("win.sentences")]));
    }
    for path in sentences {
        let name = shortcut_name(&path).unwrap_or_default();
        let keys = keys_now(s, &path);
        rows.push(entry(path, vec![name, keys]));
    }
    let chosen = shortcut_name(s.selected("keys"));
    let keys = chosen
        .as_ref()
        .map_or("", |_| keys_of(s, s.selected("keys")))
        .to_owned();
    let some = chosen.is_some();
    let name = chosen.unwrap_or_else(|| t("win.choose_action"));
    let set = !keys.is_empty() && !keys.eq_ignore_ascii_case("none");
    let chosen = if desktop_keys(s) {
        desktop_section(s)
    } else {
        section(
            s,
            "win.chosen_action",
            "",
            [
                bold(name, theme().ink),
                line(
                    if keys.is_empty() {
                        String::new()
                    } else {
                        keys_shown(&keys)
                    },
                    theme().ink,
                )
                .h(18.0),
                bar([
                    button(
                        s,
                        "keys-change",
                        &t("win.change"),
                        "",
                        some,
                        change_shortcut,
                    ),
                    button(s, "keys-remove", &t("win.remove"), "", set, |s, _| {
                        let path = s.selected("keys").to_owned();
                        set_keys(s, &path, "None");
                    }),
                ]),
            ],
        )
    };
    let hold_only = s
        .str("general.show_shortcuts_hotkey")
        .eq_ignore_ascii_case("capslock");
    let how = [
        caption("win.shortcut_system"),
        pick(
            s,
            "general.linux_hotkey_backend",
            "win.shortcut_system",
            &[
                ("portal", "win.portal"),
                ("x11", "win.x11"),
                ("desktop", "win.desktop_commands"),
            ],
            true,
        ),
        caption("win.recording_mode"),
        recording_mode(s),
        caption("win.show_mode"),
        pick(
            s,
            "general.show_shortcuts_mode",
            "win.show_mode",
            &[("hold", "win.hold_show"), ("toggle", "win.press_show")],
            !hold_only,
        ),
        caption("win.caps_tap"),
        pick(
            s,
            "general.capslock_behavior",
            "win.caps_tap",
            &[
                ("preserve_tap", "win.caps_normal"),
                ("always_off", "win.caps_off"),
            ],
            true,
        ),
    ];
    fill(
        s,
        if narrow() { 716.0 } else { 440.0 },
        [
            row()
                .w_full()
                .gap(14.0)
                .items_center()
                .shrink_by(0.0)
                .child(icon("keys", 32.0))
                .child(
                    col()
                        .grow(1.0)
                        .gap(4.0)
                        .child(toggle(s, "general.enabled", "win.use_shortcuts", true))
                        .child(toggle(
                            s,
                            "general.shortcut_reminders",
                            "win.reminders",
                            true,
                        )),
                )
                .child(command(
                    s,
                    "show-keys",
                    "win.show_shortcuts",
                    "",
                    true,
                    "platform-action",
                    "show_shortcuts",
                )),
            if narrow() { col() } else { row() }
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(14.0)
                .items_stretch()
                .child({
                    let list = table(
                        s,
                        "keys",
                        vec![
                            column(t("win.action"), 0.0),
                            column(t("win.shortcut"), 190.0),
                        ],
                        rows,
                        "",
                        change_shortcut,
                    );
                    if narrow() {
                        list
                    } else {
                        list.w(0.0)
                    }
                })
                .child(
                    if narrow() {
                        col().w_full()
                    } else {
                        col().w(270.0)
                    }
                    .shrink_by(0.0)
                    .gap(10.0)
                    .child(chosen)
                    .child(section(s, "win.how", "", how)),
                ),
        ],
    )
}

/// Where the desktop keeps the keys: its own window for them, and reading them again.
fn desktop_section(s: &App) -> El {
    section(
        s,
        "win.desktop_keys",
        "",
        [
            note(t("win.desktop_keys_help")),
            bar([
                button(
                    s,
                    "setup-keys",
                    &t("win.setup_shortcuts"),
                    "",
                    !s.is("setup-keys"),
                    |s, _| open_desktop_keys(s),
                ),
                button(
                    s,
                    "refresh-keys",
                    &t("win.refresh_shortcuts"),
                    "",
                    !s.is("refresh-keys"),
                    |s, _| {
                        let body = json!({ "action": "refresh_shortcuts" });
                        s.act("refresh-keys", "platform-action", body, |s, _, _| {
                            s.refresh()
                        });
                    },
                ),
            ]),
        ],
    )
}
fn open_desktop_keys(s: &mut App) {
    let body = json!({ "action": "configure_shortcuts" });
    s.act("setup-keys", "platform-action", body, |_, _, _| {});
}

pub(crate) fn change_shortcut(s: &mut App, tx: &mut Tx) {
    let path = s.selected("keys").to_owned();
    if !path.is_empty() {
        change_keys(s, &path, tx);
    }
}

/// Asks for the new keys of the shortcut saved at `path`, or has the desktop ask for them.
pub(crate) fn change_keys(s: &mut App, path: &str, tx: &mut Tx) {
    if desktop_keys(s) {
        // The desktop hears about a sentence first when it gets a shortcut, and then asks by itself.
        let new = path.starts_with(PHRASE) && keys_of(s, path).eq_ignore_ascii_case("none");
        if new {
            set_keys(s, path, KEPT_BY_DESKTOP);
        }
        if !new || s.state["linux_hotkeys"]["status"] == "needs_setup" {
            open_desktop_keys(s);
        }
        return;
    }
    let path = path.to_owned();
    let waiting = can_record_keys();
    let typed = keys_of(s, &path).replace(KEPT_BY_DESKTOP, "None");
    s.edit("shortcut").replace_text(&typed);
    s.show(
        Dialog::Shortcut {
            path: path.clone(),
            waiting,
            problem: String::new(),
        },
        tx,
    );
    if waiting {
        listen_for_shortcut(s, path);
    }
}

pub(crate) fn listen_for_shortcut(s: &mut App, path: String) {
    let caps =
        path == "general.show_shortcuts_hotkey" && s.str("general.show_shortcuts_mode") == "hold";
    s.run(
        "hotkey-capture",
        json!({ "allow_caps_lock": caps }),
        move |s, answer, tx| {
            // The dialog may have been closed, or opened for another shortcut.
            if !matches!(&s.dialog, Some(Dialog::Shortcut { path: open, .. }) if *open == path) {
                return;
            }
            let problem = match answer {
                Ok(answer) if answer["cancelled"] == true => return s.close_dialog(tx),
                Ok(answer) => {
                    match (answer["hotkey"].as_str(), answer["unmodified_key"].as_str()) {
                        (Some(keys), _) => match assign_shortcut(s, &path, keys) {
                            Ok(()) => return s.close_dialog(tx),
                            Err(problem) => problem,
                        },
                        (_, Some(key)) => with("ui.shortcut_modifier_required", &[("key", key)]),
                        _ => answer["error"].as_str().unwrap_or_default().to_owned(),
                    }
                }
                Err(error) => error,
            };
            s.dialog = Some(Dialog::Shortcut {
                path,
                waiting: false,
                problem,
            });
        },
    );
}

pub(crate) fn assign_shortcut(s: &mut App, path: &str, keys: &str) -> Result<(), String> {
    let keys = if keys.trim().is_empty() {
        "None"
    } else {
        keys.trim()
    };
    if !keys.eq_ignore_ascii_case("none") {
        let all = SHORTCUTS.iter().map(|other| other.path.to_owned());
        let mut others = all
            .chain(phrases_with_keys(s))
            .filter(|other| other != path);
        let taken = others.find(|other| keys_of(s, other).eq_ignore_ascii_case(keys));
        if let Some(name) = taken.and_then(|other| shortcut_name(&other)) {
            return Err(with("win.shortcut_taken", &[("name", &name)]));
        }
    }
    set_keys(s, path, keys);
    Ok(())
}
