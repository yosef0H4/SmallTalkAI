//! The subtitle window on Windows: a layered window that never takes the keyboard, lets clicks
//! through while it is locked, and sleeps until its text changes.
use super::live::Caption;
use super::panel::{
    finish, padding, shown, text_width, wrap, Line, Lock, Look, Place, Touched, SETTLED_MASK,
    UNSURE_MASK,
};
use crate::capture::overlay::{Bitmap, Event};
use anyhow::{Context, Result};
use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: *const u16 = w!("SmallTalkAISubtitles");

enum Command {
    Show(Caption),
    Look(Look),
    Unlock(bool),
}
pub struct Window {
    commands: Option<Sender<Command>>,
    wake: Arc<Event>,
}
impl Drop for Window {
    fn drop(&mut self) {
        self.commands = None;
        self.wake.set();
    }
}
impl Window {
    /// `touched` hears what the user did to the window.
    pub fn spawn(look: Look, touched: impl Fn(Touched) + Send + 'static) -> Result<Self> {
        let wake = Arc::new(Event::new(None)?);
        let (commands, receiver) = channel();
        let (ready_tx, ready) = channel();
        let thread_wake = Arc::clone(&wake);
        std::thread::Builder::new()
            .name("subtitle-window".into())
            .stack_size(256 * 1024)
            .spawn(move || match Shown::create(look) {
                Ok(window) => {
                    let _ = ready_tx.send(Ok(()));
                    window.run(&receiver, &thread_wake, touched);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            })?;
        ready.recv().context("the subtitle window stopped")??;
        Ok(Self {
            commands: Some(commands),
            wake,
        })
    }
    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
            self.wake.set();
        }
    }
    pub fn show(&self, caption: Caption) {
        self.send(Command::Show(caption));
    }
    pub fn set_look(&self, look: Look) {
        self.send(Command::Look(look));
    }
    pub fn unlock(&self, unlocked: bool) {
        self.send(Command::Unlock(unlocked));
    }
}

// Set by the window procedure, handled by the thread's loop.
const MOVED: u32 = 1;
const LOCKED: u32 = 2;
const SCREEN_CHANGED: u32 = 4;
thread_local! {
    static SIGNALS: Cell<u32> = const { Cell::new(0) };
    static CURRENT: Cell<*mut Shown> = const { Cell::new(null_mut()) };
}
fn signal(flag: u32) {
    SIGNALS.with(|signals| signals.set(signals.get() | flag));
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Only reached while unlocked: a locked window is transparent to the mouse.
        WM_NCHITTEST => {
            let mut area = RECT::default();
            GetWindowRect(window, &mut area);
            let x = i32::from(lparam as i16);
            let y = i32::from((lparam >> 16) as i16);
            let shown = CURRENT.with(Cell::get);
            if !shown.is_null()
                && (*shown)
                    .lock()
                    .is_some_and(|lock| lock.contains(x - area.left, y - area.top))
            {
                return HTCLIENT as LRESULT;
            }
            let grip = ((area.bottom - area.top) / 4).clamp(10, 28);
            return if x < area.left + grip {
                HTLEFT
            } else if x >= area.right - grip {
                HTRIGHT
            } else {
                HTCAPTION
            } as LRESULT;
        }
        WM_SETCURSOR => {
            let cursor = match (lparam & 0xffff) as u32 {
                HTCLIENT => IDC_HAND,
                HTCAPTION => IDC_SIZEALL,
                _ => IDC_SIZEWE,
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            return 1;
        }
        // Only the lock is not part of the frame.
        WM_LBUTTONUP => {
            signal(LOCKED);
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_GETOBJECT | WM_CLOSE => return 0,
        WM_SIZE => {
            // The system's own loop runs while a side is pulled, so draw from here.
            let shown = CURRENT.with(Cell::get);
            if !shown.is_null() && (*shown).pulling {
                (*shown).pulled((lparam & 0xffff) as i32);
            }
            return 0;
        }
        WM_ENTERSIZEMOVE => {
            let shown = CURRENT.with(Cell::get);
            if !shown.is_null() {
                (*shown).pulling = true;
            }
            return 0;
        }
        WM_EXITSIZEMOVE => {
            let shown = CURRENT.with(Cell::get);
            if !shown.is_null() {
                (*shown).pulling = false;
            }
            signal(MOVED);
            return 0;
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            signal(SCREEN_CHANGED);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

struct Font {
    height: i32,
    handle: HFONT,
}
impl Font {
    fn new(height: i32) -> Self {
        let handle = unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_TT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                // One value per pixel, so the text can be laid over anything.
                ANTIALIASED_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                w!("Tahoma"),
            )
        };
        Self { height, handle }
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.handle) };
    }
}

/// Everything needed to turn a caption into pixels.
struct Painter {
    bitmap: Bitmap,
    font: Font,
    lock: Option<Lock>,
}
impl Painter {
    fn new(height: i32) -> Option<Self> {
        Some(Self {
            bitmap: Bitmap::new()?,
            font: Font::new(height),
            lock: None,
        })
    }
    fn select(&mut self, height: i32) {
        unsafe {
            if self.font.height != height {
                SelectObject(self.bitmap.dc, GetStockObject(SYSTEM_FONT));
                self.font = Font::new(height);
            }
            SelectObject(self.bitmap.dc, self.font.handle);
        }
    }
    fn width(&self, text: &str) -> i32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            GetTextExtentPoint32W(self.bitmap.dc, text.as_ptr(), text.len() as i32, &mut size)
        };
        size.cx
    }
    /// Draws at `width` and returns the height it needed.
    fn paint(
        &mut self,
        caption: &Caption,
        look: &Look,
        dpi: u32,
        width: i32,
        unlocked: bool,
    ) -> Option<i32> {
        self.select((look.text_size * dpi / 72) as i32);
        let mut metrics = TEXTMETRICW::default();
        unsafe { GetTextMetricsW(self.bitmap.dc, &mut metrics) };
        let line_height = metrics.tmHeight.max(1);
        let (pad_x, pad_y) = padding(line_height);
        self.lock = unlocked.then(|| Lock::new(width, line_height));
        let lines: Vec<Line> = wrap(
            caption,
            text_width(width, line_height, self.lock),
            look.lines,
            |text| self.width(text),
        );
        let count = if unlocked { look.lines } else { lines.len() } as i32;
        let height = count.max(1) * line_height + 2 * pad_y;
        if !self.bitmap.reserve(width, height) {
            return None;
        }
        // A new bitmap keeps the font but starts with other pixels.
        let stride = {
            let canvas = self.bitmap.canvas();
            canvas.pixels.fill(0);
            canvas.stride
        };
        for (index, line) in lines.iter().enumerate() {
            let y = pad_y + index as i32 * line_height;
            for run in &line.runs {
                let text: Vec<u16> = run.text.encode_utf16().collect();
                let mask = if run.unsure {
                    UNSURE_MASK
                } else {
                    SETTLED_MASK
                };
                let direction = if line.right_to_left {
                    ETO_RTLREADING
                } else {
                    0
                };
                unsafe {
                    // COLORREF is 0x00BBGGRR.
                    SetTextColor(self.bitmap.dc, mask.swap_bytes() >> 8);
                    ExtTextOutW(
                        self.bitmap.dc,
                        pad_x + run.x,
                        y,
                        direction,
                        null(),
                        text.as_ptr(),
                        text.len() as u32,
                        null(),
                    );
                }
            }
        }
        finish(
            self.bitmap.canvas().pixels,
            stride,
            (width, height),
            look,
            self.lock,
        );
        Some(height)
    }
}

#[derive(Clone, Copy)]
struct Screen {
    area: RECT,
    dpi: u32,
}
impl Screen {
    fn main() -> Self {
        Self::of(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })
    }
    fn of(monitor: HMONITOR) -> Self {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut other) = (96, 96);
        unsafe {
            GetMonitorInfoW(monitor, &mut info);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other) != 0 {
                dpi = 96;
            }
        }
        Self {
            area: info.rcMonitor,
            dpi: dpi.max(48),
        }
    }
    fn size(self) -> (i32, i32) {
        (
            self.area.right - self.area.left,
            self.area.bottom - self.area.top,
        )
    }
}

struct Shown {
    window: HWND,
    look: Look,
    caption: Caption,
    unlocked: bool,
    screen: Screen,
    painter: Option<Painter>,
    visible: bool,
    pulling: bool,
}
impl Shown {
    fn create(look: Look) -> Result<Self> {
        let window = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                CLASS_NAME,
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if window.is_null() {
            return Err(std::io::Error::last_os_error()).context("creating the subtitle window");
        }
        Ok(Self {
            window,
            look,
            caption: Caption::default(),
            unlocked: false,
            screen: Screen::main(),
            painter: None,
            visible: false,
            pulling: false,
        })
    }

    fn run(mut self, commands: &Receiver<Command>, wake: &Event, touched: impl Fn(Touched)) {
        CURRENT.with(|current| current.set(&raw mut self));
        loop {
            unsafe {
                MsgWaitForMultipleObjectsEx(1, &wake.0, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut message = MSG::default();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
            }
            let mut changed = false;
            loop {
                match commands.try_recv() {
                    Ok(Command::Show(caption)) => self.caption = caption,
                    Ok(Command::Look(look)) => self.look = look,
                    Ok(Command::Unlock(unlocked)) => self.set_unlocked(unlocked),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        CURRENT.with(|current| current.set(null_mut()));
                        return;
                    }
                }
                changed = true;
            }
            let signals = SIGNALS.with(|signals| signals.replace(0));
            if signals & MOVED != 0 {
                let mut area = RECT::default();
                unsafe {
                    GetWindowRect(self.window, &mut area);
                    self.screen =
                        Screen::of(MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST));
                }
                let screen = self.screen;
                self.look.place = Place::of(
                    area.left - screen.area.left,
                    area.bottom - screen.area.top,
                    area.right - area.left,
                    screen.size(),
                );
                touched(Touched::Moved(self.look.place));
                changed = true;
            }
            if signals & LOCKED != 0 && self.unlocked {
                self.set_unlocked(false);
                touched(Touched::Locked);
                changed = true;
            }
            if signals & SCREEN_CHANGED != 0 {
                self.screen = Screen::main();
                changed = true;
            }
            if changed {
                self.present(None);
            }
        }
    }

    fn lock(&self) -> Option<Lock> {
        self.painter.as_ref()?.lock
    }

    fn set_unlocked(&mut self, unlocked: bool) {
        self.unlocked = unlocked;
        unsafe {
            let style = GetWindowLongW(self.window, GWL_EXSTYLE) as u32;
            let style = if unlocked {
                style & !WS_EX_TRANSPARENT
            } else {
                style | WS_EX_TRANSPARENT
            };
            SetWindowLongW(self.window, GWL_EXSTYLE, style as i32);
        }
    }

    /// Draws again at the width a side was pulled to.
    fn pulled(&mut self, width: i32) {
        let mut area = RECT::default();
        unsafe { GetWindowRect(self.window, &mut area) };
        self.present(Some((area.left, area.bottom, width.max(80))));
    }

    fn present(&mut self, at: Option<(i32, i32, i32)>) {
        let Some(caption) = shown(&self.caption, &self.look, self.unlocked) else {
            if std::mem::take(&mut self.visible) {
                unsafe { ShowWindow(self.window, SW_HIDE) };
                self.painter = None;
            }
            return;
        };
        let (left, bottom, width) = at.unwrap_or_else(|| {
            let (left, bottom, width) = self.look.place.on(self.screen.size());
            (
                left + self.screen.area.left,
                bottom + self.screen.area.top,
                width,
            )
        });
        if self.painter.is_none() {
            self.painter = Painter::new(16);
        }
        let Some(painter) = &mut self.painter else {
            return;
        };
        let Some(height) =
            painter.paint(&caption, &self.look, self.screen.dpi, width, self.unlocked)
        else {
            self.painter = None;
            return;
        };
        let position = POINT {
            x: left,
            y: (bottom - height).max(self.screen.area.top),
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            GdiFlush();
            UpdateLayeredWindow(
                self.window,
                null_mut(),
                &position,
                &size,
                painter.bitmap.dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            );
            // Above windows that became topmost later, such as a fullscreen game.
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER
                    | SWP_NOSENDCHANGING
                    | SWP_SHOWWINDOW,
            );
        }
        self.visible = true;
    }
}
impl Drop for Shown {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

/// Draws without a window: width, height and `0xAARRGGBB` premultiplied pixels.
pub fn render(
    caption: &Caption,
    look: &Look,
    width: i32,
    unlocked: bool,
) -> Option<(u32, u32, Vec<u32>)> {
    let caption = shown(caption, look, unlocked)?;
    let mut painter = Painter::new(16)?;
    let height = painter.paint(&caption, look, 96, width, unlocked)?;
    let stride = painter.bitmap.width as usize;
    let canvas = painter.bitmap.canvas();
    let pixels = canvas.pixels.chunks(stride).take(height as usize);
    Some((
        width as u32,
        height as u32,
        pixels
            .flat_map(|row| &row[..width as usize])
            .copied()
            .collect(),
    ))
}
