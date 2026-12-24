//! On a computer each dialog is a window of its own: it can be moved, and Settings behind it
//! still works. On a phone, and in pictures, it is drawn over the page. A list that opens in a
//! dialog is a window too, as it can be longer than the dialog.
use crate::kit::{direction, set_room, take_popup};
use crate::platform::phone;
use crate::state::{App, Dialog};
use crate::still::{col, el};
use rune::{CloseResponse, Cx, El, SharedWindowSpec, Titlebar, Tx, WindowHandle, WindowOptions};
use std::cell::Cell;
use std::mem::{discriminant, Discriminant};
use std::sync::OnceLock;

static MAIN: OnceLock<WindowHandle> = OnceLock::new();
thread_local! { static LISTING: Cell<bool> = const { Cell::new(false) }; }

pub struct List {
    id: String,
    handle: WindowHandle,
}
/// Whether the window of a list is being drawn.
pub fn listing() -> bool {
    LISTING.with(Cell::get)
}
/// Only here a window can be put at a place on the screen: Wayland does not allow it.
const LISTS: bool = cfg!(windows);

pub struct Open {
    kind: Discriminant<Dialog>,
    handle: WindowHandle,
}
pub fn separate() -> bool {
    !phone() && !rune::is_headless()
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
    // Two windows cannot have the same key, and the one before may still be closing.
    s.windows += 1;
    let mut spec = SharedWindowSpec::new(
        format!("dialog:{}", s.windows),
        "SmallTalkAI",
        (width, 240.0),
        view,
    );
    if let Some(main) = MAIN.get() {
        spec = spec.options(WindowOptions::default().transient_for(main.clone()));
        if let Some(at) = main.placement() {
            let (x, y) = at.logical_position();
            let (w, _) = at.logical_content_size();
            spec = spec.logical_position((x + f64::from(w - width) / 2.0, y + 90.0));
        }
    }
    let handle = tx.open_shared_window(
        spec.titlebar(Titlebar::new(28.0).controls(false).own_frame(true))
            .fit_content_height()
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
                s.close_dialog(tx);
                CloseResponse::Close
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
    .on_open_failed(|s, _, _| s.open = None);
    let handle = tx.open_shared_window(spec);
    s.list = Some(List { id, handle });
}
fn close_list(s: &mut App) {
    if let Some(list) = s.list.take() {
        list.handle.close();
        s.list_closed = Some((list.id, std::time::Instant::now()));
    }
}
fn list_view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom.get());
    let (w, _) = cx.window_size();
    set_room(400.0);
    s.popup_width.set(w);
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
        open.handle.close();
    }
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom.get());
    crate::prepare(s, cx);
    let (w, h) = cx.window_size();
    set_room(if LISTS { 400.0 } else { h });
    let Some(dialog) = crate::pages::dialog(s) else {
        return el();
    };
    let list = take_popup();
    let body = col().w(w).dir(direction()).child(dialog);
    if !LISTS {
        return body.children(list).instant_changes();
    }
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
