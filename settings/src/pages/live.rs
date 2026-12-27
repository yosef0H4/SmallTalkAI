//! Live talking: turning it on, where its voice goes, and how the user's own words look.
use super::*;
use smalltalkai::subtitles::RECOMMENDED;

const SHOW: &str = "live_talk.show_words";

pub(crate) fn live_page(s: &App) -> El {
    let on = s.subtitles["live_talk"] == "on";
    let model = s.get("live_talk.subtitles.model").as_str();
    let ready = models::is_installed(s, model.unwrap_or(RECOMMENDED));
    let what = if !ready {
        "win.subs_need_model"
    } else if on {
        "win.live_on"
    } else {
        "win.live_help"
    };
    let paths = [
        "reading.live_talk.output_device",
        "reading.live_talk.second_output_device",
    ];
    let there = paths.iter().any(|path| !s.get(path).is_null());
    let [help, first, second] = both_outputs(s, paths);
    let parts = [
        section(
            s,
            "win.live_talk",
            "mic",
            [
                note(t(what)),
                note(t("win.live_nowhere")).hidden(there),
                bar([button(
                    s,
                    "live_talk",
                    &t(if on {
                        "win.subs_stop"
                    } else {
                        "win.subs_start"
                    }),
                    if on { "stop16" } else { "play16" },
                    (ready && there || on) && !s.is("live_talk"),
                    move |s, _| {
                        s.act(
                            "live_talk",
                            "live_talk",
                            json!({"on":!on}),
                            |s, answer, _| {
                                s.subtitles["live_talk"] = answer["state"].clone();
                            },
                        )
                    },
                )]),
                keys_row(s, "win.shortcut", "general.live_talk_hotkey"),
                faint(t("win.live_microphone")),
            ],
        ),
        section(
            s,
            "win.live_sound",
            "speaker",
            [help, first, second, faint(t("win.live_hear_help"))],
        ),
        models::link(s, "hear"),
        models::link(s, "voice"),
        section(
            s,
            "win.live_how",
            "speaker",
            [
                Says::Live.speed(s),
                note(t("win.skip_help")),
                Says::Live.skipped(s).h(74.0),
            ],
        ),
        guide(s),
        section(
            s,
            "win.own_words",
            "subs",
            [
                note(t("win.own_words_help")),
                toggle(s, SHOW, "win.own_words_show", true),
                toggle(
                    s,
                    "live_talk.subtitles.locked",
                    "win.own_words_lock",
                    s.flag(SHOW),
                ),
            ],
        ),
    ];
    // How the words look matters only to those who see them.
    let look = s.flag(SHOW).then(|| subtitles::look_of(s, true));
    flow(s, parts.into_iter().chain(look.into_iter().flatten()))
}
