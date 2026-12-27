//! On Windows each dialog is a window of its own: it can be moved, and Settings behind it still
//! works. Elsewhere, and in pictures, it is drawn over the page: Linux desktops decide the size of
//! a window themselves, and both KDE and Hyprland cut off the buttons of a dialog. A list that opens in a
//! dialog is a window too, as it can be longer than the dialog.
use crate::kit::{direction, set_narrow, set_room, take_popup};
use crate::state::{App, Dialog};
use crate::still::{col, el};
use rune::{CloseResponse, Cx, El, SharedWindowSpec, Titlebar, Tx, WindowHandle, WindowOptions};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::{discriminant, Discriminant};
use std::sync::OnceLock;

static MAIN: OnceLock<WindowHandle> = OnceLock::new();
thread_local! {
    static LISTING: Cell<bool> = const { Cell::new(false) };
    /// How tall each dialog was, so it opens at that height the next time.
    static HEIGHTS: RefCell<HashMap<Discriminant<Dialog>, f32>> = RefCell::default();
}

pub struct List {
    id: String,
    handle: WindowHandle,
}
/// Whether the window of a list is being drawn.
pub fn listing() -> bool {
    LISTING.with(Cell::get)
}

pub struct Open {
    kind: Discriminant<Dialog>,
    handle: WindowHandle,
}
pub fn separate() -> bool {
    cfg!(windows) && !crate::platform::headless()
}
pub fn set_main(handle: &WindowHandle) {
    let _ = MAIN.set(handle.clone());
}

/// Opens, replaces or closes the window, so it matches `s.dialog`.
pub fn sync(s: &mut App, tx: &mut Tx) {
    if !separate() {
        return;
    }
    if s.list
        .as_ref()
        .is_some_and(|list| s.open.as_deref() != Some(&*list.id))
    {
        close_list(s);
    }
    let wanted = s.dialog.as_ref().map(discriminant);
    if s.window.as_ref().map(|open| open.kind) == wanted {
        return;
    }
    close(s);
    let (Some(kind), Some(dialog)) = (wanted, &s.dialog) else {
        return;
    };
    let width = dialog.width() * s.zoom.get();
    let height = HEIGHTS.with(|all| all.borrow().get(&kind).copied().unwrap_or(240.0));
    // Two windows cannot have the same key, and the one before may still be closing.
    s.windows += 1;
    let mut spec = SharedWindowSpec::new(
        format!("dialog:{}", s.windows),
        "SmallTalkAI",
        (width, height * s.zoom.get()),
        view,
    );
    let mut options = WindowOptions::default().resizable(false);
    if let Some(main) = MAIN.get() {
        options = options.transient_for(main.clone());
        if let Some(at) = main.placement() {
            let (x, y) = at.logical_position();
            let (w, _) = at.logical_content_size();
            spec = spec.logical_position((x + f64::from(w - width) / 2.0, y + 90.0));
        }
    }
    let handle = tx.open_shared_window(
        // `fit` gives it the size of the dialog. Rune's own least size is wider than some of them.
        spec.options(options)
            .min_size((20.0, 20.0))
            .titlebar(Titlebar::new(28.0).controls(false).own_frame(true))
            .on_key(crate::on_key)
            .on_focus(|s, focused, _| {
                if !focused && s.list.is_none() {
                    s.open = None;
                }
            })
            .on_created(|window| {
                if let Some(main) = MAIN.get() {
                    own(&window, main);
                }
            })
            .on_open_failed(|s, _, _| s.dialog = None)
            .on_close_request(|s, tx| {
                // `sync` closes the window, after giving the keyboard back.
                s.close_dialog(tx);
                CloseResponse::Defer
            }),
    );
    s.window = Some(Open { kind, handle });
}
/// Opens the list under its field, or above it when the screen ends first.
fn open_list(s: &mut App, tx: &mut Tx) {
    let (Some(id), Some(dialog), None) = (s.open.clone(), &s.window, &s.list) else {
        return;
    };
    let (Some([x, y, _, high]), Some((left, top))) = (s.popup_at.get(), inside(&dialog.handle))
    else {
        return;
    };
    let zoom = s.zoom.get();
    let (width, height) = s.popup_size.get();
    let (width, height) = (width * zoom, height * zoom);
    let mut below = top + f64::from((y + high) * zoom);
    if let (Some(screen), Some(scale)) = (dialog.handle.display(), dialog.handle.scale()) {
        let ((_, start), (_, tall)) = screen.work_area();
        let end = (f64::from(start) + f64::from(tall)) / scale;
        if below + f64::from(height) > end {
            below = top + f64::from(y * zoom) - f64::from(height);
        }
    }
    let owner = dialog.handle.clone();
    s.windows += 1;
    let spec = SharedWindowSpec::new(
        format!("list:{}", s.windows),
        "SmallTalkAI",
        (width, height),
        list_view,
    )
    .options(
        WindowOptions::default()
            .transient_for(owner.clone())
            .borderless(true)
            .windows(|options| options.tool_window(true)),
    )
    .min_size((20.0, 20.0))
    .logical_position((left + f64::from(x * zoom), below))
    .on_key(crate::on_key)
    .on_focus(|s, focused, tx| {
        if focused {
            tx.focus("popup", false);
        } else {
            s.open = None;
        }
    })
    .on_created(move |window| own(&window, &owner))
    .on_close_request(|s, _| {
        s.open = None;
        CloseResponse::Defer
    })
    .on_open_failed(|s, _, _| s.open = None);
    let handle = tx.open_shared_window(spec);
    s.list = Some(List { id, handle });
}
fn close_list(s: &mut App) {
    if let Some(list) = s.list.take() {
        if let Some(dialog) = &s.window {
            hand_back(&list.handle, &dialog.handle);
        }
        list.handle.close();
        s.list_closed = Some((list.id, std::time::Instant::now()));
    }
}
fn list_view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom.get());
    let (w, _) = cx.window_size();
    set_room(400.0);
    set_narrow(false);
    s.popup_width.set(w);
    #[cfg(all(windows, feature = "look"))]
    crate::window_check::filled(true, cx.layout_size("popup"));
    LISTING.with(|cell| cell.set(true));
    let dialog = crate::pages::dialog(s);
    LISTING.with(|cell| cell.set(false));
    drop(dialog);
    col()
        .w(w)
        .dir(direction())
        .children(take_popup())
        .instant_changes()
}

pub fn close(s: &mut App) {
    close_list(s);
    if let Some(open) = s.window.take() {
        if let Some(main) = MAIN.get() {
            hand_back(&open.handle, main);
        }
        open.handle.close();
    }
}

/// Makes the window as large as the dialog in it. Rune can fit the height by itself, but gets it
/// wrong when everything is drawn larger.
fn fit(s: &App, cx: &mut Cx<App>) {
    let (Some(dialog), Some([_, height])) = (&s.dialog, cx.layout_size("dialog")) else {
        return;
    };
    HEIGHTS.with(|all| all.borrow_mut().insert(discriminant(dialog), height));
    let zoom = s.zoom.get();
    let (w, h) = cx.window_size();
    let wanted = (dialog.width() * zoom, height * zoom);
    if (wanted.0 - w * zoom).abs() > 0.9 || (wanted.1 - h * zoom).abs() > 0.9 {
        s.post.send(move |s, _| {
            if let Some(open) = &s.window {
                open.handle.resize_instant(wanted);
            }
        });
    }
}
fn view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom.get());
    crate::prepare(s, cx);
    // Settings behind it may be as narrow as a phone. The dialog has its own width.
    set_narrow(false);
    let (w, _) = cx.window_size();
    set_room(400.0);
    #[cfg(all(windows, feature = "look"))]
    {
        crate::window_check::filled(false, cx.layout_size("dialog"));
        crate::window_check::begin();
    }
    fit(s, cx);
    let Some(dialog) = crate::pages::dialog(s) else {
        return el();
    };
    let list = take_popup();
    let body = col().w(w).dir(direction()).child(dialog);
    if list.is_some() && s.list.is_none() && s.popup_at.get().is_some() {
        s.post.send(open_list);
    }
    body.instant_changes()
}

/// Keeps a window above the one it belongs to and out of the taskbar. Elsewhere `transient_for` does this.
#[cfg(windows)]
fn id(window: &WindowHandle) -> isize {
    use rune::raw_window_handle::RawWindowHandle;
    window
        .with_raw_handle(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => handle.hwnd.get(),
            _ => 0,
        })
        .unwrap_or_default()
}
/// For `window_check`: the window of the dialog, or of the list in it, and the scale of its screen.
#[cfg(all(windows, feature = "look"))]
pub fn measured(s: &App, list: bool) -> Option<(isize, f64)> {
    let handle = if list {
        &s.list.as_ref()?.handle
    } else {
        &s.window.as_ref()?.handle
    };
    Some((id(handle), handle.scale()?))
}
#[cfg(all(windows, feature = "look"))]
pub fn main_id() -> isize {
    MAIN.get().map_or(0, id)
}
#[cfg(windows)]
fn own(window: &WindowHandle, owner: &WindowHandle) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_HWNDPARENT};
    let (window, owner) = (id(window), id(owner));
    if window != 0 && owner != 0 {
        // SAFETY: both windows are open and belong to this thread.
        unsafe { SetWindowLongPtrW(window as _, GWLP_HWNDPARENT, owner) };
    }
}
#[cfg(not(windows))]
fn own(_: &WindowHandle, _: &WindowHandle) {}

/// Gives the keyboard to `owner` before `window` closes. Windows goes back to the window that was
/// used just before, and after a list has closed that is one of another app. Someone who is
/// already in another app stays there.
#[cfg(windows)]
fn hand_back(window: &WindowHandle, owner: &WindowHandle) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
    let (window, owner) = (id(window), id(owner));
    // SAFETY: only asks which window has the keyboard, and passes it on; a window that is gone gives an error.
    unsafe {
        if window != 0 && owner != 0 && GetForegroundWindow() as isize == window {
            SetForegroundWindow(owner as _);
        }
    }
}
#[cfg(not(windows))]
fn hand_back(_: &WindowHandle, _: &WindowHandle) {}

/// Where the drawn part of a window starts on the screen. Windows counts an invisible edge too.
#[cfg(windows)]
fn inside(window: &WindowHandle) -> Option<(f64, f64)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    let scale = window.scale()?;
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: only reads the place of a window; one that is gone gives an error.
    let found = unsafe { ClientToScreen(id(window) as _, &mut at) } != 0;
    found.then(|| (f64::from(at.x) / scale, f64::from(at.y) / scale))
}
#[cfg(not(windows))]
fn inside(window: &WindowHandle) -> Option<(f64, f64)> {
    Some(window.placement()?.logical_position())
}

/// The window that has the keyboard, to give it back later.
#[cfg(not(target_os = "android"))]
pub fn in_front() -> isize {
    #[cfg(windows)]
    // SAFETY: only asks for a number.
    return unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
    #[cfg(not(windows))]
    0
}
#[cfg(not(target_os = "android"))]
pub fn resize_main(size: (f32, f32)) {
    if let Some(main) = MAIN.get() {
        main.resize_instant(size);
    }
}
/// Gives the keyboard to the window that had it before this app, while this one stays in sight.
#[cfg(windows)]
pub fn go_back(before: isize, _: &mut rune::Tx) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsWindow, SetForegroundWindow,
    };
    let Some(own) = MAIN.get().map(id).filter(|own| *own != 0) else {
        return;
    };
    // SAFETY: only asks about windows and passes the keyboard on; one that is gone gives an error.
    unsafe {
        if GetForegroundWindow() as isize != own {
            return;
        }
        let known = before != 0 && before != own && IsWindow(before as _) != 0;
        let next = if known { before } else { used_before(own) };
        if next != 0 {
            SetForegroundWindow(next as _);
        }
    }
}
/// Windows keeps its windows in the order they were used, apart from those that stay on top.
#[cfg(windows)]
fn used_before(own: isize) -> isize {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetTopWindow, GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, GWL_EXSTYLE,
        GW_HWNDNEXT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    const NOT_USED: isize = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as isize;
    // SAFETY: only reads what the windows are; `cloaked` has the size that is given.
    unsafe {
        let mut window: HWND = GetTopWindow(std::ptr::null_mut());
        while !window.is_null() {
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            if window as isize != own
                && cloaked == 0
                && IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && GetWindowLongPtrW(window, GWL_EXSTYLE) & NOT_USED == 0
            {
                return window as isize;
            }
            window = GetWindow(window, GW_HWNDNEXT);
        }
    }
    0
}
/// A Linux window cannot pass the keyboard on. Out of the way it does, and the tooltip shows the
/// rest.
#[cfg(not(any(windows, target_os = "android")))]
pub fn go_back(_: isize, tx: &mut rune::Tx) {
    tx.minimize();
}
