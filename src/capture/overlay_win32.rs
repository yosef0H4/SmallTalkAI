//! The Windows tooltip window for dictation and reading feedback.
//!
//! One thread owns a click-through layered window. `UpdateLayeredWindow` hands
//! the compositor position, size and pixels in one step, so nothing flickers
//! and no paint messages are involved. While hidden the thread waits without a
//! timeout. Written from Microsoft's Win32 documentation.

use super::overlay_model::{windows_tooltip_text, OverlayCommand, OverlayContent, OverlayView};
use super::overlay_panel::{
    layout, palette, place, Canvas, MeasureText, Panel, Rect, Repaint, Shown, TextRole,
};
use super::PreviewImage;
use crate::config::UiTheme;
use anyhow::{Context, Result};
use reader_core::local_ipc::{WINDOWS_PICKER_CLASS, WINDOWS_TOOLTIP_PROPERTY};
use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    mpsc::{self, Receiver, Sender, TryRecvError},
    Arc,
};
use std::time::{Duration, Instant};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: *const u16 = w!("SmallTalkAITooltip");
/// At most about 30 updates per second while recording or following the pointer.
const FRAME: Duration = Duration::from_millis(33);
/// Pointer check while the tooltip is still and has no live bars.
const RESTING: Duration = Duration::from_millis(100);
const HOLD_CHECK: Duration = Duration::from_millis(50);
const KEEP_ON_TOP: Duration = Duration::from_secs(1);
const FREE_AFTER: Duration = Duration::from_secs(10);
/// The region picker hides tooltips, then may need this long to open its window.
const PICKER_GRACE: Duration = Duration::from_millis(600);

/// An auto-reset event.
#[derive(Debug)]
pub(crate) struct Event(pub HANDLE);
// SAFETY: event handles may be signalled and waited on from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    pub fn new(name: Option<&str>) -> Result<Self> {
        let name = name.map(wide);
        let name = name.as_ref().map_or(null(), |name| name.as_ptr());
        let handle = unsafe { CreateEventW(null(), 0, 0, name) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error()).context("creating overlay event");
        }
        Ok(Self(handle))
    }
    pub fn set(&self) {
        unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[derive(Debug)]
struct Channel {
    commands: Option<Sender<OverlayCommand>>,
    wake: Arc<Event>,
}

impl Drop for Channel {
    fn drop(&mut self) {
        // Disconnect first, so the woken thread sees the closed channel.
        self.commands = None;
        self.wake.set();
    }
}

#[derive(Debug, Clone)]
pub struct OverlayHandle {
    channel: Arc<Channel>,
    waveform: Arc<AtomicU32>,
}

impl OverlayHandle {
    /// The dictation tooltip. It also shows the shortcut list while the
    /// "Show shortcuts" key is held.
    pub fn spawn() -> Result<Self> {
        let id = crate::config::app_instance_id();
        Self::start(Some(ShortcutHold {
            wake: Event::new(Some(&format!("Local\\SmallTalkAIShortcutWake-{id}")))?,
            window_title: wide(&format!("SmallTalkAIShortcutHold-{id}")),
        }))
    }

    /// Reading progress and one-off notices beside the dictation tooltip.
    pub fn spawn_reader() -> Result<Self> {
        Self::start(None)
    }

    fn start(hold: Option<ShortcutHold>) -> Result<Self> {
        let wake = Arc::new(Event::new(None)?);
        let waveform = Arc::new(AtomicU32::new(0));
        let (commands, receiver) = mpsc::channel();
        let (ready_tx, ready) = mpsc::channel();
        let (thread_wake, thread_waveform) = (Arc::clone(&wake), Arc::clone(&waveform));
        std::thread::Builder::new()
            .name("smalltalkai-overlay".into())
            .stack_size(256 * 1024)
            .spawn(move || match Tooltip::create(thread_waveform, hold) {
                Ok(tooltip) => {
                    let _ = ready_tx.send(Ok(()));
                    tooltip.run(&receiver, &thread_wake);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            })
            .context("starting overlay thread")?;
        ready.recv().context("overlay thread stopped")??;
        Ok(Self {
            channel: Arc::new(Channel {
                commands: Some(commands),
                wake,
            }),
            waveform,
        })
    }

    pub(super) fn send(&self, command: OverlayCommand) {
        if let Some(commands) = &self.channel.commands {
            let _ = commands.send(command);
            self.channel.wake.set();
        }
    }

    pub fn set_theme(&self, theme: UiTheme) {
        self.send(OverlayCommand::SetTheme(theme));
    }

    pub fn waveform_cell(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.waveform)
    }

    /// Time callers spend handing a command to the overlay thread.
    pub fn benchmark_latency(&self, iterations: usize) -> Vec<Duration> {
        (0..iterations)
            .map(|_| {
                let started = Instant::now();
                self.clear_notice();
                started.elapsed()
            })
            .collect()
    }
}

/// The shell owns the keyboard hook. While "Show shortcuts" is held it keeps
/// a tick-count deadline in a property of a hidden window, and signals the
/// event when the hold starts. A stalled shell lets the deadline pass.
struct ShortcutHold {
    wake: Event,
    window_title: Vec<u16>,
}

impl ShortcutHold {
    fn held(&self) -> bool {
        let deadline = unsafe {
            let window = FindWindowW(null(), self.window_title.as_ptr());
            if window.is_null() {
                return false;
            }
            GetPropW(window, w!("SmallTalkAIShortcutHold")) as usize as u32
        };
        deadline != 0 && deadline.wrapping_sub(unsafe { GetTickCount() }) as i32 > 0
    }
}

// Set by the window procedure, handled by the thread's loop.
const HIDDEN_BY_OTHERS: u32 = 1;
const DISPLAY_CHANGED: u32 = 2;
const COLORS_CHANGED: u32 = 4;
thread_local! {
    static SIGNALS: Cell<u32> = const { Cell::new(0) };
    static HIDING: Cell<bool> = const { Cell::new(false) };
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
        WM_NCHITTEST => return HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        // No accessible content, and closing is up to the owner.
        WM_GETOBJECT | WM_CLOSE => return 0,
        WM_SHOWWINDOW if wparam == 0 && !HIDING.with(Cell::get) => signal(HIDDEN_BY_OTHERS),
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            signal(DISPLAY_CHANGED);
            return 0;
        }
        WM_SETTINGCHANGE => signal(DISPLAY_CHANGED | COLORS_CHANGED),
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

fn system_uses_dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut light).cast(),
            &mut size,
        )
    };
    status == 0 && light == 0
}

/// Text fonts for one DPI.
struct Fonts {
    dpi: u32,
    body: HFONT,
    icons: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        // Tahoma covers Latin, Cyrillic and Arabic; GDI links other scripts.
        let font = |name: *const u16, quality: u8| unsafe {
            CreateFontW(
                -((13 * dpi as i32 + 48) / 96),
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
                quality as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                name,
            )
        };
        Self {
            dpi,
            body: font(w!("Tahoma"), DEFAULT_QUALITY),
            icons: font(w!("Segoe UI Emoji"), ANTIALIASED_QUALITY),
        }
    }

    fn get(&self, role: TextRole) -> HFONT {
        match role {
            TextRole::Body | TextRole::ShortcutKeys => self.body,
            TextRole::ShortcutIcon => self.icons,
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.body);
            DeleteObject(self.icons);
        }
    }
}

/// Pixels GDI can draw on, kept between frames and replaced only by a larger bitmap.
pub(crate) struct Bitmap {
    pub dc: HDC,
    initial: HGDIOBJ,
    bitmap: HBITMAP,
    bits: *mut u32,
    pub width: i32,
    height: i32,
}

impl Bitmap {
    pub fn new() -> Option<Self> {
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return None;
        }
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        Some(Self {
            dc,
            initial: null_mut(),
            bitmap: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
        })
    }

    fn drop_bitmap(&mut self) {
        if !self.bitmap.is_null() {
            unsafe {
                SelectObject(self.dc, self.initial);
                DeleteObject(self.bitmap);
            }
            self.bitmap = null_mut();
            (self.width, self.height) = (0, 0);
        }
    }

    pub fn reserve(&mut self, width: i32, height: i32) -> bool {
        if width <= self.width && height <= self.height {
            return true;
        }
        let (width, height) = (width.max(self.width), height.max(self.height));
        self.drop_bitmap();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height: the first row is at the top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let bitmap =
            unsafe { CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            return false;
        }
        self.initial = unsafe { SelectObject(self.dc, bitmap) };
        self.bitmap = bitmap;
        self.bits = bits.cast();
        (self.width, self.height) = (width, height);
        true
    }

    pub fn canvas(&mut self) -> Canvas<'_> {
        // GDI batches text; finish it before touching the same pixels.
        unsafe { GdiFlush() };
        let length = (self.width * self.height) as usize;
        Canvas {
            // SAFETY: the selected DIB section owns exactly this many pixels.
            pixels: unsafe { std::slice::from_raw_parts_mut(self.bits, length) },
            stride: self.width as usize,
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        self.drop_bitmap();
        unsafe { DeleteDC(self.dc) };
    }
}

struct Surface {
    bitmap: Bitmap,
    // After the bitmap: fonts are freed after the context that selected them.
    fonts: Fonts,
}

impl Surface {
    fn new(dpi: u32) -> Option<Self> {
        Some(Self {
            bitmap: Bitmap::new()?,
            fonts: Fonts::new(dpi),
        })
    }

    fn text(&mut self, text: &str, role: TextRole, rect: &mut RECT, flags: u32) {
        let text: Vec<u16> = windows_tooltip_text(text).encode_utf16().collect();
        let wrap = match role {
            TextRole::Body => DT_WORDBREAK | DT_EDITCONTROL,
            _ => DT_SINGLELINE | DT_NOCLIP,
        };
        unsafe {
            SelectObject(self.bitmap.dc, self.fonts.get(role));
            DrawTextW(
                self.bitmap.dc,
                text.as_ptr(),
                text.len() as i32,
                rect,
                flags | wrap | DT_NOPREFIX,
            );
        }
    }

    /// Lays out and draws everything for `view`.
    fn draw(
        &mut self,
        view: &OverlayView,
        dpi: u32,
        waveform: u32,
        available: (i32, i32),
    ) -> Option<Panel> {
        if self.fonts.dpi != dpi {
            // A selected font cannot be deleted.
            unsafe { SelectObject(self.bitmap.dc, GetStockObject(SYSTEM_FONT)) };
            self.fonts = Fonts::new(dpi);
        }
        let panel = layout(view, dpi, available, self);
        if !self.bitmap.reserve(panel.width, panel.height) {
            return None;
        }
        self.bitmap.canvas().paint_frame(&panel);
        let ink = palette(panel.look).ink;
        for item in &panel.text {
            // GDI draws emoji in one colour; the record dot keeps its red.
            let (text, color) = match item.text.as_str() {
                "🔴" => ("⚫", palette(panel.look).error),
                text => (text, ink),
            };
            // COLORREF is 0x00BBGGRR.
            unsafe { SetTextColor(self.bitmap.dc, color.swap_bytes() >> 8) };
            let direction = if panel.right_to_left && item.role == TextRole::Body {
                DT_RTLREADING | DT_RIGHT
            } else {
                DT_LEFT
            };
            let mut rect = RECT {
                left: item.rect.x,
                top: item.rect.y,
                right: item.rect.right(),
                bottom: item.rect.bottom().min(panel.height - 2),
            };
            self.text(text, item.role, &mut rect, direction);
        }
        self.bitmap.canvas().paint_bars(&panel, waveform);
        Some(panel)
    }
}

impl MeasureText for Surface {
    fn measure(&mut self, text: &str, role: TextRole, max_width: i32) -> (i32, i32) {
        let mut rect = RECT {
            right: max_width,
            ..Default::default()
        };
        self.text(text, role, &mut rect, DT_CALCRECT);
        (rect.right, rect.bottom)
    }
}

/// Renders without a window, for tests and screenshots.
pub(super) fn render_preview(view: &OverlayView, dpi: u32, waveform: u32) -> Option<PreviewImage> {
    let mut surface = Surface::new(dpi)?;
    let panel = surface.draw(view, dpi, waveform, (4096, 4096))?;
    let width = surface.bitmap.width as usize;
    let canvas = surface.bitmap.canvas();
    Some(PreviewImage {
        width: panel.width as u32,
        height: panel.height as u32,
        pixels: canvas
            .pixels
            .chunks(width)
            .take(panel.height as usize)
            .flat_map(|row| &row[..panel.width as usize])
            // DrawText leaves the unused fourth byte at zero.
            .map(|pixel| pixel | 0xff00_0000)
            .collect(),
    })
}

/// Pointer, work area and scale of the monitor under it.
#[derive(Clone, Copy)]
struct Spot {
    pointer: (i32, i32),
    work: Rect,
    dpi: u32,
}

impl Spot {
    fn at(pointer: POINT) -> Self {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut dpi_y) = (96, 96);
        unsafe {
            let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0 {
                dpi = 96;
            }
        }
        let work = info.rcWork;
        Self {
            pointer: (pointer.x, pointer.y),
            work: Rect {
                x: work.left,
                y: work.top,
                width: work.right - work.left,
                height: work.bottom - work.top,
            },
            dpi: dpi.max(48),
        }
    }
}

struct Tooltip {
    window: HWND,
    waveform: Arc<AtomicU32>,
    hold: Option<ShortcutHold>,
    held: bool,
    content: OverlayContent,
    view: OverlayView,
    view_changed: bool,
    shown: Shown,
    surface: Option<Surface>,
    panel: Panel,
    position: (i32, i32),
    spot: Option<Spot>,
    visible: bool,
    /// Another process hid the window; keep out of its way.
    hidden_by_others: Option<Instant>,
    hidden_since: Instant,
    pointer_moved: Instant,
    raised: Instant,
    last_frame: Instant,
    next_frame: Instant,
}

impl Tooltip {
    fn create(waveform: Arc<AtomicU32>, hold: Option<ShortcutHold>) -> Result<Self> {
        let window = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            // A second overlay in this process finds the class registered.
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
            return Err(std::io::Error::last_os_error()).context("creating overlay window");
        }
        // The region picker finds and hides tooltips by this property.
        unsafe { SetPropW(window, WINDOWS_TOOLTIP_PROPERTY, 1 as HANDLE) };
        let mut content = OverlayContent::default();
        let now = Instant::now();
        content.apply(OverlayCommand::SystemDark(system_uses_dark()), now);
        let held = hold.as_ref().is_some_and(ShortcutHold::held);
        Ok(Self {
            window,
            waveform,
            hold,
            held,
            view: content.view(held),
            content,
            view_changed: true,
            shown: Shown::default(),
            surface: None,
            panel: Panel::default(),
            position: (0, 0),
            spot: None,
            visible: false,
            hidden_by_others: None,
            hidden_since: now,
            pointer_moved: now,
            raised: now,
            last_frame: now,
            next_frame: now,
        })
    }

    fn run(mut self, commands: &Receiver<OverlayCommand>, wake: &Event) {
        let mut handles = vec![wake.0];
        handles.extend(self.hold.as_ref().map(|hold| hold.wake.0));
        loop {
            let timeout = self.next_wake(Instant::now());
            let hold_signalled = unsafe {
                let woken = MsgWaitForMultipleObjectsEx(
                    handles.len() as u32,
                    handles.as_ptr(),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                let mut message = MSG::default();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
                self.hold.is_some() && woken == WAIT_OBJECT_0 + 1
            };
            let now = Instant::now();
            loop {
                match commands.try_recv() {
                    Ok(command) => {
                        self.content.apply(command, now);
                        self.view_changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            self.refresh(now, hold_signalled);
        }
    }

    /// Milliseconds until something can change without an event.
    fn next_wake(&self, now: Instant) -> u32 {
        let mut next: Option<Instant> = None;
        let mut at = |time: Instant| next = Some(next.map_or(time, |next| next.min(time)));
        if self.visible {
            at(self.next_frame);
        } else if self.hidden_by_others.is_some() {
            at(now + RESTING);
        } else if self.surface.is_some() {
            at(self.hidden_since + FREE_AFTER);
        }
        if self.held {
            at(now + HOLD_CHECK);
        }
        if let Some(deadline) = self.content.notice_deadline() {
            at(deadline);
        }
        next.map_or(INFINITE, |next| {
            next.saturating_duration_since(now)
                .as_micros()
                .div_ceil(1000) as u32
        })
    }

    fn refresh(&mut self, now: Instant, hold_signalled: bool) {
        let signals = SIGNALS.with(|signals| signals.replace(0));
        if signals & COLORS_CHANGED != 0 && self.content.follows_system_theme() {
            let dark = OverlayCommand::SystemDark(system_uses_dark());
            self.content.apply(dark, now);
            self.view_changed = true;
        }
        if signals & DISPLAY_CHANGED != 0 {
            self.spot = None;
            self.next_frame = now;
        }
        if signals & HIDDEN_BY_OTHERS != 0 && self.visible {
            self.visible = false;
            self.hidden_since = now;
            self.hidden_by_others = Some(now);
        }
        let held =
            (self.held || hold_signalled) && self.hold.as_ref().is_some_and(ShortcutHold::held);
        let expired = self.content.expire_notice(now);
        if self.view_changed || expired || held != self.held {
            self.held = held;
            self.view_changed = false;
            self.view = self.content.view(held);
        }
        if self.view.is_empty() {
            self.hide(now);
            if self.hidden_since + FREE_AFTER <= now {
                self.surface = None;
            }
            return;
        }
        if let Some(since) = self.hidden_by_others {
            let picker = unsafe { FindWindowW(WINDOWS_PICKER_CLASS, null()) };
            if !picker.is_null() || now < since + PICKER_GRACE {
                return;
            }
            self.hidden_by_others = None;
        }
        // The first appearance is immediate; later changes share one frame rate.
        if self.shown.differs(&self.view) {
            self.next_frame = self.next_frame.min(self.last_frame + FRAME);
        }
        if !self.visible || now >= self.next_frame {
            self.present(now);
            self.last_frame = now;
            let pace = if self.view.bars.is_some() || now < self.pointer_moved + 10 * FRAME {
                FRAME
            } else {
                RESTING
            };
            self.next_frame += pace;
            if self.next_frame <= now {
                self.next_frame = now + pace;
            }
        }
    }

    fn present(&mut self, now: Instant) {
        let mut pointer = POINT::default();
        // Fails while a secure desktop is active; stay where we are then.
        let located = unsafe { GetCursorPos(&mut pointer) } != 0;
        let spot = match self.spot {
            Some(spot) if !located || spot.pointer == (pointer.x, pointer.y) => spot,
            _ => {
                self.pointer_moved = now;
                *self.spot.insert(Spot::at(pointer))
            }
        };
        let waveform = self.waveform.load(Ordering::Relaxed);
        let repaint = self.shown.update(&self.view, spot.dpi, waveform);
        let drawn = match repaint {
            Repaint::Nothing => true,
            Repaint::Bars => self.draw_bars(waveform),
            Repaint::Everything => self.draw_all(spot, waveform),
        };
        if !drawn {
            // Out of memory or GDI objects: start afresh on the next frame.
            self.shown.clear();
            self.surface = None;
            return;
        }
        let size = (self.panel.width, self.panel.height);
        let position = place(spot.pointer, size, spot.work, spot.dpi);
        let moved = position != self.position;
        self.position = position;
        if repaint != Repaint::Nothing {
            let area = match repaint {
                Repaint::Bars => self.panel.bars,
                _ => None,
            };
            if !self.update_window(area) {
                self.shown.clear();
                return;
            }
        }
        // Raise above windows that became topmost later, such as a fullscreen
        // game, but do not fight over it.
        let raise =
            !self.visible || repaint == Repaint::Everything || { self.raised + KEEP_ON_TOP <= now };
        if raise || (moved && repaint == Repaint::Nothing) {
            self.raised = if raise { now } else { self.raised };
            unsafe {
                SetWindowPos(
                    self.window,
                    HWND_TOPMOST,
                    position.0,
                    position.1,
                    0,
                    0,
                    SWP_NOSIZE
                        | SWP_NOACTIVATE
                        | SWP_NOOWNERZORDER
                        | SWP_NOREDRAW
                        | SWP_NOSENDCHANGING
                        | if self.visible { 0 } else { SWP_SHOWWINDOW },
                )
            };
        }
        self.visible = true;
    }

    fn draw_all(&mut self, spot: Spot, waveform: u32) -> bool {
        if self.surface.is_none() {
            self.surface = Surface::new(spot.dpi);
        }
        let available = (spot.work.width, spot.work.height);
        let panel = self
            .surface
            .as_mut()
            .and_then(|surface| surface.draw(&self.view, spot.dpi, waveform, available));
        let Some(panel) = panel else { return false };
        self.panel = panel;
        true
    }

    fn draw_bars(&mut self, waveform: u32) -> bool {
        let Some(surface) = &mut self.surface else {
            return false;
        };
        surface.bitmap.canvas().paint_bars(&self.panel, waveform);
        true
    }

    /// Position, size and pixels change together; `area` limits the copy.
    fn update_window(&self, area: Option<Rect>) -> bool {
        let Some(surface) = &self.surface else {
            return false;
        };
        let position = POINT {
            x: self.position.0,
            y: self.position.1,
        };
        let size = SIZE {
            cx: self.panel.width,
            cy: self.panel.height,
        };
        let source = POINT::default();
        let dirty = area.map(|area| RECT {
            left: area.x,
            top: area.y,
            right: area.right(),
            bottom: area.bottom(),
        });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: null_mut(),
            pptDst: &position,
            psize: &size,
            hdcSrc: surface.bitmap.dc,
            pptSrc: &source,
            crKey: 0,
            pblend: null(),
            dwFlags: ULW_OPAQUE,
            prcDirty: dirty.as_ref().map_or(null(), |dirty| dirty),
        };
        unsafe {
            GdiFlush();
            UpdateLayeredWindowIndirect(self.window, &info) != 0
        }
    }

    fn hide(&mut self, now: Instant) {
        self.hidden_by_others = None;
        if self.visible {
            self.visible = false;
            self.hidden_since = now;
            self.shown.clear();
            self.spot = None;
            HIDING.with(|hiding| hiding.set(true));
            unsafe { ShowWindow(self.window, SW_HIDE) };
            HIDING.with(|hiding| hiding.set(false));
        }
    }
}

impl Drop for Tooltip {
    fn drop(&mut self) {
        unsafe {
            RemovePropW(self.window, WINDOWS_TOOLTIP_PROPERTY);
            DestroyWindow(self.window);
        }
    }
}
