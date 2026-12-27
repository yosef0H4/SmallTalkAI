//! The groups on the pages: what each one's "Reset" puts back, and what "Find a setting" finds there.
use super::*;

pub(crate) struct Area {
    pub id: &'static str,
    /// The settings in it. Without any, it has no "Reset".
    pub keys: &'static [&'static str],
    /// The names shown there that can be searched for.
    names: &'static [&'static str],
}
const fn area(
    id: &'static str,
    keys: &'static [&'static str],
    names: &'static [&'static str],
) -> Area {
    Area { id, keys, names }
}
/// The key of a group on the page.
pub(crate) fn area_key(id: &str) -> String {
    format!("area:{id}")
}

pub(crate) const AREAS: &[Area] = &[
    area(
        "win.text_and_files",
        &["general.read_on_open", "general.transcript_format"],
        &[
            "win.open_file",
            "win.record",
            "win.read_on_open",
            "win.save_audio",
            "win.save_text",
        ],
    ),
    area(
        "win.shortcuts",
        &["general.enabled", "general.shortcut_reminders"],
        &["win.use_shortcuts", "win.reminders"],
    ),
    area(
        "win.how",
        &[
            "general.recording_mode",
            "general.show_shortcuts_mode",
            "general.capslock_behavior",
            "general.linux_hotkey_backend",
        ],
        &["win.recording_mode", "win.show_mode", "win.caps_tap"],
    ),
    area(
        "win.typing",
        &[
            "android.suggestions",
            "android.autocorrect",
            "android.glide",
            "android.clipboard_history",
            "android.haptics",
        ],
        &[
            "win.typing",
            "win.autocorrect",
            "win.suggestions",
            "win.glide",
            "win.clipboard_history",
            "win.haptics",
        ],
    ),
    area(
        "win.typing_look",
        &[
            "android.typing_language",
            "android.hand",
            "android.key_height",
            "android.hand_width",
            "android.number_row",
        ],
        &[
            "win.typing_look",
            "win.typing_language",
            "win.hand",
            "win.key_height",
            "win.number_row",
        ],
    ),
    area("win.top_bar", &["android.top_bar"], &["win.top_bar"]),
    area(
        "win.voice_only",
        &["android.auto_start", "android.auto_return"],
        &["win.voice_only", "win.auto_start", "win.auto_return"],
    ),
    area(
        "win.more_typing",
        &[
            "android.next_words",
            "android.space_after_word",
            "android.auto_caps",
            "android.double_space",
        ],
        &[
            "win.next_words",
            "win.space_after_word",
            "win.auto_caps",
            "win.double_space",
        ],
    ),
    area(
        "win.more_keys",
        &[
            "android.hold_delay",
            "android.ctrl_key",
            "android.emoji_key",
            "android.arrow_keys",
            "android.tools_row",
            "android.slide_words",
            "android.key_symbols",
            "android.key_popups",
            "android.key_sound",
            "android.eastern_digits",
        ],
        &[
            "win.hold_delay",
            "win.ctrl_key",
            "win.emoji_key",
            "win.arrow_keys",
            "win.tools_row",
            "win.slide_words",
            "win.key_symbols",
            "win.key_popups",
            "win.key_sound",
            "win.eastern_digits",
        ],
    ),
    area(
        "win.typing_learn",
        &["android.learn_words"],
        &["win.learn_words", "win.forget_learned"],
    ),
    area("win.keyboard_languages", &["android.languages"], &[]),
    area(
        "win.floating",
        &["android.float_copies", "android.float_shots"],
        &["win.floating", "win.float_copies", "win.float_shots"],
    ),
    area("win.theme", &["general.ui_theme"], &["win.theme"]),
    area("win.language", &["general.ui_language"], &["win.language"]),
    area(
        "win.starting",
        &["general.start_at_login"],
        &["win.start_at_login"],
    ),
    area(
        "win.vr_start",
        &[
            "vr.enabled",
            "vr.wrist",
            "vr.wrist_ease",
            "vr.wrist_pose",
            "vr.wrist_reach",
            "vr.wrist_place",
            "vr.wrist_turn",
            "vr.float_place",
            "vr.float_turn",
        ],
        &["win.vr_on", "win.vr_wrist"],
    ),
    area(
        "win.vr_keyboard",
        &[
            "vr.typing_language",
            "vr.autocorrect",
            "vr.keyboard_size",
            "vr.keyboard_width",
            "vr.keyboard_transparency",
            "vr.keyboard_bend",
            "vr.keyboard_background",
            "vr.keyboard_place",
            "vr.keyboard_turn",
            "vr.key_sound",
        ],
        &["win.vr_keyboard", "win.vr_background", "win.vr_key_sound"],
    ),
    area("win.vr_bar", &["vr.keyboard_bar"], &["win.vr_bar"]),
    area(
        "win.vr_subtitles",
        &[
            "vr.subtitles",
            "vr.subtitles_size",
            "vr.subtitles_transparency",
            "vr.subtitles_distance",
            "vr.subtitles_height",
        ],
        &["win.vr_subtitles"],
    ),
    area(
        "win.talking",
        &["general.recording_mode"],
        &["win.recording_mode"],
    ),
    area(
        "win.microphone",
        &["audio"],
        &["win.microphone", "win.gain", "win.finish_delay"],
    ),
    area(
        "win.delivery",
        &[
            "output.delivery_mode",
            "output.enabled_delivery_modes",
            "output.preserve_clipboard",
        ],
        &["win.delivery", "win.keep_clipboard"],
    ),
    area(
        "win.typing_speed",
        &["output.paced_typing_enabled", "output.typing_speed_wpm"],
        &["win.typing_speed"],
    ),
    area(
        "win.paste_rules",
        &["output.smart_paste_rules"],
        &["win.paste_rules"],
    ),
    area(
        "win.text",
        &[
            "output.trailing_space",
            "output.remove_punctuation",
            "output.lowercase",
            "output.capitalize_i",
        ],
        &[
            "win.trailing_space",
            "win.no_punctuation",
            "win.lowercase",
            "win.capital_i",
        ],
    ),
    area(
        "win.cleanup",
        &[
            "cleanup.enabled",
            "cleanup.base_url",
            "cleanup.model",
            "cleanup.reasoning_effort",
            "cleanup.prompt",
            "cleanup.timeout_ms",
            "cleanup.max_output_tokens",
        ],
        &[
            "win.cleanup",
            "win.cleanup_on",
            "win.address",
            "win.api_key",
            "win.instructions",
        ],
    ),
    area("win.picture", &["cleanup.screenshot"], &["win.screenshot"]),
    area("win.subtitles", &[], &["win.subtitles"]),
    area("win.subs_lock", &["subtitles.locked"], &["win.subs_lock"]),
    area(
        "win.subs_listen",
        &["subtitles.source", "subtitles.app"],
        &["win.subs_source", "win.subs_app"],
    ),
    area(
        "win.look",
        &[
            "subtitles.text_size",
            "subtitles.lines",
            "subtitles.transparency",
            "subtitles.text_color",
            "subtitles.edge",
            "subtitles.edge_color",
            "subtitles.edge_size",
            "subtitles.box_color",
            "subtitles.box_opacity",
        ],
        &[
            "win.subs_size",
            "win.subs_lines",
            "win.subs_transparency",
            "win.subs_text_color",
            "win.subs_edge",
            "win.subs_outline_color",
            "win.subs_shadow_color",
            "win.subs_edge_size",
            "win.subs_box",
            "win.subs_box_color",
        ],
    ),
    area(
        "win.subs_place",
        &["subtitles.x", "subtitles.y", "subtitles.width"],
        &["win.subs_place", "win.subs_width"],
    ),
    area(
        "win.playback",
        &["reading.playback.output_device", "voice.speed_percent"],
        &["win.output_device", "win.reading_speed"],
    ),
    area(
        "win.how_it_speaks",
        &[
            "reading.privacy.read_private_copies",
            "voice.clean_text",
            "voice.currency_words",
        ],
        &[
            "win.how_it_speaks",
            "win.clean_speech",
            "win.currency",
            "win.private_copies",
        ],
    ),
    area(
        "win.skip_words",
        &["reading.speech.excluded_words"],
        &["win.skip_words"],
    ),
    area(
        "win.selected_text",
        &["reading.selection_copy", "reading.selection_copy_overrides"],
        &[
            "win.selected_text",
            "win.copy_shortcut",
            "win.allow_clipboard",
            "win.clipboard_notice",
            "win.other_apps",
        ],
    ),
    area(
        "win.say",
        &[
            "reading.say.keep_open",
            "reading.say.spelling",
            "reading.say.suggest_words",
        ],
        &[
            "win.say",
            "win.say_keep_open",
            "win.say_spelling",
            "win.say_suggest",
        ],
    ),
    area(
        "win.say_sound",
        &[
            "reading.say.output_device",
            "reading.say.second_output_device",
            "reading.say.lead_ms",
        ],
        &[
            "win.say_sound",
            "win.first_output",
            "win.second_output",
            "win.say_lead",
        ],
    ),
    area(
        "win.sentences",
        &["reading.say.phrases", "reading.shortcuts.phrases"],
        &["win.sentences", "win.sentences_make"],
    ),
    area(
        "win.say_how",
        &[
            "reading.say.speed_percent",
            "reading.say.finish_first",
            "reading.say.clean_text",
            "reading.say.currency_words",
            "reading.say.excluded_words",
        ],
        &["win.say_how", "win.say_speed", "win.say_finish"],
    ),
    area(
        "win.say_ways",
        &[],
        &["win.say_tile", "win.say_widget", "win.say_icon_on"],
    ),
    area("win.say_guide", &[], &["win.say_guide"]),
    area("win.live_talk", &[], &["win.live_talk"]),
    area(
        "win.live_sound",
        &[
            "reading.live_talk.output_device",
            "reading.live_talk.second_output_device",
        ],
        &["win.live_sound", "win.first_output", "win.second_output"],
    ),
    area(
        "win.live_how",
        &[
            "reading.live_talk.speed_percent",
            "reading.live_talk.excluded_words",
        ],
        &["win.live_how"],
    ),
    area(
        "win.own_words",
        &["live_talk.show_words", "live_talk.subtitles.locked"],
        &[
            "win.own_words",
            "win.own_words_show",
            "win.own_look",
            "win.own_place",
        ],
    ),
    area(
        "win.own_look",
        &[
            "live_talk.subtitles.text_size",
            "live_talk.subtitles.lines",
            "live_talk.subtitles.transparency",
            "live_talk.subtitles.text_color",
            "live_talk.subtitles.edge",
            "live_talk.subtitles.edge_color",
            "live_talk.subtitles.edge_size",
            "live_talk.subtitles.box_color",
            "live_talk.subtitles.box_opacity",
        ],
        &[],
    ),
    area(
        "win.own_place",
        &[
            "live_talk.subtitles.x",
            "live_talk.subtitles.y",
            "live_talk.subtitles.width",
        ],
        &[],
    ),
    area(
        "win.from_screen",
        &[],
        &["win.copy_screen", "win.read_screen"],
    ),
    area("win.from_file", &[], &["win.from_file"]),
    area("win.along", &[], &["win.along"]),
    area(
        "win.turning",
        &[
            "reading.read_along.action",
            "reading.read_along.sequence",
            "reading.read_along.advance_key",
            "reading.read_along.background_advance",
            "reading.read_along.prefetch",
        ],
        &["win.turn_with", "win.background", "win.prefetch"],
    ),
    area(
        "win.timing",
        &[
            "reading.read_along.delay_ms",
            "reading.read_along.retry_count",
        ],
        &["win.wait_after", "win.retries"],
    ),
    area(
        "win.voice_to_text",
        models::VOICE_TO_TEXT,
        &[
            "win.dictation_model",
            "win.fallback_language",
            "win.subs_model",
            "win.live_model",
            "win.cuda_get",
        ],
    ),
    area(
        "win.text_to_voice",
        models::TEXT_TO_VOICE,
        &[
            "win.voices",
            "win.say_voice",
            "win.live_voice",
            "win.cuda_get",
        ],
    ),
    area(
        "win.screen_to_text",
        models::OCR_KEYS,
        &["win.image_model", "win.cuda_get"],
    ),
    area(
        "win.stuck",
        &["speech.watchdog"],
        &["win.watchdog", "win.patience"],
    ),
    area(
        "win.idle",
        &[
            "speech.idle_worker_timeout_secs",
            "reading.playback.keep_warm_seconds",
            "reading.ocr.idle_timeout_secs",
        ],
        &["win.idle", "win.unload_all"],
    ),
    area(
        "win.long",
        &["speech.processing_mode", "reading.speech.processing_mode"],
        &["win.long"],
    ),
    area("win.api", &["reading.server"], &["win.server", "win.token"]),
    area(
        "win.log",
        &["diagnostics"],
        &["win.log_detail", "win.log_transcripts"],
    ),
    area("win.trouble", &[], &["win.trouble"]),
    area("win.file", &[], &["win.file", "win.factory_reset"]),
];

/// The settings of one tab.
fn keys_of_tab(page: usize, tab: usize) -> impl Iterator<Item = &'static str> {
    let ids = PAGES[page].tabs[tab].2.iter();
    ids.filter_map(|id| AREAS.iter().find(|area| area.id == *id))
        .flat_map(|area| area.keys.iter().copied())
}
/// What "Reset this page" puts back.
pub fn reset_keys(page: usize, tab: usize) -> Vec<&'static str> {
    let keys = keys_of_tab(page, tab);
    keys.chain(shortcut_paths(PAGES[page].tabs[tab].0))
        .collect()
}

/// Something that "Find a setting" found.
#[derive(Clone, PartialEq)]
pub struct Found {
    pub page: usize,
    pub tab: usize,
    /// The group on that page.
    pub area: &'static str,
    pub name: String,
}
pub fn search(query: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut look = |page: usize, tab: usize, area: &'static str, id: &str| {
        let place = format!("{} {}", t(PAGES[page].name), t(PAGES[page].tabs[tab].0));
        let result = Found {
            page,
            tab,
            area,
            name: t(id),
        };
        if [id, area, PAGES[page].tabs[tab].0].into_iter().all(shown)
            && matches(query, &format!("{} {} {place}", t(id), words::english(id)))
            && !found.contains(&result)
        {
            found.push(result);
        }
    };
    for (page, one) in PAGES.iter().enumerate() {
        for (tab, (_, _, ids)) in one.tabs.iter().enumerate() {
            for area in ids
                .iter()
                .filter_map(|id| AREAS.iter().find(|area| area.id == *id))
            {
                area.names
                    .iter()
                    .for_each(|id| look(page, tab, area.id, id));
            }
        }
    }
    // Shortcuts are found where they belong.
    for shortcut in SHORTCUTS.iter().filter(|_| shown("win.shortcuts")) {
        let (page, tab) = shortcut.place();
        let area = if shortcut.group.is_empty() {
            shortcut.area
        } else {
            shortcut.group
        };
        look(page, tab, area, shortcut.name);
    }
    found
}
