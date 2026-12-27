//! Looks at every page and dialog as a person would, on every platform, in both languages and at
//! several sizes, and presses everything on them. Nothing here touches this computer: operations
//! that change something are answered here instead of being done.
use crate::platform::LOOK_AS;
use crate::state::App;
use rune::{ElementInfo, Env, Runtime};
use serde_json::{json, Value};
use smalltalkai::config::AppConfig;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Once;

thread_local! {
    /// What the window asked for, since the last look.
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether everything that is asked goes wrong.
    static REFUSES: Cell<bool> = const { Cell::new(false) };
}
const REFUSED: &str = "a test refused this";
/// Only reads these for real, from an empty profile.
const READS: &[&str] = &["state", "modules", "assets"];
pub fn answer(operation: &str, body: &Value) -> Option<anyhow::Result<Value>> {
    if READS.contains(&operation) {
        return None;
    }
    ASKED.with(|asked| asked.borrow_mut().push(format!("{operation} {body}")));
    Some(if REFUSES.get() {
        Err(anyhow::anyhow!("{REFUSED}"))
    } else {
        Ok(json!({}))
    })
}

fn private_profile() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let folder = std::env::temp_dir().join(format!("smalltalkai-sweep-{}", std::process::id()));
        std::env::set_var("SMALLTALKAI_CONFIG", folder.join("config.json"));
        std::env::set_var("SMALLTALKAI_RUNTIME_ROOT", folder.join("runtime"));
        std::env::set_var("SMALLTALKAI_READER_DATA", folder.join("reader"));
        for name in ["LOCALAPPDATA", "APPDATA", "XDG_DATA_HOME"] {
            std::env::set_var(name, folder.join("data"));
        }
    });
}
fn open(platform: &'static str, size: (f32, f32), language: &str, theme: &str) -> Runtime<App> {
    private_profile();
    LOOK_AS.with(|name| name.set(Some(platform)));
    let mut rt = crate::app(|| App::new(None, None)).headless_runtime(size, Env::new(false, 1.0));
    let (language, theme) = (json!(language), json!(theme));
    rt.update(move |s, _| {
        s.dialog = None;
        s.set("general.ui_language", language);
        s.set("general.ui_theme", theme);
    });
    settle(&mut rt);
    rt
}
fn settle(rt: &mut Runtime<App>) {
    for _ in 0..3 {
        rt.frame(0.1);
    }
}
fn go(rt: &mut Runtime<App>, scene: fn(&mut App)) {
    rt.update(move |s, _| {
        s.dialog = None;
        s.open = None;
        s.edit("find").replace_text("");
        scene(s);
    });
    settle(rt);
}

fn what(element: &ElementInfo) -> String {
    let name = element.key.clone().or(element.accessible_name.clone());
    let text = element.text.clone().unwrap_or_default();
    let [x, y, w, h] = element.rect.map(|n| n.round() as i32);
    format!(
        "{} {:?} {text:?} at {x},{y} {w}x{h}",
        element.role,
        name.unwrap_or_default()
    )
}
fn inside(all: &[ElementInfo], mut child: usize, parent: usize) -> bool {
    while let Some(next) = all[child].parent {
        if next == parent {
            return true;
        }
        child = next;
    }
    false
}
fn scrolls(all: &[ElementInfo], mut at: usize) -> bool {
    loop {
        if all[at].scroll_axes != [false; 2] {
            return true;
        }
        let Some(next) = all[at].parent else {
            return false;
        };
        at = next;
    }
}
fn area([_, _, w, h]: [f32; 4]) -> f32 {
    w.max(0.0) * h.max(0.0)
}
fn both(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    let (r, d) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    [x, y, r - x, d - y]
}

/// What looks wrong, in words.
fn problems(rt: &Runtime<App>, (w, h): (f32, f32)) -> Vec<String> {
    let all = rt.elements();
    let mut found = Vec::new();
    for (i, one) in all.iter().enumerate() {
        // Hidden parts have no size. The small picture of a screen is not for reading.
        let gone = one.rect[2..] == [0.0; 2];
        let picture = all
            .iter()
            .position(|one| one.key.as_deref() == Some("subtitles-picture"));
        let drawn = picture.is_some_and(|picture| inside(&all, i, picture));
        if one.exiting || one.opacity < 0.05 || gone || drawn {
            continue;
        }
        let text = one.text.as_deref().unwrap_or_default();
        // A text box scrolls sideways.
        let typed = one.role == "textbox";
        if typed {
        } else if one.text_cut {
            let needs = one.text_size.unwrap_or_default()[0].round();
            found.push(format!("cut text: {} needs {needs}", what(one)));
        } else if let (Some([tw, _]), false, false) = (one.text_size, text.is_empty(), one.wrap) {
            if tw > one.rect[2] + 1.5 {
                found.push(format!("text wider than its place: {}", what(one)));
            }
        }
        let id = !text.is_empty()
            && text.contains('.')
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_')
            && !text.ends_with('.');
        if id {
            found.push(format!("a name instead of words: {}", what(one)));
        }
        let shows = area(one.visible);
        if (one.focusable || !text.is_empty()) && !scrolls(&all, i) && area(one.rect) > 0.0 {
            if shows < area(one.rect) * 0.95 {
                found.push(format!("partly hidden: {}", what(one)));
            }
            let [x, y, ew, eh] = one.rect;
            if x < -1.0 || y < -1.0 || x + ew > w + 1.0 || y + eh > h + 1.0 {
                found.push(format!("outside the window: {}", what(one)));
            }
        }
        if one.focusable && shows > 0.0 {
            for (j, other) in all.iter().enumerate().skip(i + 1) {
                if other.focusable
                    && !other.exiting
                    && !inside(&all, j, i)
                    && !inside(&all, i, j)
                    // The chosen tab covers the edge of the next one.
                    && both(one.visible, other.visible)[2..].iter().all(|side| *side > 3.0)
                    && rt.state.dialog.is_none()
                    && rt.state.open.is_none()
                {
                    found.push(format!(
                        "on top of each other: {} and {}",
                        what(one),
                        what(other)
                    ));
                }
            }
        }
    }
    found
}

/// Every problem, with where it is, so one mistake that shows in many places is one line.
fn report(found: BTreeMap<String, BTreeSet<String>>) {
    if found.is_empty() {
        return;
    }
    let mut text = String::new();
    for (problem, places) in &found {
        let first: Vec<&str> = places.iter().take(4).map(String::as_str).collect();
        text += &format!(
            "{problem}\n      {} places: {}\n",
            places.len(),
            first.join(" | ")
        );
    }
    panic!("{} problems\n{text}", found.len());
}

fn looks_right(platform: &'static str, sizes: &[(f32, f32)]) {
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for &size in sizes {
        for language in ["en", "ar"] {
            let mut rt = open(platform, size, language, "light");
            for (name, scene) in crate::SCENES {
                go(&mut rt, *scene);
                let (page, tab) = (rt.state.page, rt.state.tabs[rt.state.page]);
                if !crate::platform::shown(crate::pages::PAGES[page].tabs[tab].0) {
                    continue;
                }
                for problem in problems(&rt, size) {
                    let place = format!("{platform} {name} {language} {}x{}", size.0, size.1);
                    found.entry(problem).or_default().insert(place);
                }
            }
        }
    }
    report(found);
}
/// Everything a person can see, and what was asked or saved.
fn whole(rt: &Runtime<App>) -> String {
    let s = &rt.state;
    let mut seen = format!("{:?} {:?} {:?} {}", s.page, s.tabs, s.open, s.config);
    seen += &ASKED.with(|asked| asked.borrow().join("\n"));
    for one in rt.elements() {
        let rect = one.rect.map(|n| n.round() as i32);
        seen += &format!("{:?}{:?}{:?}{rect:?}", one.key, one.text, one.selected);
    }
    seen
}
/// Pressing these changes nothing that can be seen here.
fn may_do_nothing(one: &ElementInfo) -> bool {
    let key = one.key.as_deref().unwrap_or_default();
    // Text gets the cursor. The middle of a slider can be where it is already.
    ["textbox", "slider"].contains(&one.role)
        || one.scroll_axes != [false; 2]
        // The window's own buttons, the system's list of files, and what waits for a key.
        || ["win:min", "win:max", "win:close", "open", "model-add", "page-keys"].contains(&key)
        // Already at that end.
        || [":up", ":down", ":track", ":less", ":more"].iter().any(|end| key.ends_with(end))
}
/// What can be pressed now. The rows of a list all work the same way, so two of each are enough.
fn controls(rt: &Runtime<App>) -> Vec<ElementInfo> {
    let mut seen = BTreeSet::new();
    let mut rows: BTreeMap<String, usize> = BTreeMap::new();
    let all = rt.elements();
    // A dialog covers the page under it.
    let dialog = all
        .iter()
        .position(|one| one.key.as_deref() == Some("dialog"));
    all.iter()
        .enumerate()
        .filter(|(i, _)| dialog.is_none_or(|dialog| inside(&all, *i, dialog)))
        .map(|(_, one)| one.clone())
        .filter(|one| one.focusable || one.role == "option")
        .filter(|one| !one.disabled && !one.exiting && area(one.visible) > 4.0)
        .filter(|one| {
            let key = one.key.clone().unwrap_or_default();
            let list = key.split_once('/').map(|(list, _)| list.to_owned());
            let count = list.map_or(1, |list| {
                let count = rows.entry(list).or_default();
                *count += 1;
                *count
            });
            count <= 2 && !key.is_empty() && seen.insert(key)
        })
        .collect()
}

/// Presses everything on some of the pages: nothing may crash, do nothing, save a value the app
/// refuses, leave something that looks wrong, or fail without saying so.
fn presses_work(platform: &'static str, size: (f32, f32), language: &str, part: usize) {
    const PARTS: usize = 4;
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut rt = open(platform, size, language, "light");
    let begun = std::time::Instant::now();
    let mut pressed = 0;
    let s = &rt.state;
    let clean = [&s.config, &s.state, &s.modules, &s.assets].map(Clone::clone);
    for (name, scene) in crate::SCENES.iter().skip(part).step_by(PARTS) {
        let start = |rt: &mut Runtime<App>| {
            let clean = clean.clone();
            rt.update(move |s, _| {
                s.calm(clean);
            });
            go(rt, *scene);
            ASKED.with(|asked| asked.borrow_mut().clear());
        };
        start(&mut rt);
        let (page, tab) = (rt.state.page, rt.state.tabs[rt.state.page]);
        if !crate::platform::shown(crate::pages::PAGES[page].tabs[tab].0) {
            continue;
        }
        let usual = problems(&rt, size);
        let before = whole(&rt);
        let mut idle: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for one in controls(&rt) {
            let key = one.key.clone().unwrap_or_default();
            // Shown on every page, so once is enough.
            let common = ["page:", "win:"].iter().any(|start| key.starts_with(start));
            if common && *name != "text" {
                continue;
            }
            pressed += 1;
            if std::env::var_os("SWEEP_TIMES").is_some() {
                eprintln!("{:?} {name} {key}", begun.elapsed());
            }
            let place = format!("{platform} {name} {language}");
            let mut wrong = |what: String| {
                found.entry(what).or_default().insert(place.clone());
            };
            start(&mut rt);
            if let Err(error) = rt.try_click(&key) {
                wrong(format!("cannot be pressed: {} {error}", what(&one)));
                continue;
            }
            settle(&mut rt);
            if whole(&rt) == before && !may_do_nothing(&one) {
                // One of several choices is chosen already.
                let choices = ["tab", "radio", "option"].contains(&one.role);
                let group = key.rfind([':', '/']).filter(|_| choices);
                let group = group.map_or(key.clone(), |end| key[..end].to_owned());
                let same = idle.entry(group).or_default();
                same.push(what(&one));
                if !choices || same.len() > 1 {
                    wrong(format!("does nothing: {}", same.join(", ")));
                }
            }
            let saved = serde_json::from_value::<AppConfig>(rt.state.config.clone());
            if let Err(error) = saved
                .map_err(Into::into)
                .and_then(|config| config.validate())
            {
                wrong(format!("saves something wrong: {} {error}", what(&one)));
            }
            for problem in problems(&rt, size) {
                if !usual.contains(&problem) {
                    wrong(format!("after {:?}: {problem}", key));
                }
            }
            if ASKED.with(|asked| asked.borrow().is_empty()) {
                continue;
            }
            start(&mut rt);
            REFUSES.set(true);
            let _ = rt.try_click(&key);
            settle(&mut rt);
            REFUSES.set(false);
            // Asked by itself now and then, and the page shows what it knows.
            ASKED.with(|asked| {
                asked.borrow_mut().retain(|one| {
                    !one.starts_with("subtitles {}") && !one.starts_with("live_talk {}")
                })
            });
            if ASKED.with(|asked| asked.borrow().is_empty()) {
                continue;
            }
            let told = rt.state.status.0.contains(REFUSED)
                || rt.elements().iter().any(|one| {
                    one.text
                        .as_deref()
                        .is_some_and(|text| text.contains(REFUSED))
                });
            if !told {
                let asked = ASKED.with(|asked| asked.borrow().join(", "));
                wrong(format!(
                    "fails without saying so: {} asked {asked}",
                    what(&one)
                ));
            }
        }
    }
    eprintln!("{platform} {part}: {pressed} in {:?}", begun.elapsed());
    report(found);
}
macro_rules! presses {
    ($($name:ident $platform:literal $size:expr, $language:literal, $part:literal;)*) => { $(
        #[test]
        fn $name() {
            presses_work($platform, $size, $language, $part);
        }
    )* };
}
presses! {
    windows_1 "windows" (900.0, 640.0), "en", 0;
    windows_2 "windows" (900.0, 640.0), "en", 1;
    windows_3 "windows" (900.0, 640.0), "en", 2;
    windows_4 "windows" (900.0, 640.0), "en", 3;
    linux_1 "linux" (900.0, 640.0), "en", 0;
    linux_2 "linux" (900.0, 640.0), "en", 1;
    linux_3 "linux" (900.0, 640.0), "en", 2;
    linux_4 "linux" (900.0, 640.0), "en", 3;
    phone_1 "android" (412.0, 860.0), "ar", 0;
    phone_2 "android" (412.0, 860.0), "ar", 1;
    phone_3 "android" (412.0, 860.0), "ar", 2;
    phone_4 "android" (412.0, 860.0), "ar", 3;
}

#[test]
fn pages_look_right_on_windows() {
    looks_right(
        "windows",
        &[(900.0, 640.0), (1300.0, 700.0), (1920.0, 1040.0)],
    );
}
#[test]
fn pages_look_right_on_linux() {
    looks_right("linux", &[(900.0, 640.0), (500.0, 900.0), (1920.0, 1040.0)]);
}
#[test]
fn pages_look_right_on_a_phone() {
    looks_right("android", &[(412.0, 860.0), (360.0, 640.0), (860.0, 412.0)]);
}
