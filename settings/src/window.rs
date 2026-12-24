//! On a computer each dialog is a window of its own: it can be moved, and Settings behind it
//! still works. On a phone, and in pictures, it is drawn over the page.
use crate::kit::{direction, set_room, take_popup};
use crate::platform::phone;
use crate::state::{App, Dialog};
use crate::still::{col, el};
use rune::{CloseResponse, Cx, El, SharedWindowSpec, Titlebar, Tx, WindowHandle, WindowOptions};
use std::mem::{discriminant, Discriminant};
use std::sync::OnceLock;

static MAIN: OnceLock<WindowHandle> = OnceLock::new();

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
                if !focused {
                    s.open = None;
                }
            })
            .on_created(|window| own(&window))
            .on_open_failed(|s, _, _| s.dialog = None)
            .on_close_request(|s, tx| {
                s.close_dialog(tx);
                CloseResponse::Close
            }),
    );
    s.window = Some(Open { kind, handle });
}
pub fn close(s: &mut App) {
    if let Some(open) = s.window.take() {
        open.handle.close();
    }
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    cx.zoom(s.zoom.get());
    crate::prepare(s, cx);
    let (w, h) = cx.window_size();
    set_room(h);
    let Some(dialog) = crate::pages::dialog(s) else {
        return el();
    };
    col()
        .w(w)
        .dir(direction())
        .child(dialog)
        .children(take_popup())
        .instant_changes()
}

/// Keeps the dialog above Settings and out of the taskbar. Elsewhere `transient_for` does this.
#[cfg(windows)]
fn own(dialog: &WindowHandle) {
    use rune::raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_HWNDPARENT};
    let id = |window: &WindowHandle| {
        window
            .with_raw_handle(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => handle.hwnd.get(),
                _ => 0,
            })
            .unwrap_or_default()
    };
    let Some(main) = MAIN.get().map(id).filter(|main| *main != 0) else {
        return;
    };
    let dialog = id(dialog);
    if dialog != 0 {
        // SAFETY: both windows are open and belong to this thread.
        unsafe { SetWindowLongPtrW(dialog as _, GWLP_HWNDPARENT, main) };
    }
}
#[cfg(not(windows))]
fn own(_: &WindowHandle) {}
