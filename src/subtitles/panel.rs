//! What the subtitle window looks like, shared by Windows and Linux. Platforms only measure and
//! draw text, and put the finished pixels on the screen.
use super::live::Caption;
use crate::config::{SubtitleEdge, SubtitlesConfig};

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
    /// Percent, for the words and everything around them.
    pub transparency: u32,
    /// The colours of settled words and of those that may still change.
    pub inks: [u32; 2],
    pub edge: SubtitleEdge,
    pub edge_color: u32,
    /// Percent of the text size.
    pub edge_size: u32,
    pub box_color: u32,
    pub box_opacity: u32,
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
    pub fn new(config: &SubtitlesConfig, hint: &str) -> Self {
        Self {
            place: Place {
                x: config.x,
                y: config.y,
                width: config.width,
            },
            text_size: config.text_size,
            lines: config.lines as usize,
            transparency: config
                .transparency
                .min(*SubtitlesConfig::TRANSPARENCY.end()),
            inks: config.inks(),
            edge: config.edge,
            edge_color: config.edge_color.0,
            edge_size: config.edge_size.min(*SubtitlesConfig::EDGE_SIZE.end()),
            box_color: config.box_color.0,
            box_opacity: config.box_opacity.min(100),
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
    let range = SubtitlesConfig::LINES;
    (lines.max(0) as usize).clamp(*range.start() as usize, *range.end() as usize)
}

/// Left, top, right and lower edge, from the upper left corner of the box with the words.
type Rect = (i32, i32, i32, i32);

/// The height of a button, for 96 dots per inch.
pub const BUTTON: i32 = 24;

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
        // The bar and the lock are together above the box. The corner is beside it, so it covers no
        // words where the screen has room.
        let top = -side.min(at.1.max(0));
        let across = (5 * side / 2).min((size.0 - 3 * side).max(side));
        let left = (size.0 - across - side) / 2;
        let corner = (
            size.0.min(screen.0 - at.0 - side),
            (size.1 - side).min(screen.1 - at.1 - side),
        );
        let button = |x, y, width| (x, y, x + width, y + side);
        Self {
            size,
            mover: button(left, top, across),
            lock: button(left + across, top, side),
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
    /// Draws the buttons into a picture of [`Self::bounds`]: dark marks on something light with a
    /// dark edge, which can be seen over everything.
    pub fn draw(&self, pixels: &mut [u32], stride: usize) {
        const MARK: u32 = 0xff17_161f;
        const FACE: u32 = 0xffda_d7d0;
        const SHINE: u32 = 0xffff_ffff;
        const PADLOCK: [&[u8; 7]; 8] = [
            b"..###..", b".#...#.", b".#...#.", b"#######", b"#######", b"###.###", b"#######",
            b"#######",
        ];
        let bounds = self.bounds();
        let height = bounds.3 - bounds.1;
        for (part, area) in self.all() {
            let (wide, high) = (area.2 - area.0, area.3 - area.1);
            let line = (high / 16).max(1);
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
            fill(0, 0, wide, high, MARK);
            fill(line, line, wide - line, high - line, SHINE);
            fill(2 * line, 2 * line, wide - line, high - line, FACE);
            match part {
                Part::Move => {
                    let left = wide / 4;
                    for step in [-4, 0, 4] {
                        let top = high / 2 + (step - 1) * line;
                        fill(left, top, wide - left, top + 2 * line, MARK);
                    }
                }
                Part::Resize => {
                    let end = high - 4 * line;
                    for step in [0, 5 * line] {
                        for at in 0..(end - 4 * line - step).max(0) {
                            let (x, y) = (4 * line + step + at, end - 1 - at);
                            fill(x, y, x + 2 * line, y + 1, MARK);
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

/// The squared distance from each place to the nearest one where `cost` is low, for one row or
/// column. It takes the same time however far that is (Felzenszwalb and Huttenlocher).
fn spread(cost: &[f32], out: &mut [f32], places: &mut Vec<usize>, starts: &mut Vec<f32>) {
    places.clear();
    starts.clear();
    for (at, &here) in cost.iter().enumerate().filter(|(_, cost)| cost.is_finite()) {
        let square = |place: usize| (place * place) as f32;
        loop {
            let Some(&last) = places.last() else {
                starts.push(f32::NEG_INFINITY);
                break;
            };
            let meet = (here + square(at) - cost[last] - square(last)) / (2 * (at - last)) as f32;
            if meet > starts[places.len() - 1] {
                starts.push(meet);
                break;
            }
            places.pop();
            starts.pop();
        }
        places.push(at);
    }
    let mut nearest = 0;
    for (at, out) in out.iter_mut().enumerate() {
        while starts
            .get(nearest + 1)
            .is_some_and(|start| *start < at as f32)
        {
            nearest += 1;
        }
        *out = places.get(nearest).map_or(f32::INFINITY, |&place| {
            (at as f32 - place as f32).powi(2) + cost[place]
        });
    }
}
/// How far each pixel is from the words.
fn distances(mask: &[u32], width: usize) -> Vec<f32> {
    let height = mask.len() / width.max(1);
    let (mut places, mut starts) = (Vec::new(), Vec::new());
    // A pixel the words cover only partly is that much further away.
    let mut all: Vec<f32> = mask
        .iter()
        .map(|&covered| match covered {
            0 => f32::INFINITY,
            covered => (1.0 - covered as f32 / 255.0).powi(2),
        })
        .collect();
    let mut row = vec![0.0; width];
    for line in all.chunks_mut(width.max(1)) {
        spread(line, &mut row, &mut places, &mut starts);
        line.copy_from_slice(&row[..line.len()]);
    }
    let (mut column, mut out) = (vec![0.0; height], vec![0.0; height]);
    for x in 0..width {
        for y in 0..height {
            column[y] = all[y * width + x];
        }
        spread(&column, &mut out, &mut places, &mut starts);
        for y in 0..height {
            all[y * width + x] = out[y].sqrt();
        }
    }
    all
}
/// How much of the edge around the words covers each pixel.
fn edges(mask: &[u32], width: usize, look: &Look, line_height: i32) -> Vec<u32> {
    if look.edge == SubtitleEdge::None || mask.iter().all(|covered| *covered == 0) {
        return vec![0; mask.len()];
    }
    // A line is about a quarter taller than its text.
    let thick = (line_height as f32 / 1.25 * look.edge_size as f32 / 100.0).max(1.0);
    let far = distances(mask, width);
    let height = mask.len() / width.max(1);
    let shadow = look.edge == SubtitleEdge::Shadow;
    let shift = if shadow {
        (thick * 0.5).round() as usize
    } else {
        0
    };
    let mut edges = vec![0; mask.len()];
    for y in shift..height {
        for x in shift..width {
            let away = far[(y - shift) * width + x - shift];
            let strength = if shadow {
                1.3 * (1.0 - away / (thick * 1.6 + 1.0))
            } else {
                thick + 0.5 - away
            };
            edges[y * width + x] = (strength.clamp(0.0, 1.0) * 255.0) as u32;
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
    let edges = edges(&mask, width, look, line_height);
    let shown = if held {
        look.box_opacity.max(50)
    } else {
        look.box_opacity
    };
    let opacity = shown * 255 / 100;
    let parts = |color: u32| [color >> 16 & 255, color >> 8 & 255, color & 255];
    let (inks, edge_color, box_color) = (
        look.inks.map(parts),
        parts(look.edge_color),
        parts(look.box_color),
    );
    // The finished picture is faded, so that the edge does not show through the words.
    let solid = 100 - look.transparency.min(100);
    let faded = |value: u32| value * solid / 100;
    for y in 0..height {
        for x in 0..width {
            let pixel = pixels[y * stride + x];
            let (covered, edge) = (mask[y * width + x], edges[y * width + x]);
            let ink = inks[usize::from((pixel >> 8) & 255 > (pixel >> 16) & 255)];
            // The box, the edge over it, and the words on top.
            let over = |top: u32, amount: u32, under: u32| {
                top * amount / 255 + under * (255 - amount) / 255
            };
            let alpha = over(255, covered, over(255, edge, opacity));
            let channel = |index: usize| {
                let behind = over(edge_color[index], edge, box_color[index] * opacity / 255);
                faded(over(ink[index], covered, behind).min(alpha))
            };
            pixels[y * stride + x] =
                faded(alpha) << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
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
    ((line_height / 2).max(6), (line_height / 4).max(3))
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
    fn the_buttons_can_be_seen_over_everything() {
        for side in [BUTTON, 2 * BUTTON] {
            let handles = Handles::new((500, 500), (700, 60), side, (1920, 1080));
            let bounds = handles.bounds();
            let (wide, high) = (bounds.2 - bounds.0, bounds.3 - bounds.1);
            let mut pixels = vec![0; (wide * high) as usize];
            handles.draw(&mut pixels, wide as usize);
            for (part, area) in handles.all() {
                let mut seen = [0; 2];
                for y in area.1..area.3 {
                    for x in area.0..area.2 {
                        let pixel = pixels[((y - bounds.1) * wide + x - bounds.0) as usize];
                        assert_eq!(pixel >> 24, 255, "{part:?}");
                        seen[usize::from(pixel >> 8 & 255 > 160)] += 1;
                    }
                }
                let all = seen[0] + seen[1];
                // Both something dark and something light, whatever is behind.
                assert!(seen.iter().all(|part| part * 6 > all), "{part:?} {seen:?}");
            }
            if let Some(folder) = std::env::var_os("SUBTITLES_PICTURES") {
                let picture = image::RgbImage::from_fn(wide as u32, high as u32, |x, y| {
                    let pixel = pixels[(y * wide as u32 + x) as usize];
                    let behind = if x * 2 < wide as u32 {
                        0x10_1010
                    } else {
                        0xF4_F4F4
                    };
                    let color = if pixel == 0 { behind } else { pixel };
                    image::Rgb([(color >> 16) as u8, (color >> 8) as u8, color as u8])
                });
                let name = format!("buttons-{side}.png");
                picture
                    .save(std::path::Path::new(&folder).join(name))
                    .unwrap();
            }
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

    /// Compares with the slow way: look at every pixel of the words.
    #[test]
    fn the_edge_is_as_thick_and_as_colored_as_asked() {
        let (width, height) = (61, 41);
        let dots = [(30, 20), (31, 20), (12, 9)];
        for edge_size in [2, 16, 30] {
            let look = Look {
                inks: [0x11_2233, 0],
                edge: SubtitleEdge::Outline,
                edge_color: 0xff_8000,
                edge_size,
                ..Default::default()
            };
            let mut pixels = vec![0; (width * height) as usize];
            for (x, y) in dots {
                pixels[(y * width + x) as usize] = SETTLED_MASK;
            }
            finish(
                &mut pixels,
                width as usize,
                (width, height),
                &look,
                40,
                false,
            );
            let thick = (32.0 * edge_size as f32 / 100.0).max(1.0);
            for y in 0..height {
                for x in 0..width {
                    let away = dots
                        .iter()
                        .map(|dot| ((x - dot.0) as f32).hypot((y - dot.1) as f32))
                        .fold(f32::MAX, f32::min);
                    let pixel = pixels[(y * width + x) as usize];
                    if away == 0.0 {
                        assert_eq!(pixel, 0xff11_2233);
                    } else if away < thick - 0.5 {
                        assert_eq!(pixel, 0xffff_8000, "{edge_size} at {x},{y}");
                    } else if away > thick + 0.5 {
                        assert_eq!(pixel, 0, "{edge_size} at {x},{y}");
                    }
                }
            }
        }
    }

    /// Words, edge and box all fade alike, and keep their colors.
    #[test]
    fn transparency_fades_the_finished_picture() {
        let draw = |transparency| {
            let look = Look {
                transparency,
                inks: [0xff_ffff, 0xa9_c6e6],
                edge: SubtitleEdge::Outline,
                edge_color: 0xff_8000,
                edge_size: 16,
                box_color: 0x20_4060,
                box_opacity: 70,
                ..Default::default()
            };
            let mut pixels = vec![0; 30 * 20];
            pixels[10 * 30 + 8] = SETTLED_MASK;
            pixels[10 * 30 + 20] = UNSURE_MASK;
            finish(&mut pixels, 30, (30, 20), &look, 20, false);
            pixels
        };
        let solid = draw(0);
        assert_eq!(solid[10 * 30 + 8], 0xffff_ffff);
        for transparency in [40, 90] {
            for (before, after) in solid.iter().zip(draw(transparency)) {
                for shift in [24, 16, 8, 0] {
                    let part = |pixel: u32| pixel >> shift & 255;
                    assert_eq!(part(after), part(*before) * (100 - transparency) / 100);
                }
            }
        }
    }

    #[test]
    fn pixels_are_premultiplied() {
        let look = Look {
            inks: [0xff_ffff, 0xa9_c6e6],
            box_opacity: 50,
            edge: SubtitleEdge::None,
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
