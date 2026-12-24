//! What the subtitle window looks like, shared by Windows and Linux. Platforms only measure and
//! draw text, and put the finished pixels on the screen.
use super::live::Caption;
use crate::config::SubtitleStyle;

const BACKGROUND: [u32; 3] = [0x17, 0x16, 0x1f];
/// Text is drawn in these on black, so each pixel says how much of both covers it.
pub const SETTLED_MASK: u32 = 0xff_0000;
pub const UNSURE_MASK: u32 = 0x00_ff00;

/// What the user did to the window itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touched {
    /// Moved, or changed in width or number of lines.
    Moved(Place, usize),
    /// Pressed the lock, so the window lets clicks through from now on.
    Locked,
}

/// Where and how subtitles are shown, from the settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    pub place: Place,
    pub text_size: u32,
    pub lines: usize,
    pub style: SubtitleStyle,
    pub background: u32,
    /// Clicks go through the window to what is behind it.
    pub locked: bool,
    /// Tells how the buttons work, when there are no words.
    pub hint: String,
}
/// Percent of the screen: middle, lower edge and width.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub width: f32,
}
impl Look {
    pub fn new(config: &crate::config::SubtitlesConfig, hint: &str) -> Self {
        Self {
            place: Place {
                x: config.x,
                y: config.y,
                width: config.width,
            },
            text_size: config.text_size,
            lines: config.lines as usize,
            style: config.style,
            background: config.box_darkness(),
            locked: config.locked,
            hint: hint.to_owned(),
        }
    }
}
impl Place {
    /// Left edge, lower edge and width in pixels, kept on the screen.
    pub fn on(self, screen: (i32, i32)) -> (i32, i32, i32) {
        let part = |percent: f32, of: i32| (percent / 100.0 * of as f32).round() as i32;
        let width = part(self.width, screen.0).clamp(80, screen.0.max(80));
        let left = (part(self.x, screen.0) - width / 2).clamp(0, (screen.0 - width).max(0));
        (
            left,
            part(self.y, screen.1).clamp(40, screen.1.max(40)),
            width,
        )
    }
    pub fn of(left: i32, bottom: i32, width: i32, screen: (i32, i32)) -> Self {
        // Whole tenths read well in the settings file.
        let percent = |part: f32, of: i32| {
            ((part / of.max(1) as f32 * 1000.0).round() / 10.0).clamp(0.0, 100.0)
        };
        Self {
            x: percent(left as f32 + width as f32 / 2.0, screen.0),
            y: percent(bottom as f32, screen.1),
            width: percent(width as f32, screen.0).max(10.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub x: i32,
    pub width: i32,
    pub unsure: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub runs: Vec<Run>,
    pub right_to_left: bool,
}

/// The newest lines that fit. Lines fill from the start, so words stay where they appeared.
pub fn wrap(
    caption: &Caption,
    max_width: i32,
    max_lines: usize,
    mut measure: impl FnMut(&str) -> i32,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let text = format!("{}{}", caption.settled, caption.unsure);
    let unsure_from = caption.settled.len();
    let mut end = text.len();
    for paragraph in text.rsplit('\n') {
        let start = end - paragraph.len();
        end = start.saturating_sub(1);
        if paragraph.trim().is_empty() {
            continue;
        }
        let mut wrapped = wrap_paragraph(paragraph, start, unsure_from, max_width, &mut measure);
        wrapped.append(&mut lines);
        lines = wrapped;
        if lines.len() >= max_lines {
            break;
        }
    }
    lines.drain(..lines.len().saturating_sub(max_lines));
    lines
}

fn wrap_paragraph(
    paragraph: &str,
    offset: usize,
    unsure_from: usize,
    max_width: i32,
    measure: &mut impl FnMut(&str) -> i32,
) -> Vec<Line> {
    // Byte ranges of words, each with the space before it.
    let mut starts: Vec<usize> = Vec::new();
    let mut space = true;
    for (at, character) in paragraph.char_indices() {
        let is_space = character.is_whitespace();
        if (is_space && !space) || starts.is_empty() || super::live::is_unspaced(character) {
            starts.push(at);
        }
        space = is_space;
    }
    starts.push(paragraph.len());
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut width = 0;
    for pair in starts.windows(2) {
        let word = &paragraph[pair[0]..pair[1]];
        let extra = measure(word);
        match ranges.last_mut() {
            Some(line) if width + extra <= max_width => {
                line.1 = pair[1];
                width += extra;
            }
            _ => {
                let from = pair[0] + (word.len() - word.trim_start().len());
                ranges.push((from, pair[1]));
                width = measure(word.trim_start());
            }
        }
    }
    let right_to_left = paragraph
        .chars()
        .find(|character| character.is_alphabetic())
        .is_some_and(|character| matches!(character as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC));
    ranges
        .into_iter()
        .map(|(from, to)| {
            let split = unsure_from.saturating_sub(offset).clamp(from, to);
            let mut runs = Vec::new();
            let mut x = 0;
            for (text, unsure) in [
                (&paragraph[from..split], false),
                (&paragraph[split..to], true),
            ] {
                if !text.is_empty() {
                    let width = measure(text);
                    runs.push(Run {
                        text: text.to_owned(),
                        x,
                        width,
                        unsure,
                    });
                    x += width;
                }
            }
            if right_to_left {
                for run in &mut runs {
                    run.x = max_width - run.x - run.width;
                }
            }
            Line {
                runs,
                right_to_left,
            }
        })
        .collect()
}

/// How many lines a window of this height has room for.
pub fn lines_in(height: i32, line_height: i32) -> usize {
    let lines = (height - 2 * padding(line_height).1 + line_height / 2) / line_height.max(1);
    let range = crate::config::SubtitlesConfig::LINES;
    (lines.max(0) as usize).clamp(*range.start() as usize, *range.end() as usize)
}

/// Left, top, right and lower edge, from the upper left corner of the box with the words.
type Rect = (i32, i32, i32, i32);

/// The height of a button, for 96 dots per inch.
pub const BUTTON: i32 = 16;

/// What can be pressed. The rest of the subtitles lets every click through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Move,
    Lock,
    Resize,
}
/// The buttons of the subtitles: a bar to move them, a lock, and a corner to pull.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Handles {
    size: (i32, i32),
    mover: Rect,
    lock: Rect,
    corner: Rect,
}
impl Handles {
    pub const NONE: Self = Self {
        size: (0, 0),
        mover: (0, 0, 0, 0),
        lock: (0, 0, 0, 0),
        corner: (0, 0, 0, 0),
    };
    /// For a box at `at` (left and upper edge) on a screen. `side` is the height of a button.
    pub fn new(at: (i32, i32), size: (i32, i32), side: i32, screen: (i32, i32)) -> Self {
        // Two small tabs above the box, and the mark of the corner inside of it.
        let top = -side.min(at.1.max(0));
        let across = (3 * side).min((size.0 - 2 * side).max(side));
        let left = (size.0 - across) / 2;
        let corner = (
            (size.0 - side).min(screen.0 - at.0 - side),
            (size.1 - side).min(screen.1 - at.1 - side),
        );
        let button = |x, y, width| (x, y, x + width, y + side);
        Self {
            size,
            mover: button(left, top, across),
            lock: button(size.0 - side, top, side),
            corner: button(corner.0, corner.1, side),
        }
    }
    pub fn all(&self) -> [(Part, Rect); 3] {
        [
            (Part::Lock, self.lock),
            (Part::Resize, self.corner),
            (Part::Move, self.mover),
        ]
    }
    pub fn at(&self, x: i32, y: i32) -> Option<Part> {
        let inside = |area: Rect| (area.0..area.2).contains(&x) && (area.1..area.3).contains(&y);
        let part = self.all().into_iter().find(|(_, area)| inside(*area));
        part.map(|(part, _)| part)
    }
    /// The box together with its buttons.
    pub fn bounds(&self) -> Rect {
        self.all()
            .into_iter()
            .fold((0, 0, self.size.0, self.size.1), |all, (_, area)| {
                (
                    all.0.min(area.0),
                    all.1.min(area.1),
                    all.2.max(area.2),
                    all.3.max(area.3),
                )
            })
    }
    /// Draws the buttons into a picture of [`Self::bounds`]: small marks in one soft colour, on
    /// what the box is made of.
    pub fn draw(&self, pixels: &mut [u32], stride: usize) {
        const MARK: u32 = 0xffb4_b2ae;
        const PADLOCK: [&[u8; 7]; 8] = [
            b"..###..", b".#...#.", b".#...#.", b"#######", b"#######", b"###.###", b"#######",
            b"#######",
        ];
        let bounds = self.bounds();
        let height = bounds.3 - bounds.1;
        for (part, area) in self.all() {
            let (wide, high) = (area.2 - area.0, area.3 - area.1);
            let line = (high / 16).max(1);
            // Nearly nothing still catches the pointer, and leaves the words as they are.
            let alpha = if part == Part::Resize { 1 } else { 170 };
            let channel = |index: usize| BACKGROUND[index] * alpha / 255;
            let behind = alpha << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
            let mut fill = |left: i32, top: i32, right: i32, lower: i32, color: u32| {
                for y in top.max(0)..lower.min(high) {
                    for x in left.max(0)..right.min(wide) {
                        let (x, y) = (area.0 - bounds.0 + x, area.1 - bounds.1 + y);
                        if (0..stride as i32).contains(&x) && (0..height).contains(&y) {
                            pixels[y as usize * stride + x as usize] = color;
                        }
                    }
                }
            };
            // On Wayland the words are in this picture already.
            if part != Part::Resize || cfg!(windows) {
                fill(0, 0, wide, high, behind);
            }
            match part {
                Part::Move => {
                    let (left, top) = (wide * 3 / 10, high / 2);
                    fill(left, top - line, wide - left, top + line, MARK);
                }
                Part::Resize => {
                    let end = high - 4 * line;
                    for step in [0, 4 * line] {
                        for at in 0..(end - 4 * line - step).max(0) {
                            let (x, y) = (4 * line + step + at, end - 1 - at);
                            fill(x, y, x + line, y + 1, MARK);
                        }
                    }
                }
                Part::Lock => {
                    let scale = (high / 10).max(1);
                    let (left, top) = ((wide - 7 * scale) / 2, (high - 8 * scale) / 2);
                    for (y, row) in (0..).zip(PADLOCK) {
                        for (x, _) in (0..).zip(row).filter(|(_, dot)| **dot == b'#') {
                            let (x, y) = (left + x * scale, top + y * scale);
                            fill(x, y, x + scale, y + scale, MARK);
                        }
                    }
                }
            }
        }
    }
}

/// A button being held: which one, where the pointer took it, and the box at that time.
#[derive(Debug, Clone, Copy)]
pub struct Grab {
    pub part: Part,
    pub from: (i32, i32),
    /// Left edge, lower edge and width.
    pub at: (i32, i32, i32),
    pub height: i32,
}
impl Grab {
    /// Left edge, lower edge, width and lines with the pointer at `to`.
    pub fn moved(
        &self,
        to: (i32, i32),
        lines: usize,
        line_height: i32,
        screen: (i32, i32),
    ) -> ((i32, i32, i32), usize) {
        let step = (to.0 - self.from.0, to.1 - self.from.1);
        let (left, bottom, width) = self.at;
        if self.part != Part::Resize {
            let left = (left + step.0).clamp(0, (screen.0 - width).max(0));
            let lowest = screen.1.max(self.height);
            let bottom = (bottom + step.1).clamp(self.height, lowest);
            return ((left, bottom, width), lines);
        }
        let narrowest = screen.0 / 10;
        let width = (width + step.0).clamp(narrowest, (screen.0 - left).max(narrowest));
        // The upper left corner stays where it is.
        let top = bottom - self.height;
        let tall = |lines| height_of(lines, line_height);
        let mut lines = lines_in(self.height + step.1, line_height);
        while lines > 1 && top + tall(lines) > screen.1 {
            lines -= 1;
        }
        ((left, top + tall(lines), width), lines)
    }
}

/// How tall a box with this many lines is.
pub fn height_of(lines: usize, line_height: i32) -> i32 {
    lines as i32 * line_height + 2 * padding(line_height).1
}

/// How wide a line of text may be.
pub fn text_width(width: i32, line_height: i32) -> i32 {
    (width - 2 * padding(line_height).0).max(1)
}

/// How much of the dark edge around the words covers each pixel.
fn edges(mask: &[u32], width: usize, style: SubtitleStyle, line_height: i32) -> Vec<u32> {
    let thick = (line_height as f32 / 13.0).max(1.0);
    // How far the edge lies from the words, how wide it is, and how it fades.
    let (shift, reach) = match style {
        SubtitleStyle::Outline | SubtitleStyle::Yellow => (0.0, thick),
        SubtitleStyle::Shadow => (thick * 0.7, thick * 2.2),
        SubtitleStyle::Box => (0.0, 1.0),
    };
    let far = (shift + reach).ceil() as i32;
    let mut brush = Vec::new();
    for y in -far..=far {
        for x in -far..=far {
            let away = (x as f32 - shift).hypot(y as f32 - shift);
            let strength = if style == SubtitleStyle::Shadow {
                (1.3 * (1.0 - away / (reach + 1.0))).clamp(0.0, 1.0)
            } else {
                (reach + 0.5 - away).clamp(0.0, 1.0)
            };
            if strength > 0.0 {
                brush.push((x, y, (strength * 255.0) as u32));
            }
        }
    }
    let height = (mask.len() / width.max(1)) as i32;
    let mut edges = vec![0; mask.len()];
    // Most pixels have no text, so it is quicker to spread the few that do.
    for (at, &covered) in mask.iter().enumerate().filter(|(_, covered)| **covered > 0) {
        let (left, top) = ((at % width) as i32, (at / width) as i32);
        for &(x, y, strength) in &brush {
            let (x, y) = (left + x, top + y);
            if (0..width as i32).contains(&x) && (0..height).contains(&y) {
                let edge: &mut u32 = &mut edges[y as usize * width + x as usize];
                *edge = (*edge).max(covered * strength / 255);
            }
        }
    }
    edges
}

/// Turns drawn text into transparent, premultiplied pixels.
pub fn finish(
    pixels: &mut [u32],
    stride: usize,
    size: (i32, i32),
    look: &Look,
    line_height: i32,
    held: bool,
) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let mask: Vec<u32> = pixels
        .chunks(stride)
        .take(height)
        .flat_map(|row| &row[..width])
        .map(|pixel| ((pixel >> 16) & 255).max((pixel >> 8) & 255))
        .collect();
    let edges = edges(&mask, width, look.style, line_height);
    let background = if held {
        look.background.max(50)
    } else {
        look.background
    } * 255
        / 100;
    let boxed = look.style == SubtitleStyle::Box;
    let dark = if boxed { BACKGROUND } else { [0; 3] };
    let inks = look
        .style
        .inks()
        .map(|ink| [ink >> 16, (ink >> 8) & 255, ink & 255]);
    for y in 0..height {
        for x in 0..width {
            let pixel = pixels[y * stride + x];
            let covered = mask[y * width + x];
            let edge = edges[y * width + x];
            // On a box the edge only helps while the box is not dark enough.
            let edge = match (boxed, background < 230) {
                (true, true) => edge * 9 / 10,
                (true, false) => 0,
                (false, _) => edge,
            };
            let behind = background.max(edge);
            let ink = inks[usize::from((pixel >> 8) & 255 > (pixel >> 16) & 255)];
            let alpha = covered + behind * (255 - covered) / 255;
            let channel = |index: usize| {
                (ink[index] * covered + dark[index] * behind * (255 - covered) / 255) / 255
            };
            pixels[y * stride + x] = alpha << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
        }
    }
    if held {
        // A thin line shows how large the box is.
        const LINE: u32 = 0x6060_6060;
        for y in 0..height {
            for x in 0..width {
                if y == 0 || y == height - 1 || x == 0 || x == width - 1 {
                    pixels[y * stride + x] = LINE;
                }
            }
        }
    }
}

/// Space around the text, for one text height.
pub fn padding(line_height: i32) -> (i32, i32) {
    ((line_height / 2).max(6), (line_height / 5).max(3))
}

/// Whether the words tell how to use the buttons, so they have to be there.
pub fn explains(caption: &Caption, look: &Look) -> bool {
    !look.locked && !caption.is_empty() && caption.unsure == look.hint
}

/// What the window shows now, or nothing at all.
pub fn shown(caption: &Caption, look: &Look, held: bool) -> Option<Caption> {
    if !caption.is_empty() {
        return Some(caption.clone());
    }
    held.then(|| Caption {
        settled: look.hint.clone(),
        unsure: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(settled: &str, unsure: &str) -> Caption {
        Caption {
            settled: settled.into(),
            unsure: unsure.into(),
        }
    }
    fn lines(caption: &Caption, width: i32, count: usize) -> Vec<String> {
        wrap(caption, width, count, |text| text.chars().count() as i32)
            .iter()
            .map(|line| line.runs.iter().map(|run| run.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn newest_lines_fit_and_earlier_words_stay_in_place() {
        assert_eq!(
            lines(&caption("one two three four", ""), 9, 2),
            ["three", "four"]
        );
        assert_eq!(
            lines(&caption("Hello there.\n", "How are"), 40, 2),
            ["Hello there.", "How are"]
        );
        assert_eq!(lines(&caption("a\n\nb\n", ""), 40, 3), ["a", "b"]);
        assert_eq!(lines(&caption("你好再见", ""), 2, 2), ["你好", "再见"]);
        assert!(lines(&caption("", ""), 10, 2).is_empty());
    }

    #[test]
    fn unsure_words_are_their_own_run_and_arabic_starts_at_the_right() {
        let line = &wrap(&caption("one two", " three"), 40, 2, |text| {
            text.chars().count() as i32
        })[0];
        assert_eq!((line.runs[1].x, line.runs[1].unsure), (7, true));
        let line = &wrap(&caption("مرحبا", " بك"), 40, 2, |text| {
            text.chars().count() as i32
        })[0];
        assert!(line.right_to_left);
        assert_eq!((line.runs[0].x, line.runs[1].x), (35, 32));
    }

    #[test]
    fn a_place_survives_going_to_pixels_and_back() {
        let place = Place {
            x: 50.0,
            y: 92.0,
            width: 60.0,
        };
        let (left, bottom, width) = place.on((1920, 1080));
        assert_eq!(Place::of(left, bottom, width, (1920, 1080)), place);
        let (left, _, width) = Place {
            x: 0.0,
            y: 0.0,
            width: 60.0,
        }
        .on((1000, 800));
        assert_eq!((left, width), (0, 600));
    }

    #[test]
    fn a_pulled_height_becomes_whole_lines() {
        let pad = padding(24).1;
        assert_eq!(lines_in(2 * 24 + 2 * pad, 24), 2);
        assert_eq!(lines_in(2 * 24 + 2 * pad + 13, 24), 3);
        assert_eq!((lines_in(0, 24), lines_in(9_000, 24)), (1, 8));
    }

    #[test]
    fn the_buttons_can_be_reached_everywhere_on_the_screen() {
        let screen = (1920, 1080);
        for (at, size) in [
            ((500, 900), (900, 80)),
            ((0, 0), (192, 40)),
            ((1000, 1000), (920, 80)),
        ] {
            let handles = Handles::new(at, size, BUTTON, screen);
            for (part, area) in handles.all() {
                assert!(at.0 + area.0 >= 0 && at.0 + area.2 <= screen.0, "{part:?}");
                assert!(at.1 + area.1 >= 0 && at.1 + area.3 <= screen.1, "{part:?}");
                assert_eq!(handles.at(area.0, area.1), Some(part));
            }
            // The words themselves are never in the way of a click.
            assert_eq!(handles.at(size.0 / 4, size.1 / 2), None);
        }
    }

    #[test]
    fn the_bar_moves_and_the_corner_resizes_from_the_upper_left() {
        let line = 24;
        let height = 2 * line + 2 * padding(line).1;
        let grab = |part| Grab {
            part,
            from: (0, 0),
            at: (100, 900, 800),
            height,
        };
        let screen = (1920, 1080);
        let moved = grab(Part::Move).moved((30, -50), 2, line, screen);
        assert_eq!(moved, ((130, 850, 800), 2));
        let moved = grab(Part::Move).moved((-900, 9_000), 2, line, screen);
        assert_eq!(moved, ((0, 1080, 800), 2));
        let pulled = grab(Part::Resize).moved((-200, line), 2, line, screen);
        assert_eq!(pulled, ((100, 900 + line, 600), 3));
        let ((left, bottom, width), lines) =
            grab(Part::Resize).moved((9_000, 9_000), 2, line, screen);
        assert_eq!((left, left + width), (100, 1920));
        assert!(bottom <= 1080 && lines > 3);
    }

    #[test]
    fn pixels_are_premultiplied() {
        let look = Look {
            style: SubtitleStyle::Box,
            background: 50,
            ..Default::default()
        };
        let mut pixels = vec![0, SETTLED_MASK, UNSURE_MASK, 0, 0, 0, 0, 0];
        finish(&mut pixels, 4, (4, 2), &look, 10, false);
        assert_eq!(pixels[1], 0xffff_ffff);
        assert_eq!(pixels[2], 0xffa9_c6e6);
        assert_eq!(pixels[7] >> 24, 127);
        for pixel in pixels {
            assert!([16, 8, 0]
                .iter()
                .all(|shift| (pixel >> shift) & 255 <= pixel >> 24));
        }
    }
}
