//! What the subtitle window looks like, shared by Windows and Linux. Platforms only measure and
//! draw text, and put the finished pixels on the screen.
use super::live::Caption;

const INK: [u32; 3] = [0xff, 0xff, 0xff];
/// Words that may still change.
const UNSURE: [u32; 3] = [0xa9, 0xc6, 0xe6];
const BACKGROUND: [u32; 3] = [0x17, 0x16, 0x1f];
const FRAME: u32 = 0xff3b_7ab8;
/// Text is drawn in these on black, so each pixel says how much of both covers it.
pub const SETTLED_MASK: u32 = 0xff_0000;
pub const UNSURE_MASK: u32 = 0x00_ff00;

/// What the user did to the window itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touched {
    Moved(Place),
    /// Pressed the lock, so the window lets clicks through again.
    Locked,
}

/// Where and how subtitles are shown, from the settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    pub place: Place,
    pub text_size: u32,
    pub lines: usize,
    pub background: u32,
    /// Shown while the window can be moved and nobody speaks.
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
            background: config.background,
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

/// The button that locks the window, shown while it can be moved.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lock {
    x: i32,
    y: i32,
    side: i32,
}
impl Lock {
    /// In the upper right corner, as tall as a line of text.
    pub fn new(width: i32, line_height: i32) -> Self {
        let side = line_height.max(18);
        Self {
            x: width - side - padding(line_height).0.max(10),
            y: padding(line_height).1.max(4),
            side,
        }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.side).contains(&x) && (self.y..self.y + self.side).contains(&y)
    }
    /// How much narrower the text is, so that it never runs under the button.
    fn room(self) -> i32 {
        self.side + 6
    }
    /// A raised button with a padlock.
    fn draw(self, pixels: &mut [u32], stride: usize, size: (i32, i32)) {
        const LIGHT: u32 = 0xffff_ffff;
        const DARK: u32 = 0xff17_161f;
        const FACE: u32 = 0xffd8_d5cd;
        const PADLOCK: [&[u8; 9]; 11] = [
            b"..#####..",
            b".##...##.",
            b".#.....#.",
            b".#.....#.",
            b"#########",
            b"#ooooooo#",
            b"#ooo#ooo#",
            b"#ooo#ooo#",
            b"#ooo#ooo#",
            b"#ooooooo#",
            b"#########",
        ];
        let mut put = |x: i32, y: i32, color: u32| {
            if (0..size.0).contains(&x) && (0..size.1).contains(&y) {
                pixels[y as usize * stride + x as usize] = color;
            }
        };
        let last = self.side - 1;
        for y in 0..=last {
            for x in 0..=last {
                let color = if x == last || y == last {
                    DARK
                } else if x == 0 || y == 0 {
                    LIGHT
                } else {
                    FACE
                };
                put(self.x + x, self.y + y, color);
            }
        }
        let scale = ((self.side - 5) / 11).max(1);
        let left = self.x + (self.side - 9 * scale) / 2;
        let top = self.y + (self.side - 11 * scale) / 2;
        for y in 0..11 * scale {
            for x in 0..9 * scale {
                match PADLOCK[(y / scale) as usize][(x / scale) as usize] {
                    b'#' => put(left + x, top + y, DARK),
                    b'o' => put(left + x, top + y, FRAME),
                    _ => {}
                }
            }
        }
    }
}

/// How wide a line of text may be.
pub fn text_width(width: i32, line_height: i32, lock: Option<Lock>) -> i32 {
    (width - 2 * padding(line_height).0 - lock.map_or(0, Lock::room)).max(1)
}

/// Turns drawn text into transparent, premultiplied pixels.
pub fn finish(
    pixels: &mut [u32],
    stride: usize,
    size: (i32, i32),
    look: &Look,
    lock: Option<Lock>,
) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let coverage = |pixel: u32| ((pixel >> 16) & 255).max((pixel >> 8) & 255);
    let mask: Vec<u32> = pixels
        .chunks(stride)
        .take(height)
        .flat_map(|row| &row[..width])
        .copied()
        .collect();
    let at = |x: usize, y: usize| mask[y * width + x];
    let background = if lock.is_some() {
        look.background.max(50)
    } else {
        look.background
    } * 255
        / 100;
    for y in 0..height {
        for x in 0..width {
            let pixel = at(x, y);
            // A thin dark edge keeps words readable on a light picture.
            let mut edge = coverage(pixel);
            if background < 230 {
                for (x, y) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                    (x + 1, y + 1),
                ] {
                    if x < width && y < height {
                        edge = edge.max(coverage(at(x, y)));
                    }
                }
            }
            let behind = background.max(edge * 9 / 10);
            let covered = coverage(pixel);
            let ink = if (pixel >> 8) & 255 > (pixel >> 16) & 255 {
                UNSURE
            } else {
                INK
            };
            let alpha = covered + behind * (255 - covered) / 255;
            let channel = |index: usize| {
                (ink[index] * covered + BACKGROUND[index] * behind * (255 - covered) / 255) / 255
            };
            pixels[y * stride + x] = alpha << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
        }
    }
    if let Some(lock) = lock {
        let line = 2.min(width).min(height);
        let grip = (height / 3).max(line);
        for y in 0..height {
            let row = &mut pixels[y * stride..y * stride + width];
            if y < line || y >= height - line {
                row.fill(FRAME);
            }
            // The sides are wider in the middle, where they can be pulled.
            let side = if y >= (height - grip) / 2 && y < (height + grip) / 2 {
                3 * line
            } else {
                line
            };
            row[..side.min(width)].fill(FRAME);
            row[width - side.min(width)..].fill(FRAME);
        }
        lock.draw(pixels, stride, size);
    }
}

/// Space around the text, for one text height.
pub fn padding(line_height: i32) -> (i32, i32) {
    ((line_height / 2).max(6), (line_height / 5).max(3))
}

/// What the window shows now, or nothing at all.
pub fn shown(caption: &Caption, look: &Look, unlocked: bool) -> Option<Caption> {
    if !caption.is_empty() {
        return Some(caption.clone());
    }
    unlocked.then(|| Caption {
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
    fn the_lock_stays_clear_of_the_text_and_the_edge() {
        for line_height in [12, 24, 90] {
            let lock = Lock::new(600, line_height);
            assert!(padding(line_height).0 + text_width(600, line_height, Some(lock)) <= lock.x);
            assert!(lock.x + lock.side <= 590);
            assert!(lock.contains(lock.x, lock.y) && !lock.contains(lock.x - 1, lock.y));
        }
    }

    #[test]
    fn pixels_are_premultiplied() {
        let look = Look {
            background: 50,
            ..Default::default()
        };
        let mut pixels = vec![0, SETTLED_MASK, UNSURE_MASK, 0, 0, 0, 0, 0];
        finish(&mut pixels, 4, (4, 2), &look, None);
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
