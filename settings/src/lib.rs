//! The SmallTalkAI Settings window.
pub mod arrivals;
pub mod key_icons;
pub mod kit;
#[cfg(not(target_os = "android"))]
mod media;
mod models;
mod pages;
mod platform;
#[cfg(not(target_os = "android"))]
mod say;
#[cfg(not(target_os = "android"))]
mod spelling;
mod state;
pub mod still;
mod subtitles;
#[cfg(test)]
mod sweep;
mod vr;
mod window;
#[cfg(all(windows, feature = "look"))]
mod window_check;
#[cfg(not(target_os = "android"))]
mod word_list;
mod words;

use kit::*;
use platform::{phone, shown};
use rune::{AppSpec, CloseResponse, CpuFirst, Cx, El, Key, KeyEvent, Shape, Titlebar, Tx};
use serde_json::json;
use state::{Act, App, Dialog};
use still::{col, el, row};
use words::t;

const APP_ID: &str = "ai.smalltalk.settings";
const TAB: f32 = 25.0;
const SIZE: (f32, f32) = (900.0, 640.0);

/// Opens the window, and returns when it is closed.
pub fn start() {
    let mut state_file = None;
    let mut token = None;
    let mut say = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            // The installer asks every program for this once, so it starts faster the first time.
            Some("--help") => {
                println!(
                    "smalltalkai-settings [--say] [--state-file FILE] [--service-token TOKEN]"
                );
                return;
            }
            // The typing box instead of Settings.
            Some("--say") => say = true,
            Some("--state-file") => state_file = args.next().map(Into::into),
            Some("--service-token") => {
                token = args.next().and_then(|value| value.into_string().ok())
            }
            // Rune reads its own options, such as --snap.
            _ => {}
        }
    }
    #[cfg(not(target_os = "android"))]
    if say {
        return say::start(state_file, token);
    }
    #[cfg(target_os = "android")]
    let _ = say;
    // A build for taking pictures can run beside the installed app.
    let first = cfg!(feature = "look") || platform::headless() || rune::single_instance(APP_ID);
    if !first {
        return;
    }
    app(move || App::new(state_file, token)).run();
}
fn app(init: impl FnOnce() -> App + 'static) -> rune::App<App> {
    let fonts = interface_fonts();
    let family = if fonts.is_empty() { "" } else { "Tahoma" };
    let spec = AppSpec {
        min_size: Some(SIZE),
        fonts: Vec::leak(fonts),
        families: (family, family),
        scenes: SCENES,
        setup: Some(App::start),
        poll: Some(|s, _, tx| s.poll(tx)),
        on_key: Some(on_key),
        ..AppSpec::without_init("SmallTalkAI", SIZE, view)
    };
    rune::App::new_with(spec, init)
        // The CPU keeps memory low on a computer. A phone has several times as many pixels to
        // move under a finger, so there the GPU draws.
        .cpu_first(if cfg!(target_os = "android") {
            CpuFirst::Auto
        } else {
            CpuFirst::Only
        })
        .on_window(window::set_main)
        .titlebar(Titlebar::new(TITLE).controls(false).own_frame(true))
        .app_id(APP_ID)
        .on_close_request(|s, _| {
            s.leave();
            CloseResponse::Close
        })
        .on_focus(|s, focused, _| {
            if focused {
                s.refresh();
            }
        })
}

/// Windows has the font this design was drawn for. Elsewhere the system's own font is used.
pub fn interface_fonts() -> Vec<&'static [u8]> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let folder = std::env::var_os("SystemRoot")
        .map_or_else(|| "C:/Windows".into(), std::path::PathBuf::from)
        .join("Fonts");
    ["tahoma.ttf", "tahomabd.ttf"]
        .iter()
        .filter_map(|file| std::fs::read(folder.join(file)).ok())
        .map(|font| &*font.leak())
        .collect()
}

fn on_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    match &event.key {
        Key::Escape if s.open.is_some() => s.open = None,
        Key::Escape if s.dialog.is_some() => s.close_dialog(tx),
        Key::Command('f') if s.dialog.is_none() || window::separate() => tx.focus("find", true),
        Key::Tab if event.mods.ctrl && s.dialog.is_none() => {
            let count = pages::PAGES[s.page].tabs.len();
            let step = if event.mods.shift { count - 1 } else { 1 };
            let mut tab = (s.tabs[s.page] + step) % count;
            while !shown(pages::PAGES[s.page].tabs[tab].0) {
                tab = (tab + step) % count;
            }
            s.go(s.page, Some(tab));
        }
        _ => return false,
    }
    true
}

/// A larger window shows everything larger, in steps that keep the drawings sharp.
fn zoom((width, height): (f32, f32)) -> f32 {
    let room = (width / SIZE.0).min(height / SIZE.1);
    ((room * 4.0).floor() / 4.0).clamp(1.0, 3.0)
}
/// Sets the colours, and how wide an open list is.
fn prepare(s: &App, cx: &mut Cx<App>) {
    set_theme(match s.str("general.ui_theme") {
        "dark" => DARK,
        "oled" => OLED,
        "light" => LIGHT,
        _ if cx.system_dark() => DARK,
        _ => LIGHT,
    });
    if let Some([width, _]) = s.open.as_deref().and_then(|id| cx.layout_size(id)) {
        s.popup_width.set(width);
    }
    let open = s.open.as_deref();
    s.popup_at
        .set(open.and_then(|id| cx.window_layout_with(id, |at| at)));
}
fn view(s: &App, cx: &mut Cx<App>) -> El {
    if !phone() {
        // The size is given as it looks with the zoom that is set now.
        let ((w, h), before) = (cx.window_size(), s.zoom.get());
        s.zoom.set(zoom((w * before, h * before)));
        cx.zoom(s.zoom.get());
    }
    prepare(s, cx);
    let th = theme();
    let (w, h) = cx.window_size();
    set_narrow(w < 640.0);
    set_room(h);
    // Same pages, arranged for where fingers reach: at the side of a window, at the bottom of a
    // phone. Phones also draw under the status bar, and the keyboard covers the lower part.
    let [top, right, bottom, left] = cx.safe_area();
    let typing = cx.keyboard_inset();
    let bottom = bottom.max(typing);
    let navigation = narrow() && typing <= 0.0;
    let body = if narrow() {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(finder(s))
            .child(problem(s))
            .child(if s.typed("find").trim().is_empty() {
                sheet(s)
            } else {
                results(s)
            })
    } else {
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(8.0)
            .pt(6.0)
            .gap(8.0)
            .child(sidebar(s))
            .child(sheet(s))
    };
    let mut window = col()
        .size(w, h)
        .dir(direction())
        .child(if phone() {
            el().absolute(0.0, 0.0).size(w, h).fill(th.face)
        } else {
            bevel(Edge::Raised, th.face)
        })
        .child(
            el().w_full()
                .h(top)
                .shrink_by(0.0)
                .fill(if phone() { th.blue } else { th.face }),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pl(left)
                .pr(right)
                .pb(if navigation { 0.0 } else { bottom })
                .child(title(s))
                .child(body)
                .children(navigation.then(|| reach(s).pb(6.0 + bottom)))
                .children((!narrow()).then(|| footer(s))),
        );
    if let Some(dialog) = (!window::separate()).then(|| pages::dialog(s)).flatten() {
        window = window.child(
            if narrow() {
                col().justify_end().items_center()
            } else {
                row().center()
            }
            .absolute(0.0, 0.0)
            .size(w, h)
            .pt(top)
            .pb(bottom)
            .child(dialog.modal_tx(false, |s: &mut App, tx: &mut Tx| s.close_dialog(tx))),
        );
    }
    window.children(take_popup()).instant_changes()
}

fn title(s: &App) -> El {
    // A narrow window has no footer, and no room for both.
    let status = narrow() && !s.status.1 && !s.status.0.is_empty();
    let name = if status { &s.status.0 } else { "SmallTalkAI" };
    title_bar(s, name, !phone(), |s, _| s.leave())
}

/// One page of the window: its picture and name.
fn destination(s: &App, i: usize) -> El {
    let th = theme();
    let page = &pages::PAGES[i];
    let on = s.page == i;
    let name = t(page.name);
    let mut label = row()
        .h(if narrow() { 30.0 } else { 18.0 })
        .max_w_full()
        .px(if narrow() { 1.0 } else { 7.0 })
        .center()
        .child({
            let color = if on { WHITE } else { th.ink };
            // Six names share the width of a phone, so the longer ones take two lines.
            if narrow() {
                note(name.clone())
                    .color(color)
                    .align(rune::Align::Center)
                    .font(small_font())
            } else {
                line(name.clone(), color)
            }
        });
    if on {
        label = label.fill(th.blue).child(outline(WHITE));
    }
    col()
        .key(format!("page:{i}"))
        .center()
        .gap(if narrow() { 3.0 } else { 6.0 })
        .child(icon(
            &if on {
                format!("{}-s", page.art)
            } else {
                page.art.to_owned()
            },
            32.0,
        ))
        .child(label)
        .role("tab")
        .label(name)
        .a11y_selected(on)
        .focusable(true)
        .focus_ring(1.0, -4.0, th.off)
        .on_press(move |s: &mut App| s.go(i, None))
}
/// The top of a phone: search, and the button that resets the page.
fn finder(s: &App) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .px(8.0)
        .pt(6.0)
        .pb(2.0)
        .gap(6.0)
        .items_center()
        .child(live_field(s, "find", &t("win.find"), |_, _, _| {}))
        .child(if s.typed("find").is_empty() {
            reset(s)
        } else {
            button(s, "find-clear", &t("win.clear"), "", true, |s, _| {
                s.edit("find").replace_text("")
            })
        })
}
/// The bottom of a phone, for moving around: the parts of this page, then all pages. Darker than
/// the page, so it does not look like more of it.
fn reach(s: &App) -> El {
    let th = theme();
    let page = s.page;
    let many = pages::PAGES[page]
        .tabs
        .iter()
        .filter(|tab| shown(tab.0))
        .count()
        > 3;
    let parts: Vec<El> = pages::PAGES[page]
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| shown(tab.0))
        .map(|(i, tab)| {
            let on = s.tabs[page] == i;
            let name = t(tab.0);
            row()
                .key(format!("tab:{page}:{i}"))
                .h(40.0)
                .grow(1.0)
                .min_w(0.0)
                .px(if many { 1.0 } else { 4.0 })
                .center()
                .child(if on {
                    bevel(Edge::Pressed, th.blue)
                } else {
                    bevel(Edge::Raised, th.face)
                })
                .child({
                    let words = note(name.clone())
                        .color(if on { WHITE } else { th.ink })
                        .align(rune::Align::Center);
                    if many {
                        words.font(small_font())
                    } else {
                        words
                    }
                })
                .role("tab")
                .label(name)
                .a11y_selected(on)
                .focusable(true)
                .focus_ring(1.0, -4.0, th.off)
                .on_press(move |s: &mut App| s.go(page, Some(i)))
        })
        .collect();
    let pages = (0..pages::PAGES.len()).map(|i| {
        destination(s, i)
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .h(72.0)
    });
    col()
        .w_full()
        .shrink_by(0.0)
        .px(4.0)
        .pt(8.0)
        .gap(4.0)
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .shape_with(move |[w, h], _| {
                    Shape::new()
                        .rect([0.0, 0.0, w, h], th.bar)
                        .rect([0.0, 0.0, w, 1.0], th.dk)
                }),
        )
        .children((parts.len() > 1).then(|| row().w_full().gap(3.0).children(parts)))
        .child(row().w_full().children(pages))
}
/// What went wrong, in full: a phone has no pointer to show the rest of a cut line.
fn problem(s: &App) -> El {
    let words = match &s.broken {
        Some(why) => format!("{}\n{why}", t("notice.settingsMistake")),
        None if s.status.1 => s.status.0.clone(),
        None => return el().hidden(true),
    };
    row()
        .w_full()
        .shrink_by(0.0)
        .padding(8.0)
        .gap(8.0)
        .child(bevel(Edge::Thin, theme().face))
        .child(icon("info", 16.0))
        .child(note(words).grow(1.0).w(0.0))
        .role("alert")
}
fn results(s: &App) -> El {
    let list = found(s);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(2.0)
        .child(bevel(Edge::Sunken, theme().field))
        .child(scroller(s, "results", list))
}
/// The settings that match what is typed in "Find a setting".
fn found(s: &App) -> El {
    let th = theme();
    let found = pages::search(&s.typed("find"));
    let mut list = col().w_full();
    if found.is_empty() {
        list = list.child(row().padding(8.0).child(faint(t("module.no_results"))));
    }
    for (
        n,
        pages::Found {
            page,
            tab,
            area,
            name,
        },
    ) in found.into_iter().enumerate()
    {
        list = list.child(
            col()
                .key(format!("found:{n}"))
                .w_full()
                .px(7.0)
                .py(tall(4.0) / 2.0)
                .child(note(name.clone()))
                .child(faint(t(pages::PAGES[page].tabs[tab].0)))
                .role("button")
                .label(name)
                .focusable(true)
                .focus_ring(1.0, -1.0, th.off)
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.go(page, Some(tab));
                    tx.scroll_into_view(pages::area_key(area));
                    // It may be one of those that are folded away.
                    s.select("more", "open");
                    if narrow() {
                        s.edit("find").replace_text("");
                    }
                }),
        );
    }
    list
}
fn sidebar(s: &App) -> El {
    let th = theme();
    let query = s.typed("find");
    let mut list = col().w_full();
    if query.trim().is_empty() {
        for i in 0..pages::PAGES.len() {
            list = list.child(destination(s, i).w_full().h(86.0));
        }
    } else {
        list = found(s);
    }
    col()
        .w(130.0)
        .shrink_by(0.0)
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .child(live_field(s, "find", &t("win.find"), |_, _, _| {})),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(2.0)
                .child(bevel(Edge::Sunken, th.field))
                .child(scroller(s, "pages", list)),
        )
}
fn outline(color: rune::Color) -> El {
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .shape_with(move |[w, h], _| dots(Shape::new(), [0.0, 0.0, w, h], color))
}

fn sheet(s: &App) -> El {
    let th = theme();
    let page = s.page;
    let tab = s.tabs[page];
    let content = (pages::PAGES[page].tabs[tab].1)(s);
    let body = col()
        .key(format!("sheet:{page}:{tab}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0);
    // On a phone the page has the whole width, and `reach` has the tabs.
    if narrow() {
        return body.padding(8.0).child(content);
    }
    let mut tabs = row().pl(2.0).items_start();
    for (i, (name, ..)) in pages::PAGES[page]
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| shown(tab.0))
    {
        let on = s.tabs[page] == i;
        let name = t(name);
        // The chosen tab is a little larger and covers the line between it and the sheet.
        let shape = el()
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .shape_with(move |[w, h], _| {
                Shape::new()
                    .rect([1.0, 1.0, w - 2.0, h - 1.0], th.face)
                    .rect([2.0, 0.0, w - 4.0, 1.0], th.hi)
                    .rect([1.0, 1.0, 1.0, 1.0], th.hi)
                    .rect([0.0, 2.0, 1.0, h - 2.0], th.hi)
                    .rect([1.0, 2.0, 1.0, h - 2.0], th.lt)
                    .rect([w - 1.0, 2.0, 1.0, h - if on { 3.0 } else { 2.0 }], th.dk)
                    .rect([w - 2.0, 1.0, 1.0, 1.0], th.dk)
                    .rect([w - 2.0, 2.0, 1.0, h - 2.0], th.sh)
            });
        let tab = row()
            .key(format!("tab:{page}:{i}"))
            .center()
            .child(shape)
            .child(line(name.clone(), th.ink))
            .role("tab")
            .label(name)
            .a11y_selected(on)
            .focusable(true)
            .focus_ring(1.0, -4.0, th.off)
            .on_press(move |s: &mut App| s.go(page, Some(i)));
        let tab = if on {
            tab.h(TAB + 2.0).px(15.0).ml(-2.0).pb(2.0)
        } else {
            tab.h(TAB - 2.0).mt(2.0).px(13.0)
        };
        tabs = tabs.child(tab);
    }
    let body = body
        .padding(14.0)
        .child(bevel(Edge::Raised, th.face))
        .child(content);
    col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .pt(TAB)
        .child(body)
        .child(tabs.absolute(0.0, 0.0))
}

fn reset(s: &App) -> El {
    let keys = pages::reset_keys(s.page, s.tabs[s.page]);
    button(
        s,
        "reset",
        &t("win.reset_page"),
        "",
        s.broken.is_none() && s.changed(&keys),
        move |s, _| s.reset(&keys),
    )
}
fn footer(s: &App) -> El {
    let th = theme();
    let (words, bad) = match &s.broken {
        Some(_) => (t("notice.settingsMistake"), true),
        None if s.status.0.is_empty() => (t(pages::PAGES[s.page].hint), false),
        None => s.status.clone(),
    };
    let mut pane = row()
        .h(26.0)
        .grow(1.0)
        .min_w(0.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .child(bevel(Edge::Thin, th.face));
    if bad {
        pane = pane
            .child(icon("info", 16.0))
            .help(s.broken.clone().unwrap_or_else(|| words.clone()));
    }
    pane = pane.child(line(words, th.ink).grow(1.0)).role("status");
    row()
        .w_full()
        .h(44.0)
        .px(8.0)
        .gap(6.0)
        .shrink_by(0.0)
        .items_center()
        .child(pane)
        .children(shown("win.settings_file").then(|| {
            button(s, "file", &t("win.settings_file"), "", true, |s, _| {
                s.act(
                    "file",
                    "platform-action",
                    json!({"action":"open_config"}),
                    |_, _, _| {},
                )
            })
        }))
        .child(reset(s))
        .children(shown("win.exit").then(|| {
            button(s, "exit", &t("win.exit"), "", true, |s, tx| {
                let dialog = Dialog::Confirm {
                    title: t("win.exit_title"),
                    body: t("settings.exit_warning"),
                    yes: t("win.exit"),
                    act: Act::Exit,
                };
                s.show(dialog, tx)
            })
        }))
}

macro_rules! scenes {
    ($($name:literal $page:literal $tab:literal)*) => { &[
        $(($name, |s: &mut App| { s.dialog = None; s.page = $page; s.tabs[$page] = $tab; }),)*
        ("models", |s: &mut App| models::show(s, "stt")),
        ("subtitles-model", |s: &mut App| models::show(s, "subs")),
        ("voices", |s: &mut App| models::show(s, "tts")),
        ("say-voice", |s: &mut App| models::show(s, "say")),
        ("live-model", |s: &mut App| models::show(s, "hear")),
        ("live-voice", |s: &mut App| models::show(s, "voice")),
        ("own-say-voice", |s: &mut App| { models::show(s, "say"); let usual = s.get("reading.speech.selection").clone(); s.config["reading"]["say"]["selection"] = usual; }),
        ("transcript", |s: &mut App| { s.dialog = None; s.page = 0; s.tabs[0] = 0; pages::sample_transcript(s); }),
        ("images", |s: &mut App| models::show(s, "ocr")),
        ("remove-model", |s: &mut App| { models::show(s, "tts"); s.select("models:tts", "Supertonic 3"); s.dialog = Some(Dialog::Confirm { title: words::t("win.remove_model"), body: words::with("win.remove_model_help", &[("name", "Kokoro")]), yes: words::t("win.remove"), act: Act::Exit }); }),
        ("used-voice", |s: &mut App| { models::show(s, "tts"); models::sample(s); s.select("models:tts", "Supertonic 3"); }),
        ("failed", |s: &mut App| { models::show(s, "tts"); s.fail(words::t("download.changed")); }),
        ("choose-say-voice", |s: &mut App| { models::show(s, "say"); models::sample(s); models::assign(s, "say", None); }),
        ("making", |s: &mut App| { s.page = 2; s.tabs[2] = 1; s.sentences = json!({"phrases":[{"text":s.phrases()[0],"ready":true}],"making":{"done":1,"total":6,"problem":null}}); s.select("sentences", "1"); }),
        ("sentence", |s: &mut App| { s.page = 2; s.tabs[2] = 1; s.edit("sentence").replace_text("Yes."); s.dialog = Some(Dialog::Sentence { at: Some(1) }); }),
        ("own-words", |s: &mut App| { s.dialog = None; s.page = 2; s.tabs[2] = 2; s.set("live_talk.show_words", json!(true)); }),
        ("welcome", |s: &mut App| s.dialog = Some(Dialog::Welcome)),
        ("assign", |s: &mut App| { s.dialog = None; models::show(s, "stt"); models::assign(s, "stt", Some("en".into())); }),
        ("assign-voice", |s: &mut App| { s.dialog = None; models::show(s, "tts"); models::assign(s, "tts", None); }),
        ("in-use", |s: &mut App| { models::show(s, "stt"); models::sample(s); s.select("models:stt", "Cohere Transcribe 2.0 Nano"); }),
        ("downloading", |s: &mut App| { models::show(s, "stt"); models::sample(s); s.select("models:stt", "Whisper Tiny"); }),
        ("own-model", |s: &mut App| { s.dialog = None; models::show(s, "stt"); models::sample(s); s.select("models:stt", "my-model"); }),
        ("choose-own-voice", |s: &mut App| { models::show(s, "tts"); models::sample(s); models::assign(s, "tts", None); s.draft["model"] = json!("voices/my-voice"); s.draft["voice"] = json!(null); }),
        ("choose-dictation", |s: &mut App| { models::show(s, "stt"); models::sample(s); models::assign(s, "stt", Some("en".into())); }),
        ("choose-voice", |s: &mut App| { models::show(s, "tts"); models::sample(s); models::assign(s, "tts", None); }),
        ("choose-online", |s: &mut App| { models::show(s, "tts"); models::sample(s); models::assign(s, "tts", None); s.draft["online"] = json!(true); }),
        ("cuda", |s: &mut App| { models::show(s, "tts"); s.dialog = Some(Dialog::Confirm { title: "CUDA".into(), body: words::with("win.cuda_help", &[("size", "3.3 GB")]), yes: words::t("win.download"), act: Act::GetCuda }); }),
        ("shortcut", |s: &mut App| { s.tabs[0] = 1; s.dialog = Some(Dialog::Shortcut { path: "general.record_hotkey".into(), waiting: true, problem: String::new() }); }),
        ("cycle", |s: &mut App| { s.page = 1; s.dialog = Some(Dialog::Cycle); }),
        ("add-app", |s: &mut App| { s.page = 1; s.dialog = Some(Dialog::AddApp); }),
        ("page-keys", |s: &mut App| { s.page = 3; s.dialog = Some(Dialog::PageKeys { events: Vec::new() }); }),
        ("combo", |s: &mut App| { s.dialog = None; s.page = 1; s.tabs[1] = 0; s.open = Some("output.delivery_mode".into()); }),
        ("list-top", |s: &mut App| { s.dialog = None; s.page = 1; s.tabs[1] = 1; s.open = Some("subtitles.source".into()); }),
        ("keyboard-more", |s: &mut App| { s.dialog = None; s.page = 0; s.tabs[0] = 2; s.select("more", "open"); s.select("top-bar", "emoji"); }),
        ("search", |s: &mut App| { s.dialog = None; s.edit("find").replace_text("key"); }),
        ("reset-all", |s: &mut App| { s.dialog = Some(Dialog::Confirm { title: words::t("win.factory_reset"), body: words::t("system.factory_reset_confirm"), yes: words::t("win.factory_reset_yes"), act: Act::FactoryReset }); }),
    ] };
}
static SCENES: &[(&str, fn(&mut App))] = scenes![
    "text" 0 0 "shortcuts" 0 1 "keyboard" 0 2 "floating" 0 3 "look" 0 4 "vr" 0 5
    "dictation" 1 0 "subtitles" 1 1
    "read" 2 0 "talk" 2 1 "live-talk" 2 2
    "screen" 3 0
    "system" 5 0
];
