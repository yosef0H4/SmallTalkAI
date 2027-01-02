//! The dictation tooltip's look, shared by Windows and Linux: layout, colours,
//! pixel icons and voice bars. Platforms only measure and draw text, and put
//! the finished pixels on the screen.
//!
//! Everything here works on plain numbers and pixel slices, so it runs in tests
//! without a window.

use super::overlay_model::{is_shortcut_row, Look, NoticeLevel, OverlayView, BAR_COUNT};
use crate::common::{colors, dictation_waveform};
use crate::localization::Locale;

pub struct Palette {
    pub background: u32,
    pub ink: u32,
    pub outline: u32,
    pub bars: u32,
    pub error: u32,
    pub loaded: u32,
}

const ERROR_RED: u32 = 0xc9545c;
const LIGHT: Palette = Palette {
    background: 0xffffff,
    ink: colors::LIGHT.ink,
    outline: colors::LIGHT.dk,
    bars: colors::LIGHT.blue,
    error: ERROR_RED,
    loaded: colors::LOADED,
};
// The darker blue has under 3:1 contrast on this background.
const DARK: Palette = Palette {
    background: colors::DARK.face,
    ink: colors::DARK.ink,
    outline: colors::DARK.dk,
    bars: colors::DARK.thumb,
    error: ERROR_RED,
    loaded: colors::LOADED_ON_DARK,
};
const OLED: Palette = Palette {
    background: colors::OLED.face,
    ink: colors::OLED.ink,
    outline: 0x4a4858,
    bars: colors::OLED.thumb,
    error: ERROR_RED,
    loaded: colors::LOADED_ON_DARK,
};

pub fn palette(look: Look) -> &'static Palette {
    match look {
        Look::Light => &LIGHT,
        Look::Dark => &DARK,
        Look::Oled => &OLED,
    }
}

// Logical pixels at 96 DPI.
const PAD_X: i32 = 7;
const PAD_Y: i32 = 5;
const ICON: i32 = 16;
/// The app's icon has more detail than the other drawings.
const APP_ICON: i32 = 20;
const ICON_GAP: i32 = 5;
const LINE: i32 = 16;
const ROW_GAP: i32 = 4;
const COLUMN_GAP: i32 = 14;
const MAX_TEXT_WIDTH: i32 = 400;
const POINTER_GAP: (i32, i32) = (14, 20);

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

/// Lines stay whole and thin: one pixel below 200%, two below 300%.
fn hairline(dpi: u32) -> i32 {
    (dpi as i32 / 96).max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.width
    }
    pub fn bottom(self) -> i32 {
        self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRole {
    /// Wraps at the given width.
    Body,
    ShortcutIcon,
    ShortcutKeys,
}

pub trait MeasureText {
    /// Size of `text`; only `Body` wraps, at `max_width`.
    fn measure(&mut self, text: &str, role: TextRole, max_width: i32) -> (i32, i32);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextItem {
    pub text: String,
    pub role: TextRole,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    App,
    Warning,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Panel {
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub look: Look,
    pub right_to_left: bool,
    pub model_loaded: bool,
    pub bars: Option<Rect>,
    pub icons: Vec<(Icon, Rect)>,
    pub text: Vec<TextItem>,
}

/// Places the rows: bars or phase, then notice, transcript and shortcuts.
pub fn layout(
    view: &OverlayView,
    dpi: u32,
    available: (i32, i32),
    measure: &mut dyn MeasureText,
) -> Panel {
    let pad_x = px(PAD_X, dpi);
    let limit = px(MAX_TEXT_WIDTH, dpi)
        .min(available.0 - 2 * pad_x)
        .max(px(80, dpi));
    let mut rows = Rows {
        dpi,
        limit,
        line: px(LINE, dpi).max(measure.measure("X", TextRole::Body, limit).1),
        y: px(PAD_Y, dpi),
        width: 0,
        panel: Panel {
            dpi,
            look: view.look,
            right_to_left: view.locale == Locale::Ar,
            model_loaded: view.model_loaded,
            ..Default::default()
        },
        measure,
    };
    if view.bars.is_some() {
        rows.bars(&view.indicators);
    } else if !view.status.is_empty() {
        rows.paragraph(Some(Icon::App), &view.status);
    }
    if let Some((level, text)) = &view.notice {
        let mut icon = match level {
            NoticeLevel::Info => None,
            NoticeLevel::Warning => Some(Icon::Warning),
            NoticeLevel::Error => Some(Icon::Error),
        };
        // An explicit shortcut list arrives as a title followed by its rows.
        let mut body = String::new();
        let mut shortcuts = Vec::new();
        for line in text.lines() {
            if is_shortcut_row(line) {
                shortcuts.push(line);
            } else {
                if !shortcuts.is_empty() {
                    rows.message(icon.take(), &mut body, &mut shortcuts);
                }
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(line);
            }
        }
        rows.message(icon.take(), &mut body, &mut shortcuts);
    }
    if !view.transcript.is_empty() {
        rows.paragraph(None, &view.transcript);
    }
    if !view.shortcuts.is_empty() {
        rows.shortcuts(&view.shortcuts.lines().collect::<Vec<_>>());
    }
    rows.finish(pad_x, available)
}

struct Rows<'a> {
    dpi: u32,
    limit: i32,
    line: i32,
    y: i32,
    width: i32,
    panel: Panel,
    measure: &'a mut dyn MeasureText,
}

// While rows are added, `x` is the distance from the leading edge.
impl Rows<'_> {
    fn end_row(&mut self, width: i32, height: i32) {
        self.width = self.width.max(width);
        self.y += height + px(ROW_GAP, self.dpi);
    }

    fn icon(&mut self, icon: Icon) -> i32 {
        let size = px(if icon == Icon::App { APP_ICON } else { ICON }, self.dpi);
        self.panel.icons.push((
            icon,
            Rect {
                x: 0,
                y: self.y + (self.line - size) / 2,
                width: size,
                height: size,
            },
        ));
        size + px(ICON_GAP, self.dpi)
    }

    fn bars(&mut self, indicators: &str) {
        let x = self.icon(Icon::App);
        let (width, height) =
            dictation_waveform::drawing_size(BAR_COUNT, |value| px(value, self.dpi));
        let rect = Rect {
            x,
            y: self.y + (self.line - height) / 2,
            width,
            height,
        };
        self.panel.bars = Some(rect);
        let mut right = rect.right();
        let mut height = self.line;
        let indicators = indicators.trim();
        if !indicators.is_empty() {
            let x = right + px(ICON_GAP + 3, self.dpi);
            let size = self
                .measure
                .measure(indicators, TextRole::Body, self.limit - x);
            self.push_text(indicators, TextRole::Body, x, size);
            right = x + size.0;
            height = height.max(size.1);
        }
        self.end_row(right, height);
    }

    fn push_text(&mut self, text: &str, role: TextRole, x: i32, (width, height): (i32, i32)) {
        self.panel.text.push(TextItem {
            text: text.to_owned(),
            role,
            rect: Rect {
                x,
                // One line is centred on the icons; more lines grow downwards.
                y: self.y + ((self.line - height) / 2).max(0),
                width,
                height,
            },
        });
    }

    fn message(&mut self, icon: Option<Icon>, body: &mut String, shortcuts: &mut Vec<&str>) {
        if !body.is_empty() {
            self.paragraph(icon, body);
        }
        if !shortcuts.is_empty() {
            self.shortcuts(shortcuts);
        }
        body.clear();
        shortcuts.clear();
    }

    fn paragraph(&mut self, icon: Option<Icon>, text: &str) {
        let x = icon.map_or(0, |icon| self.icon(icon));
        let size = self.measure.measure(text, TextRole::Body, self.limit - x);
        self.push_text(text, TextRole::Body, x, size);
        self.end_row(x + size.0, self.line.max(size.1));
    }

    /// Icon and keycaps in aligned columns; an entry never splits.
    fn shortcuts(&mut self, rows: &[&str]) {
        let gap = px(ICON_GAP, self.dpi);
        let column_gap = px(COLUMN_GAP, self.dpi);
        let cells: Vec<_> = rows
            .iter()
            .flat_map(|row| row.split('\t'))
            .filter_map(|cell| cell.split_once(' '))
            .map(|(icon, keys)| {
                let clean = |text: &str| text.replace(['\u{2066}', '\u{2069}'], "");
                let (icon, keys) = (clean(icon), clean(keys));
                let icon_size = self.measure.measure(&icon, TextRole::ShortcutIcon, 0);
                let keys_size = self.measure.measure(&keys, TextRole::ShortcutKeys, 0);
                (icon, icon_size, keys, keys_size)
            })
            .collect();
        let icon_width = cells.iter().map(|cell| cell.1 .0).max().unwrap_or(0);
        let widest = rows.iter().map(|row| row.split('\t').count()).max();
        let mut columns = widest.unwrap_or(1).max(1);
        let widths = loop {
            let mut widths = vec![0; columns];
            for (index, cell) in cells.iter().enumerate() {
                let width = icon_width + gap + cell.3 .0;
                widths[index % columns] = width.max(widths[index % columns]);
            }
            let total = widths.iter().sum::<i32>() + column_gap * (columns as i32 - 1);
            if columns == 1 || total <= self.limit {
                break widths;
            }
            columns -= 1;
        };
        // Key order reads left to right in every language; only the block moves.
        let total = widths.iter().sum::<i32>() + column_gap * (columns as i32 - 1);
        for row in cells.chunks(columns) {
            let mut x = 0;
            let mut height = self.line;
            for ((icon, icon_size, keys, keys_size), width) in row.iter().zip(&widths) {
                let icon_x = x + (icon_width - icon_size.0) / 2;
                let keys_x = x + icon_width + gap;
                for (text, role, x, size) in [
                    (icon, TextRole::ShortcutIcon, icon_x, *icon_size),
                    (keys, TextRole::ShortcutKeys, keys_x, *keys_size),
                ] {
                    let x = if self.panel.right_to_left {
                        total - x - size.0
                    } else {
                        x
                    };
                    self.push_text(text, role, x, size);
                    height = height.max(size.1);
                }
                x += width + column_gap;
            }
            self.end_row(total, height);
            self.y -= px(2, self.dpi);
        }
        self.y += px(2, self.dpi);
    }

    fn finish(mut self, pad_x: i32, available: (i32, i32)) -> Panel {
        let bottom = self.y - px(ROW_GAP, self.dpi) + px(PAD_Y, self.dpi);
        self.panel.width = (self.width + 2 * pad_x).min(available.0);
        self.panel.height = bottom.min(available.1);
        let (panel_width, mirrored) = (self.panel.width, self.panel.right_to_left);
        let place = |rect: &mut Rect| {
            rect.x = if mirrored {
                panel_width - pad_x - rect.x - rect.width
            } else {
                pad_x + rect.x
            };
        };
        self.panel.bars.iter_mut().for_each(place);
        self.panel
            .icons
            .iter_mut()
            .for_each(|(_, rect)| place(rect));
        self.panel
            .text
            .iter_mut()
            .for_each(|item| place(&mut item.rect));
        self.panel
    }
}

/// 32-bit pixels, `0xAARRGGBB` in native byte order: a Windows DIB row or a
/// Cairo ARGB32 surface.
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub stride: usize,
}

impl Canvas<'_> {
    fn fill(&mut self, rect: Rect, color: u32) {
        let rows = self.pixels.len() / self.stride.max(1);
        let left = rect.x.max(0) as usize;
        let right = (rect.right().max(0) as usize).min(self.stride);
        for y in rect.y.max(0) as usize..(rect.bottom().max(0) as usize).min(rows) {
            if let Some(pixels) = self
                .pixels
                .get_mut(y * self.stride + left..y * self.stride + right)
            {
                pixels.fill(0xff00_0000 | color);
            }
        }
    }

    /// Background, outline and icons. Text and bars go on top.
    pub fn paint_frame(&mut self, panel: &Panel) {
        let palette = palette(panel.look);
        let line = hairline(panel.dpi);
        let (width, height) = (panel.width, panel.height);
        self.fill(
            Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            palette.outline,
        );
        self.fill(
            Rect {
                x: line,
                y: line,
                width: width - 2 * line,
                height: height - 2 * line,
            },
            palette.background,
        );
        for (icon, rect) in &panel.icons {
            if rect.bottom() <= height - line && rect.right() <= width - line && rect.x >= line {
                self.icon(*icon, *rect, palette);
                if *icon == Icon::App && panel.model_loaded {
                    self.loaded_dot(*rect, palette);
                }
            }
        }
    }

    /// Redraws only the bars' own rectangle.
    pub fn paint_bars(&mut self, panel: &Panel, waveform: u32) {
        let Some(area) = panel.bars else { return };
        let palette = palette(panel.look);
        self.fill(area, palette.background);
        let heights = (0..BAR_COUNT).map(|index| ((waveform >> (index * 3)) & 7).min(6) as i32 + 1);
        for [x, y, width, height] in
            dictation_waveform::drawing(heights, |value| px(value, panel.dpi))
        {
            self.fill(
                Rect {
                    x: area.x + x,
                    y: area.y + y,
                    width,
                    height,
                },
                palette.bars,
            );
        }
    }

    fn loaded_dot(&mut self, rect: Rect, palette: &Palette) {
        let mix = |under: u32, over: u32, part: f32| {
            [16, 8, 0].iter().fold(0, |color, shift| {
                let (under, over) = ((under >> shift) & 255, (over >> shift) & 255);
                let mixed = under as f32 * (1.0 - part) + over as f32 * part;
                color | (mixed.round() as u32) << shift
            })
        };
        for y in 0..rect.height {
            for x in 0..rect.width {
                let (dot, with_gap) = colors::loaded_dot(x, y, rect.width);
                let pixel =
                    &mut self.pixels[(rect.y + y) as usize * self.stride + (rect.x + x) as usize];
                let cleared = mix(*pixel, palette.background, with_gap);
                *pixel = 0xff00_0000 | mix(cleared, palette.loaded, dot);
            }
        }
    }

    fn icon(&mut self, icon: Icon, rect: Rect, palette: &Palette) {
        let drawn = |art: &[&str; 16], x: i32, y: i32| match art[y as usize].as_bytes()[x as usize]
        {
            b'i' => palette.ink,
            b'r' => palette.error,
            _ => palette.background,
        };
        // The app's icon has soft edges, so it is laid over the background first.
        let photo = |x: i32, y: i32| {
            let at = ((y * APP_SIZE + x) * 4) as usize;
            let alpha = u32::from(APP[at + 3]);
            [16, 8, 0]
                .iter()
                .zip(&APP[at..at + 3])
                .fold(0, |color, (shift, part)| {
                    let under = (palette.background >> shift) & 255;
                    color | ((u32::from(*part) * alpha + under * (255 - alpha)) / 255) << shift
                })
        };
        let from = if icon == Icon::App { APP_SIZE } else { ICON };
        let size = rect.width;
        for y in 0..size {
            for x in 0..size {
                let mut sum = [0i64; 3];
                for sy in y * from / size..=((y + 1) * from - 1) / size {
                    for sx in x * from / size..=((x + 1) * from - 1) / size {
                        let overlap = |s: i32, d: i32| {
                            ((s + 1) * size).min((d + 1) * from) - (s * size).max(d * from)
                        };
                        let weight = i64::from(overlap(sx, x)) * i64::from(overlap(sy, y));
                        let color = match icon {
                            Icon::App => photo(sx, sy),
                            Icon::Warning => drawn(&WARNING, sx, sy),
                            Icon::Error => drawn(&ERROR, sx, sy),
                        };
                        for (total, shift) in sum.iter_mut().zip([16, 8, 0]) {
                            *total += i64::from((color >> shift) & 255) * weight;
                        }
                    }
                }
                let area = i64::from(from * from);
                let color = sum
                    .iter()
                    .fold(0, |color, total| color << 8 | (total / area) as u32);
                self.pixels[(rect.y + y) as usize * self.stride + (rect.x + x) as usize] =
                    0xff00_0000 | color;
            }
        }
    }
}

/// `assets/ui/small.png` as plain red, green, blue and alpha, so nothing decodes it.
const APP: &[u8] = include_bytes!("../../assets/ui/small.rgba");
const APP_SIZE: i32 = 44;
const WARNING: [&str; 16] = [
    "................",
    ".......ii.......",
    "......i..i......",
    "......i..i......",
    ".....i....i.....",
    ".....i.ii.i.....",
    "....i..ii..i....",
    "....i..ii..i....",
    "...i...ii...i...",
    "...i...ii...i...",
    "..i..........i..",
    "..i....ii....i..",
    ".i.....ii.....i.",
    ".i............i.",
    ".iiiiiiiiiiiiii.",
    "................",
];
const ERROR: [&str; 16] = [
    "................",
    ".....rrrrrr.....",
    "...rrrrrrrrrr...",
    "..rrrrrrrrrrrr..",
    "..rrwwrrrrwwrr..",
    ".rrrwwwrrwwwrrr.",
    ".rrrrwwwwwwrrrr.",
    ".rrrrrwwwwrrrrr.",
    ".rrrrrwwwwrrrrr.",
    ".rrrrwwwwwwrrrr.",
    ".rrrwwwrrwwwrrr.",
    "..rrwwrrrrwwrr..",
    "..rrrrrrrrrrrr..",
    "...rrrrrrrrrr...",
    ".....rrrrrr.....",
    "................",
];

/// What must be redrawn for the next frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repaint {
    Nothing,
    Bars,
    Everything,
}

/// The content on screen, compared with what should be there.
#[derive(Default)]
pub struct Shown {
    view: Option<(OverlayView, u32)>,
    waveform: u32,
}

impl Shown {
    pub fn update(&mut self, view: &OverlayView, dpi: u32, waveform: u32) -> Repaint {
        let waveform = if view.bars.is_some() { waveform } else { 0 };
        if self
            .view
            .as_ref()
            .is_none_or(|(shown, shown_dpi)| shown != view || *shown_dpi != dpi)
        {
            self.view = Some((view.clone(), dpi));
            self.waveform = waveform;
            Repaint::Everything
        } else if self.waveform != waveform {
            self.waveform = waveform;
            Repaint::Bars
        } else {
            Repaint::Nothing
        }
    }

    /// Whether other content waits to be shown, bars aside.
    pub fn differs(&self, view: &OverlayView) -> bool {
        self.view.as_ref().is_none_or(|(shown, _)| shown != view)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Top-left corner for a panel beside the pointer, inside the work area. It
/// flips to the other side at an edge, so it does not cover the pointer.
pub fn place(pointer: (i32, i32), size: (i32, i32), work: Rect, dpi: u32) -> (i32, i32) {
    let axis = |pointer: i32, size: i32, gap: i32, start: i32, end: i32| {
        let after = pointer + px(gap, dpi);
        let before = pointer - px(gap / 2, dpi) - size;
        let wanted = if after + size <= end || before < start {
            after
        } else {
            before
        };
        wanted.min(end - size).max(start)
    };
    (
        axis(pointer.0, size.0, POINTER_GAP.0, work.x, work.right()),
        axis(pointer.1, size.1, POINTER_GAP.1, work.y, work.bottom()),
    )
}

#[cfg(test)]
mod tests {
    use super::super::overlay_model::{
        pack_waveform, OverlayPrimary, OverlayView, RecordingIndicators,
    };
    use super::*;

    /// Eight pixels per character, sixteen per line.
    struct Grid;
    impl MeasureText for Grid {
        fn measure(&mut self, text: &str, role: TextRole, max_width: i32) -> (i32, i32) {
            let (mut width, mut lines) = (0, 0);
            for line in text.lines() {
                let full = line.chars().count() as i32 * 8;
                if role == TextRole::Body && full > max_width {
                    width = max_width;
                    lines += (full + max_width - 1) / max_width;
                } else {
                    width = width.max(full);
                    lines += 1;
                }
            }
            (width, lines * 16)
        }
    }

    const SCREEN: (i32, i32) = (1920, 1080);

    fn recording(notice: Option<(NoticeLevel, &str)>, locale: Locale) -> OverlayView {
        OverlayView::new(
            OverlayPrimary::Recording,
            notice,
            RecordingIndicators::default(),
            locale,
        )
    }

    fn count(panel: &Panel, waveform: u32, color: u32) -> usize {
        let mut pixels = vec![0; (panel.width * panel.height) as usize];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            stride: panel.width as usize,
        };
        canvas.paint_frame(panel);
        canvas.paint_bars(panel, waveform);
        assert!(pixels.iter().all(|pixel| pixel >> 24 == 255));
        let bars = panel.bars.unwrap_or_default();
        (bars.y..bars.bottom())
            .flat_map(|y| (bars.x..bars.right()).map(move |x| (x, y)))
            .filter(|(x, y)| pixels[(y * panel.width + x) as usize] == 0xff00_0000 | color)
            .count()
    }

    #[test]
    fn every_recording_state_shows_bars_and_status_without_overlap() {
        for dpi in [96, 120, 144, 192, 288] {
            for locale in [Locale::En, Locale::Ar] {
                for level in [NoticeLevel::Info, NoticeLevel::Warning, NoticeLevel::Error] {
                    for look in Look::ALL {
                        let mut view = recording(Some((level, "Microphone changed")), locale);
                        view.look = look;
                        view.indicators = " AI Screen".into();
                        view.transcript = "Chunk 1 · words ".repeat(12);
                        view.add_shortcuts("🔴 \u{2066}[F9]\u{2069}\t❌ \u{2066}[F10]\u{2069}");
                        let panel = layout(&view, dpi, SCREEN, &mut Grid);
                        let bars = panel.bars.expect("bars");
                        assert!(panel
                            .text
                            .iter()
                            .any(|item| item.text.contains("Microphone")));
                        assert!(panel.text.iter().any(|item| item.text.contains("words")));
                        assert!(panel.text.iter().any(|item| item.text == "[F10]"));
                        for item in &panel.text {
                            let rect = item.rect;
                            assert!(
                                rect.right() <= bars.x
                                    || rect.x >= bars.right()
                                    || rect.y >= bars.bottom(),
                                "{item:?} covers {bars:?}"
                            );
                            assert!(rect.x > 0 && rect.right() < panel.width);
                            assert!(rect.y > 0 && rect.bottom() < panel.height);
                        }
                        let blue = palette(look).bars;
                        assert!(count(&panel, 0, blue) > 0, "silence keeps low bars");
                        assert!(
                            count(&panel, pack_waveform(1.0), blue) > count(&panel, 0, blue) * 4
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn without_a_status_only_the_visualizer_is_shown() {
        let panel = layout(&recording(None, Locale::En), 96, SCREEN, &mut Grid);
        assert!(panel.bars.is_some() && panel.text.is_empty());
        assert_eq!((panel.width, panel.height), (108, 26));
        let working = OverlayView::new(
            OverlayPrimary::Transcribing,
            None,
            RecordingIndicators::default(),
            Locale::En,
        );
        let panel = layout(&working, 96, SCREEN, &mut Grid);
        assert!(panel.bars.is_none() && panel.text.len() == 1);
    }

    #[test]
    fn a_loaded_model_lights_a_dot_and_moves_nothing() {
        for look in Look::ALL {
            let mut view = recording(None, Locale::En);
            view.look = look;
            let mut green = |loaded: bool| {
                view.model_loaded = loaded;
                let panel = layout(&view, 96, SCREEN, &mut Grid);
                let mut pixels = vec![0; (panel.width * panel.height) as usize];
                Canvas {
                    pixels: &mut pixels,
                    stride: panel.width as usize,
                }
                .paint_frame(&panel);
                let color = 0xff00_0000 | palette(look).loaded;
                let dots = pixels.iter().filter(|pixel| **pixel == color).count();
                (dots, panel.width, panel.height)
            };
            let (off, on) = (green(false), green(true));
            assert_eq!(off.0, 0);
            assert!(on.0 >= 30, "{} pixels", on.0);
            assert_eq!((off.1, off.2), (on.1, on.2));
        }
    }

    #[test]
    fn nothing_is_repainted_until_something_changes() {
        let mut shown = Shown::default();
        let mut view = recording(None, Locale::En);
        assert_eq!(shown.update(&view, 96, 5), Repaint::Everything);
        assert_eq!(shown.update(&view, 96, 5), Repaint::Nothing);
        assert_eq!(shown.update(&view, 96, 6), Repaint::Bars);
        assert_eq!(shown.update(&view, 96, 6), Repaint::Nothing);
        assert_eq!(shown.update(&view, 144, 6), Repaint::Everything);
        view.notice = Some((NoticeLevel::Info, "Loading".into()));
        assert_eq!(shown.update(&view, 144, 6), Repaint::Everything);
        assert_eq!(shown.update(&view, 144, 6), Repaint::Nothing);
        view.bars = None;
        assert_eq!(shown.update(&view, 144, 6), Repaint::Everything);
        // A meter that keeps running does not matter outside a recording.
        assert_eq!(shown.update(&view, 144, 9), Repaint::Nothing);
    }

    #[test]
    fn placement_flips_and_clamps_on_every_monitor() {
        let size = (200, 60);
        // The second monitor sits left of and above the main one.
        for work in [
            Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            Rect {
                x: -2560,
                y: -300,
                width: 2560,
                height: 1400,
            },
        ] {
            for dpi in [96, 144, 192] {
                for x in (work.x..work.right()).step_by(37).chain([work.right() - 1]) {
                    for y in (work.y..work.bottom())
                        .step_by(41)
                        .chain([work.bottom() - 1])
                    {
                        let (left, top) = place((x, y), size, work, dpi);
                        assert!(left >= work.x && left + size.0 <= work.right());
                        assert!(top >= work.y && top + size.1 <= work.bottom());
                        assert!(
                            x < left || x >= left + size.0 || y < top || y >= top + size.1,
                            "covers the pointer at {x},{y}"
                        );
                    }
                }
            }
        }
        let work = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        assert_eq!(place((100, 100), size, work, 96), (114, 120));
        // The pointer can be over the taskbar, outside the work area.
        assert_eq!(place((1919, 1079), size, work, 96), (1712, 980));
        // A panel larger than the work area keeps its first lines visible.
        assert_eq!(place((50, 50), (3000, 2000), work, 96), (0, 0));
    }

    #[test]
    fn shortcuts_drop_columns_before_leaving_the_panel_and_mirror_in_arabic() {
        let row = "🔴 \u{2066}[Ctrl][Shift][A]\u{2069}\t❌ \u{2066}[Ctrl][Shift][B]\u{2069}\t🔄 \u{2066}[Ctrl][Shift][C]\u{2069}";
        let mut view = recording(None, Locale::En);
        view.add_shortcuts(row);
        let panel = layout(&view, 96, SCREEN, &mut Grid);
        let keys: Vec<_> = panel
            .text
            .iter()
            .filter(|item| item.role == TextRole::ShortcutKeys)
            .collect();
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[0].rect.y, keys[1].rect.y);
        assert!(keys[2].rect.y > keys[0].rect.y);
        assert_eq!(keys[2].rect.x, keys[0].rect.x);

        view.locale = Locale::Ar;
        let mirrored = layout(&view, 96, SCREEN, &mut Grid);
        let microphone = mirrored.icons[0].1;
        assert!(microphone.x > mirrored.bars.unwrap().right());
        let keys: Vec<_> = mirrored
            .text
            .iter()
            .filter(|item| item.role == TextRole::ShortcutKeys)
            .collect();
        assert!(keys[0].rect.x < keys[1].rect.x);
    }

    #[test]
    fn only_shortcut_rows_receive_shortcut_layout() {
        let roles = |text: &str| {
            let view = OverlayView::new(
                OverlayPrimary::Hidden,
                Some((NoticeLevel::Info, text)),
                RecordingIndicators::default(),
                Locale::En,
            );
            layout(&view, 96, SCREEN, &mut Grid)
                .text
                .into_iter()
                .map(|item| (item.role, item.text))
                .collect::<Vec<_>>()
        };
        let plain = "File [Meta][Ctrl][.] — обычный текст";
        assert_eq!(roles(plain), [(TextRole::Body, plain.to_owned())]);
        assert_eq!(
            roles("Shortcuts\n🔴 \u{2066}[Ctrl][.]\u{2069}"),
            [
                (TextRole::Body, "Shortcuts".to_owned()),
                (TextRole::ShortcutIcon, "🔴".to_owned()),
                (TextRole::ShortcutKeys, "[Ctrl][.]".to_owned()),
            ]
        );
    }

    #[test]
    fn icons_are_sixteen_pixels_square() {
        assert_eq!(APP.len(), (APP_SIZE * APP_SIZE * 4) as usize);
        for art in [&WARNING, &ERROR] {
            assert!(art.iter().all(|row| row.len() == 16));
        }
    }
}
