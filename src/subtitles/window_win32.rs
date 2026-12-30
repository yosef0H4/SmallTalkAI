//! The subtitles on Windows: a layered window that lets every click through, and a second one
//! with the buttons to move, resize and lock it. The buttons are there while the pointer is on
//! the subtitles. Both never take the keyboard, and sleep until something changes.
use super::live::Caption;
use super::panel::{
    explains, finish, height_of, padding, shown, text_width, Grab, Handles, Look, Part, Place,
    Touched, BUTTON, SETTLED_MASK, UNSURE_MASK,
};
use super::rows::{Rows, Slide};
use crate::capture::overlay::{Bitmap, Event};
use anyhow::{Context, Result};
use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: *const u16 = w!("SmallTalkAISubtitles");

enum Command {
    Show(Caption),
    Look(Look),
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
}

/// How often to look where the pointer is, while there are subtitles that it can reach.
const LOOK_AGAIN: u32 = 120;
/// The buttons leave when the pointer rests, as somebody is reading then.
const RESTS: Duration = Duration::from_secs(2);

// Set by the window procedure, handled by the thread's loop.
const PRESSED: u32 = 1;
const POINTED: u32 = 2;
const RELEASED: u32 = 4;
const SCREEN_CHANGED: u32 = 8;
thread_local! {
    static SIGNALS: Cell<u32> = const { Cell::new(0) };
    static HANDLES: Cell<Handles> = const { Cell::new(Handles::NONE) };
    /// The button that was pressed, and where. By now the pointer may be somewhere else.
    static PRESS: Cell<Option<(Part, (i32, i32))>> = const { Cell::new(None) };
}
fn signal(flag: u32) {
    SIGNALS.with(|signals| signals.set(signals.get() | flag));
}
fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}
/// The button at a place on the screen. Only the window with the buttons gets here.
fn button_at(window: HWND, at: (i32, i32)) -> Option<Part> {
    let mut area = RECT::default();
    unsafe { GetWindowRect(window, &mut area) };
    let handles = HANDLES.with(Cell::get);
    let bounds = handles.bounds();
    handles.at(at.0 - area.left + bounds.0, at.1 - area.top + bounds.1)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SETCURSOR => {
            let cursor = match button_at(window, pointer()) {
                Some(Part::Move) => IDC_SIZEALL,
                Some(Part::Resize) => IDC_SIZENWSE,
                _ => IDC_HAND,
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            return 1;
        }
        WM_LBUTTONDOWN => {
            let mut at = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            ClientToScreen(window, &mut at);
            let at = (at.x, at.y);
            PRESS.with(|press| press.set(button_at(window, at).map(|part| (part, at))));
            SetCapture(window);
            signal(PRESSED);
            return 0;
        }
        WM_MOUSEMOVE => signal(POINTED),
        WM_LBUTTONUP => {
            ReleaseCapture();
            return 0;
        }
        // Also when something else took the pointer away.
        WM_CAPTURECHANGED => signal(RELEASED),
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_GETOBJECT | WM_CLOSE => return 0,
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
    line_height: i32,
    rows: Rows,
    slide: Slide,
    /// How high the picture is, and how much of that is above the box, for a line that leaves it.
    height: i32,
    above: i32,
}
impl Painter {
    fn new(height: i32) -> Option<Self> {
        Some(Self {
            bitmap: Bitmap::new()?,
            font: Font::new(height),
            line_height: 1,
            rows: Rows::default(),
            slide: Slide::default(),
            height: 0,
            above: 0,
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
    /// Draws at `width`.
    fn paint(
        &mut self,
        caption: &Caption,
        look: &Look,
        dpi: u32,
        width: i32,
        held: bool,
    ) -> Option<()> {
        self.select((look.text_size * dpi / 72) as i32);
        let mut metrics = TEXTMETRICW::default();
        unsafe { GetTextMetricsW(self.bitmap.dc, &mut metrics) };
        let line_height = metrics.tmHeight.max(1);
        let (pad_x, pad_y) = padding(line_height);
        self.line_height = line_height;
        let room = text_width(width, line_height);
        let mut rows = std::mem::take(&mut self.rows);
        let up = rows.update(caption, room, look.lines, |text| self.width(text));
        if held {
            self.slide.stop();
        } else if up > 0 && moves() {
            self.slide.start();
        }
        let above = usize::from(self.slide.runs());
        let lines = rows.newest(look.lines + above, |text| self.width(text));
        self.rows = rows;
        let above = lines.len().saturating_sub(look.lines) as i32 * line_height;
        let count = if held { look.lines } else { lines.len() }.max(1);
        let height = height_of(count, line_height);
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
            line_height,
            held,
        );
        (self.height, self.above) = (height, above);
        Some(())
    }
}
/// Whether the user lets windows move.
fn moves() -> bool {
    let mut moves = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::from_mut(&mut moves).cast(),
            0,
        );
    }
    moves != 0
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

fn create_window(extra: u32) -> Result<HWND> {
    let window = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | extra,
            CLASS_NAME,
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if window.is_null() {
        return Err(std::io::Error::last_os_error()).context("creating the subtitle window");
    }
    Ok(window)
}

/// Shows the part of a picture that begins at `from`.
fn draw(window: HWND, bitmap: &Bitmap, at: (i32, i32), size: (i32, i32), from: i32) {
    let position = POINT { x: at.0, y: at.1 };
    let size = SIZE {
        cx: size.0,
        cy: size.1,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        GdiFlush();
        UpdateLayeredWindow(
            window,
            null_mut(),
            &position,
            &size,
            bitmap.dc,
            &POINT { x: 0, y: from },
            0,
            &blend,
            ULW_ALPHA,
        );
    }
}
/// Puts a window above everything, also above what became topmost later, such as a game.
fn raise(window: HWND) {
    unsafe {
        SetWindowPos(
            window,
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
}

struct Shown {
    window: HWND,
    /// Only the buttons. Clicks go through where nothing is drawn.
    buttons: HWND,
    look: Look,
    caption: Caption,
    /// The pointer moves over the subtitles, so they show their buttons.
    held: bool,
    /// Where the pointer was last, and since when.
    rest: ((i32, i32), Instant),
    grab: Option<Grab>,
    screen: Screen,
    painter: Option<Painter>,
    visible: bool,
    /// Left edge, lower edge and width of the room for all lines, in pixels of the screen.
    at: (i32, i32, i32),
    /// Upper left corner of the box, and its size. It has only the lines that there are.
    area: ((i32, i32), (i32, i32)),
}
impl Shown {
    fn create(look: Look) -> Result<Self> {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            RegisterClassW(&class);
        }
        Ok(Self {
            window: create_window(WS_EX_TRANSPARENT)?,
            buttons: create_window(0)?,
            look,
            caption: Caption::default(),
            held: false,
            rest: ((0, 0), Instant::now()),
            grab: None,
            screen: Screen::main(),
            painter: None,
            visible: false,
            at: (0, 0, 0),
            area: ((0, 0), (0, 0)),
        })
    }

    fn run(mut self, commands: &Receiver<Command>, wake: &Event, touched: impl Fn(Touched)) {
        loop {
            // The words let the pointer through, so nobody tells when it is on them.
            let slides = self.painter.as_ref().is_some_and(|one| one.above > 0);
            let wait = if slides {
                0
            } else if self.visible && !self.look.locked {
                LOOK_AGAIN
            } else {
                INFINITE
            };
            unsafe {
                MsgWaitForMultipleObjectsEx(1, &wake.0, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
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
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
                changed = true;
            }
            let signals = SIGNALS.with(|signals| signals.replace(0));
            if signals & PRESSED != 0 {
                match PRESS.with(Cell::take) {
                    Some((Part::Lock, _)) => {
                        self.look.locked = true;
                        touched(Touched::Locked);
                        changed = true;
                    }
                    Some((part, at)) => {
                        self.grab = Some(Grab {
                            part,
                            from: self.on_screen(at),
                            at: self.at,
                            height: self.full(),
                        })
                    }
                    None => {}
                }
            }
            if signals & (POINTED | RELEASED) != 0 {
                changed |= self.drag();
            }
            if signals & RELEASED != 0 && self.grab.take().is_some() {
                let (left, bottom, width) = self.at;
                self.look.place = Place::of(left, bottom, width, self.screen.size());
                touched(Touched::Moved(self.look.place, self.look.lines));
                changed = true;
            }
            if signals & SCREEN_CHANGED != 0 {
                self.screen = Screen::main();
                changed = true;
            }
            // At the end once more, without the line that left.
            changed |= slides && self.painter.as_ref().is_some_and(|one| !one.slide.runs());
            let held = self.is_held();
            changed |= std::mem::replace(&mut self.held, held) != held;
            if changed {
                self.present();
            } else if slides {
                self.slide();
            }
            if slides {
                // Until the screen showed it.
                unsafe { DwmFlush() };
            }
        }
    }
    /// How high the box is with all lines.
    fn full(&self) -> i32 {
        let line_height = self.painter.as_ref().map_or(1, |one| one.line_height);
        height_of(self.look.lines, line_height)
    }
    fn slide(&mut self) {
        let Some(painter) = &mut self.painter else {
            return;
        };
        let (at, size) = self.area;
        let from = painter.above - painter.slide.left(painter.above);
        let at = (at.0 + self.screen.area.left, at.1 + self.screen.area.top);
        draw(self.window, &painter.bitmap, at, size, from);
    }

    fn on_screen(&self, at: (i32, i32)) -> (i32, i32) {
        (at.0 - self.screen.area.left, at.1 - self.screen.area.top)
    }

    fn side(&self) -> i32 {
        BUTTON * self.screen.dpi as i32 / 96
    }

    fn is_held(&mut self) -> bool {
        if self.look.locked || !self.visible && self.caption.is_empty() {
            return false;
        }
        if self.grab.is_some() || explains(&self.caption, &self.look) {
            return true;
        }
        let at = pointer();
        if at != self.rest.0 {
            self.rest = (at, Instant::now());
        } else if self.rest.1.elapsed() > RESTS {
            return false;
        }
        let (x, y) = self.on_screen(at);
        let ((left, top), (width, height)) = self.area;
        // The buttons are around the words, so the pointer needs a way to them.
        let near = self.side();
        self.visible
            && (left - near..left + width + near).contains(&x)
            && (top - near..top + height + near).contains(&y)
    }

    /// Follows the pointer with the button that is held.
    fn drag(&mut self) -> bool {
        let Some(grab) = self.grab else { return false };
        let mut to = pointer();
        if grab.part == Part::Move {
            // It may go to another screen, which it then belongs to.
            let screen = Screen::of(unsafe {
                MonitorFromPoint(POINT { x: to.0, y: to.1 }, MONITOR_DEFAULTTONEAREST)
            });
            let (old, new) = (self.screen.area, screen.area);
            if (old.left, old.top) != (new.left, new.top) {
                let grab = self.grab.as_mut().expect("the grab was just there");
                let moved = (new.left - old.left, new.top - old.top);
                grab.from = (grab.from.0 - moved.0, grab.from.1 - moved.1);
                grab.at = (grab.at.0 - moved.0, grab.at.1 - moved.1, grab.at.2);
                self.screen = screen;
            }
        }
        to = self.on_screen(to);
        let line_height = self.painter.as_ref().map_or(1, |one| one.line_height);
        let grab = self.grab.expect("the grab was just there");
        (self.at, self.look.lines) =
            grab.moved(to, self.look.lines, line_height, self.screen.size());
        true
    }

    fn present(&mut self) {
        let Some(caption) = shown(&self.caption, &self.look, self.held) else {
            if std::mem::take(&mut self.visible) {
                unsafe {
                    ShowWindow(self.window, SW_HIDE);
                    ShowWindow(self.buttons, SW_HIDE);
                }
                self.painter = None;
            }
            return;
        };
        if self.grab.is_none() {
            self.at = self.look.place.on(self.screen.size());
        }
        let (left, bottom, width) = self.at;
        if self.painter.is_none() {
            self.painter = Painter::new(16);
        }
        let Some(painter) = &mut self.painter else {
            return;
        };
        let resized = self.grab.is_some_and(|grab| grab.part == Part::Resize);
        let painted = painter.paint(&caption, &self.look, self.screen.dpi, width, resized);
        let height = painter.height - painter.above;
        if painted.is_none() {
            self.painter = None;
            return;
        }
        // The first line has its place from the start, so the next ones do not move it.
        let top = (bottom - self.full()).max(0);
        self.area = ((left, top), (width, height));
        self.slide();
        raise(self.window);
        self.visible = true;
        if self.held {
            self.show_buttons(self.area.0, self.area.1);
        } else {
            unsafe { ShowWindow(self.buttons, SW_HIDE) };
        }
    }

    fn show_buttons(&self, at: (i32, i32), size: (i32, i32)) {
        let handles = Handles::new(at, size, self.side(), self.screen.size());
        HANDLES.with(|current| current.set(handles));
        let bounds = handles.bounds();
        let size = (bounds.2 - bounds.0, bounds.3 - bounds.1);
        let Some(mut bitmap) = Bitmap::new() else {
            return;
        };
        if !bitmap.reserve(size.0, size.1) {
            return;
        }
        let canvas = bitmap.canvas();
        canvas.pixels.fill(0);
        handles.draw(canvas.pixels, canvas.stride);
        let area = self.screen.area;
        let at = (at.0 + bounds.0 + area.left, at.1 + bounds.1 + area.top);
        draw(self.buttons, &bitmap, at, size, 0);
        raise(self.buttons);
    }
}
impl Drop for Shown {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.buttons);
            DestroyWindow(self.window);
        }
    }
}

/// Draws without a window: width, height and `0xAARRGGBB` premultiplied pixels. It is as high as
/// all lines, and nothing is where there are none yet.
pub fn render(
    rows: &mut Rows,
    caption: &Caption,
    look: &Look,
    width: i32,
    held: bool,
) -> Option<(u32, u32, Vec<u32>)> {
    let caption = shown(caption, look, held)?;
    let mut painter = Painter::new(16)?;
    std::mem::swap(rows, &mut painter.rows);
    let painted = painter.paint(&caption, look, 96, width, held);
    std::mem::swap(rows, &mut painter.rows);
    painted?;
    let (height, above) = (painter.height, painter.above);
    let full = height_of(look.lines, painter.line_height);
    let stride = painter.bitmap.width as usize;
    let canvas = painter.bitmap.canvas();
    let lines = canvas.pixels.chunks(stride).take(height as usize);
    let lines = lines.skip(above as usize);
    let mut pixels: Vec<u32> = lines
        .flat_map(|row| &row[..width as usize])
        .copied()
        .collect();
    pixels.resize((width * full) as usize, 0);
    Some((width as u32, full as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_left_is_gone_after_the_slide() {
        let look = Look {
            lines: 2,
            ..Look::new(&Default::default(), "")
        };
        let paint = |painter: &mut Painter, settled: &str| {
            let caption = Caption {
                settled: settled.into(),
                unsure: String::new(),
            };
            painter.paint(&caption, &look, 96, 600, false).unwrap();
            let size = 600 * painter.height as usize;
            painter.bitmap.canvas().pixels[..size].to_vec()
        };
        let mut painter = Painter::new(16).unwrap();
        paint(&mut painter, "going\ntwo");
        paint(&mut painter, "going\ntwo\nthree");
        if !moves() {
            return assert_eq!(painter.above, 0);
        }
        assert_eq!(painter.above, painter.line_height);
        std::thread::sleep(Duration::from_millis(250));
        let after = paint(&mut painter, "going\ntwo\nthree");
        assert_eq!(painter.above, 0);
        let still = paint(&mut Painter::new(16).unwrap(), "two\nthree");
        assert!(after == still);
    }
}
