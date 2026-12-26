//! Opens every dialog, and every list in it, as real windows and checks each one. Only in builds
//! with `--features look`; `scripts/test-settings-windows.py` runs it where nobody sees it.
//! What is wrong is printed, one line for each problem.
use crate::state::{Act, App, Dialog, Post};
use rune::Tx;
use std::cell::RefCell;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, IsWindowVisible, PostMessageW, SetForegroundWindow,
    SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WM_CLOSE,
};

thread_local! {
    /// The lists in the dialog that is drawn.
    static LISTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// How much of its window the dialog and the open list fill, in points.
    static FILLED: RefCell<[Option<[f32; 2]>; 2]> = const { RefCell::new([None; 2]) };
}
pub fn list(id: &str) {
    LISTS.with(|lists| lists.borrow_mut().push(id.to_owned()));
}
/// Forgets the lists of the page behind the dialog.
pub fn begin() {
    LISTS.with(|lists| lists.borrow_mut().clear());
}
pub fn filled(list: bool, size: Option<[f32; 2]>) {
    FILLED.with(|filled| filled.borrow_mut()[usize::from(list)] = size);
}

type Open = fn(&mut App, &mut Tx);
fn dialogs() -> Vec<(&'static str, Open)> {
    let shortcut = |s: &mut App, tx: &mut Tx| {
        let dialog = Dialog::Shortcut {
            path: "hotkeys.toggle_recording".into(),
            waiting: false,
            problem: String::new(),
        };
        s.show(dialog, tx);
    };
    vec![
        ("welcome", |s, tx| s.show(Dialog::Welcome, tx)),
        ("model for voice typing", |s, _| {
            crate::models::assign(s, "stt", None)
        }),
        ("model for reading", |s, _| {
            crate::models::assign(s, "tts", None)
        }),
        ("model for pictures", |s, _| {
            crate::models::assign(s, "ocr", None)
        }),
        ("model for subtitles", |s, _| {
            crate::models::assign(s, "subs", None)
        }),
        ("add a language", |s, tx| {
            s.show(Dialog::AddLanguage { feature: "stt" }, tx)
        }),
        ("engines", |s, tx| {
            s.show(Dialog::Engines { feature: "stt" }, tx)
        }),
        ("add an app", |s, tx| s.show(Dialog::AddApp, tx)),
        ("add an override", |s, tx| s.show(Dialog::AddOverride, tx)),
        ("shortcut", shortcut),
        ("page keys", |s, tx| {
            s.show(Dialog::PageKeys { events: Vec::new() }, tx)
        }),
        ("switch between", |s, tx| s.show(Dialog::Cycle, tx)),
        ("question", |s, tx| {
            let dialog = Dialog::Confirm {
                title: "Title".into(),
                body: "A question that is long enough to need more than one line in this dialog."
                    .into(),
                yes: "Yes".into(),
                act: Act::Exit,
            };
            s.show(dialog, tx);
        }),
    ]
}

/// Runs `f` in the window's thread and waits for its answer.
fn ask<T: Send + 'static>(
    post: &Post,
    f: impl FnOnce(&mut App, &mut Tx) -> T + Send + 'static,
) -> T {
    let (send, answer) = channel();
    post.send(move |s, tx| drop(send.send(f(s, tx))));
    answer
        .recv_timeout(Duration::from_secs(20))
        .unwrap_or_else(|_| stop("the Settings window does not answer"))
}
fn stop(why: &str) -> ! {
    println!("PROBLEM {why}");
    std::process::exit(1)
}

/// What a window looks like now. Two that are the same, one after the other, mean it is ready.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Look {
    window: isize,
    at: (i32, i32),
    size: (i32, i32),
    /// How much of it is drawn, in pixels.
    drawn: (i32, i32),
}
fn look(post: &Post, list: bool) -> Option<Look> {
    let (window, scale, filled) = ask(post, move |s, _| {
        let filled = FILLED.with(|filled| filled.borrow()[usize::from(list)]);
        let (window, scale) = crate::window::measured(s, list).unwrap_or_default();
        (window, scale * f64::from(s.zoom.get()), filled)
    });
    let hwnd = window as HWND;
    let (mut client, mut at) = (RECT::default(), POINT::default());
    // SAFETY: reads facts about a window; one that is gone gives an error.
    let there = unsafe {
        IsWindowVisible(hwnd) != 0
            && GetClientRect(hwnd, &mut client) != 0
            && ClientToScreen(hwnd, &mut at) != 0
    };
    let [w, h] = filled?;
    let pixels = |size: f32| (f64::from(size) * scale).round() as i32;
    there.then_some(Look {
        window,
        at: (at.x, at.y),
        size: (client.right, client.bottom),
        drawn: (pixels(w), pixels(h)),
    })
}
/// Waits until the window is open and no longer changes.
fn ready(post: &Post, list: bool) -> Option<Look> {
    let began = Instant::now();
    let (mut before, mut since) = (None, Instant::now());
    while began.elapsed() < Duration::from_secs(5) {
        let now = look(post, list);
        if now != before {
            (before, since) = (now, Instant::now());
        } else if now.is_some() && since.elapsed() > Duration::from_millis(200) {
            return now;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}
/// Whether `window` gets the keyboard, and keeps it.
fn front(window: isize) -> bool {
    let began = Instant::now();
    // SAFETY: only asks which window it is.
    let is = || unsafe { GetForegroundWindow() } as isize == window;
    while !is() && began.elapsed() < Duration::from_millis(1000) {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(80));
    is()
}
/// The screen a window is on, without the taskbar.
fn room(window: isize) -> RECT {
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: reads the size of the screen the window is on.
    unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(window as HWND, MONITOR_DEFAULTTONEAREST),
            &mut screen,
        )
    };
    screen.rcWork
}
fn problems(look: Look) -> Vec<String> {
    let mut found = Vec::new();
    let (extra_w, extra_h) = (look.size.0 - look.drawn.0, look.size.1 - look.drawn.1);
    if extra_w > 2 || extra_h > 2 {
        found.push(format!("has an empty strip: {look:?}"));
    }
    if extra_w < -2 || extra_h < -2 {
        found.push(format!("is cut off: {look:?}"));
    }
    let (room, right, bottom) = (
        room(look.window),
        look.at.0 + look.size.0,
        look.at.1 + look.size.1,
    );
    if look.at.0 < room.left || look.at.1 < room.top || right > room.right || bottom > room.bottom {
        found.push(format!("is partly outside the screen: {look:?}"));
    }
    found
}

/// `size` checks how every dialog and list looks. `focus` checks where the keyboard goes, and needs
/// the screen: Windows gives the keyboard to no window on a desktop nobody sees.
pub fn start(post: Post, what: &str) {
    let (focus, large) = (what == "focus", what == "large");
    std::thread::spawn(move || {
        std::panic::set_hook(Box::new(|why| stop(&why.to_string())));
        let count = if focus {
            check_focus(&post)
        } else {
            check_sizes(&post, large)
        };
        println!("DONE {count}");
        std::process::exit(0);
    });
}
/// Settings itself, once it shows.
fn main_window(post: &Post) -> isize {
    let began = Instant::now();
    loop {
        let main = ask(post, |s, _| {
            s.dialog = None;
            crate::window::main_id()
        });
        // SAFETY: only asks whether a window shows.
        if unsafe { IsWindowVisible(main as HWND) } != 0 {
            return main;
        }
        if began.elapsed() > Duration::from_secs(20) {
            stop("the Settings window does not open");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn show(post: &Post, open: Open) -> Option<Look> {
    ask(post, move |s, tx| {
        filled(false, None);
        open(s, tx);
    });
    ready(post, false)
}
fn show_list(post: &Post, id: &str) -> Option<Look> {
    let id = id.to_owned();
    ask(post, move |s, _| {
        filled(true, None);
        s.open = Some(id);
    });
    ready(post, true)
}
fn lists(post: &Post) -> Vec<String> {
    ask(post, |_, _| LISTS.with(|lists| lists.borrow().clone()))
}
/// Waits until no dialog is left.
fn gone(post: &Post) -> bool {
    let began = Instant::now();
    while ask(post, |s, _| {
        s.dialog.is_some() || s.window.is_some() || s.list.is_some()
    }) {
        if began.elapsed() > Duration::from_secs(2) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

fn check_sizes(post: &Post, large: bool) -> usize {
    let main = main_window(post);
    if large {
        // Everything is drawn larger in a larger window. None is larger than its screen.
        let room = room(main);
        // SAFETY: only changes the size of our own window.
        unsafe {
            SetWindowPos(
                main as HWND,
                std::ptr::null_mut(),
                0,
                0,
                (room.right - room.left).min(2000),
                (room.bottom - room.top).min(1400),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        std::thread::sleep(Duration::from_millis(500));
        if ask(post, |s, _| s.zoom.get()) <= 1.0 {
            println!("PROBLEM a larger Settings window shows nothing larger");
        }
    }
    let mut count = 0;
    for (name, open) in dialogs() {
        let say = |what: &str| println!("PROBLEM {name}: {what}");
        if let Some(look) = show(post, open) {
            count += 1;
            problems(look).iter().for_each(|what| say(what));
            let wanted = ask(post, |s, _| {
                let (_, scale) = crate::window::measured(s, false)?;
                let width = s.dialog.as_ref()?.width() * s.zoom.get();
                Some((f64::from(width) * scale).round() as i32)
            });
            if wanted.is_none_or(|wanted| (wanted - look.size.0).abs() > 2) {
                say(&format!(
                    "is not as wide as it should be, {wanted:?}: {look:?}"
                ));
            }
        } else {
            say("does not open");
        }
        for id in lists(post) {
            if let Some(look) = show_list(post, &id) {
                count += 1;
                problems(look)
                    .iter()
                    .for_each(|what| say(&format!("its list {id} {what}")));
            } else {
                say(&format!("its list {id} does not open"));
            }
            ask(post, |s, _| s.open = None);
        }
        ask(post, |s, tx| s.close_dialog(tx));
        if !gone(post) {
            say("does not close");
        }
    }
    count
}

fn check_focus(post: &Post) -> usize {
    let main = main_window(post);
    // SAFETY: only asks for the keyboard.
    let to_main = || unsafe { SetForegroundWindow(main as HWND) } != 0 && front(main);
    if !to_main() {
        stop("Windows does not give Settings the keyboard, so nothing was checked");
    }
    let mut count = 0;
    // All dialogs open and close in the same way. One has lists, and one is small.
    for (name, open) in dialogs() {
        if !["model for subtitles", "switch between"].contains(&name) {
            continue;
        }
        // Closed as its buttons do, and as the title bar and Alt+F4 do.
        for by_system in [false, true] {
            let say = |what: &str| println!("PROBLEM {name}: {what}");
            let Some(dialog) = show(post, open) else {
                say("does not open");
                continue;
            };
            count += 1;
            if !front(dialog.window) {
                say("does not get the keyboard when it opens");
            }
            for id in lists(post) {
                let Some(list) = show_list(post, &id) else {
                    say(&format!("its list {id} does not open"));
                    continue;
                };
                count += 1;
                if !front(list.window) {
                    say(&format!(
                        "its list {id} does not get the keyboard when it opens"
                    ));
                }
                if by_system {
                    close(list.window);
                } else {
                    ask(post, |s, _| s.open = None);
                }
                if !front(dialog.window) {
                    say(&format!("closing its list {id} does not go back to it"));
                }
            }
            if by_system {
                close(dialog.window);
            } else {
                ask(post, |s, tx| s.close_dialog(tx));
            }
            if !front(main) {
                say("closing it does not go back to Settings");
                to_main();
            }
            if !gone(post) {
                say("does not close");
            }
        }
    }
    count
}
fn close(window: isize) {
    // SAFETY: asks a window to close; one that is gone gives an error.
    unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) };
}
