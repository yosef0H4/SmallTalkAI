//! What the keyboard and the wrist buttons look like: the app's raised and sunken surfaces.
use crate::board::{Board, Held, Key, Language, Modifier, Named, Page, Rect, Talk, HIGH};
use crate::icons::Icon;
use crate::key_icons as pictures;
use crate::text::Text;
pub use smalltalkai::common::colors::{ON_BLUE, ON_THUMB, RED};
use smalltalkai::common::{
    colors::{self, Colors},
    dictation_waveform,
};
use smalltalkai::localization::tr;

/// The app's colours, and the one of a key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    colors: Colors,
    pub key: u32,
}
impl std::ops::Deref for Palette {
    type Target = Colors;
    fn deref(&self) -> &Colors {
        &self.colors
    }
}
pub const LIGHT: Palette = Palette {
    colors: colors::LIGHT,
    key: colors::LIGHT.lt,
};
pub const DARK: Palette = Palette {
    colors: colors::DARK,
    key: colors::DARK.lt,
};
/// Black, for headsets whose black pixels are off.
pub const OLED: Palette = Palette {
    colors: colors::OLED,
    key: colors::OLED.sh,
};
/// One line of an edge.
const EDGE: i32 = 4;

/// Pixels as 0xAARRGGBB.
pub struct Picture {
    pub wide: usize,
    pub high: usize,
    pub pixels: Vec<u32>,
    clip: Rect,
}
impl Picture {
    pub fn new(wide: u32, high: u32) -> Self {
        let (wide, high) = (wide as usize, high as usize);
        Self {
            wide,
            high,
            pixels: vec![0; wide * high],
            clip: Rect::new(0.0, 0.0, wide as f32, high as f32),
        }
    }
    /// The pixels of an area that can be drawn on: left, top, right, bottom.
    fn inside(&self, at: Rect) -> (usize, usize, usize, usize) {
        let clip = self.clip;
        let left = at.x.max(clip.x).max(0.0) as usize;
        let top = at.y.max(clip.y).max(0.0) as usize;
        let right = (at.x + at.w).min(clip.x + clip.w).max(0.0) as usize;
        let bottom = (at.y + at.h).min(clip.y + clip.h).max(0.0) as usize;
        (
            left,
            top,
            right.min(self.wide).max(left),
            bottom.min(self.high).max(top),
        )
    }
    pub fn fill(&mut self, at: Rect, color: u32) {
        let (left, top, right, bottom) = self.inside(at);
        for y in top..bottom {
            self.pixels[y * self.wide + left..y * self.wide + right].fill(color | 0xff00_0000);
        }
    }
    fn copy(&self, at: Rect) -> Vec<u32> {
        let (left, top, right, bottom) = self.inside(at);
        let rows = (top..bottom).map(|y| y * self.wide);
        rows.flat_map(|row| &self.pixels[row + left..row + right])
            .copied()
            .collect()
    }
    /// Lets the room show through an area, but not through what was written on it since `bare`,
    /// nor right around that. So it can be read in front of everything.
    fn fade(&mut self, at: Rect, bare: &[u32], alpha: u32) {
        const AROUND: usize = 5;
        const FULL: u32 = 24;
        let (left, top, right, bottom) = self.inside(at);
        let (wide, high) = (right - left, bottom - top);
        let ink = |pixels: &[u32], x: usize, y: usize| {
            pixels[(top + y) * self.wide + left + x] != bare[y * wide + x]
        };
        // How much ink is near: summed along the rows, and then down the columns.
        let mut along = vec![0_u32; wide * high];
        for y in 0..high {
            let mut sum = (0..AROUND.min(wide))
                .filter(|x| ink(&self.pixels, *x, y))
                .count() as u32;
            for x in 0..wide {
                if x + AROUND < wide {
                    sum += u32::from(ink(&self.pixels, x + AROUND, y));
                }
                along[y * wide + x] = sum;
                if x >= AROUND {
                    sum -= u32::from(ink(&self.pixels, x - AROUND, y));
                }
            }
        }
        let mut sums: Vec<u32> = vec![0; wide];
        for row in along.chunks(wide.max(1)).take(AROUND) {
            sums.iter_mut().zip(row).for_each(|(sum, new)| *sum += new);
        }
        for y in 0..high {
            for x in 0..wide {
                if y + AROUND < high {
                    sums[x] += along[(y + AROUND) * wide + x];
                }
                let near = sums[x].min(FULL);
                let pixel = &mut self.pixels[(top + y) * self.wide + left + x];
                if *pixel >> 24 == 255 {
                    *pixel = (alpha + (255 - alpha) * near / FULL) << 24 | (*pixel & 0xff_ffff);
                }
                if y >= AROUND {
                    sums[x] -= along[(y - AROUND) * wide + x];
                }
            }
        }
    }
    /// Nothing at all. The colour still counts a little, where SteamVR smooths the edges.
    fn clear(&mut self, at: Rect, color: u32) {
        let (left, top, right, bottom) = self.inside(at);
        for y in top..bottom {
            self.pixels[y * self.wide + left..y * self.wide + right].fill(color & 0xff_ffff);
        }
    }
    fn edge(&mut self, at: Rect, light: u32, shade: u32) {
        let e = EDGE as f32;
        self.fill(Rect::new(at.x, at.y, at.w, e), light);
        self.fill(Rect::new(at.x, at.y, e, at.h), light);
        self.fill(Rect::new(at.x, at.y + at.h - e, at.w, e), shade);
        self.fill(Rect::new(at.x + at.w - e, at.y, e, at.h), shade);
    }
    pub fn surface(&mut self, at: Rect, colors: &Palette, face: u32, surface: Surface) {
        let e = EDGE as f32;
        let inner = Rect::new(at.x + e, at.y + e, at.w - 2.0 * e, at.h - 2.0 * e);
        let p = colors;
        self.fill(at, face);
        let (outer, inside) = match surface {
            Surface::Raised => ((p.hi, p.dk), (p.lt, p.sh)),
            Surface::Pressed => ((p.dk, p.hi), (p.sh, p.lt)),
            Surface::Sunken => ((p.sh, p.hi), (p.dk, p.lt)),
        };
        self.edge(at, outer.0, outer.1);
        self.edge(inner, inside.0, inside.1);
    }
    /// Around what a pointer is over. More than a colour, so it is seen by everyone.
    pub fn frame(&mut self, at: Rect, color: u32) {
        self.edge(at, color, color);
        let inner = Rect::new(at.x + 1.0, at.y + 1.0, at.w - 2.0, at.h - 2.0);
        self.edge(inner, color, color);
    }
    fn dot(&mut self, x: usize, y: usize, color: u32, alpha: u32) {
        let under = &mut self.pixels[y * self.wide + x];
        let solid = *under >> 24;
        if solid == 0 {
            // Nothing is here, so there is nothing to mix with.
            *under = alpha << 24 | (color & 0xff_ffff);
            return;
        }
        let mix = |shift: u32| {
            let (new, old) = ((color >> shift) & 255, (*under >> shift) & 255);
            ((new * alpha + old * (255 - alpha) + 127) / 255) << shift
        };
        let solid = alpha + solid * (255 - alpha) / 255;
        *under = solid << 24 | mix(16) | mix(8) | mix(0);
    }
    /// Text in the middle of an area, or at one of its ends.
    pub fn text(
        &mut self,
        text: &mut Text,
        words: &str,
        at: Rect,
        size: f32,
        color: u32,
        place: Place,
    ) {
        let drawn = text.draw(words, size, color, at.w);
        let x = match place {
            Place::Middle => at.x + (at.w - drawn.wide as f32) / 2.0,
            Place::Start => at.x,
            Place::End => at.x + at.w - drawn.wide as f32,
        }
        .round();
        let y = (at.y + (at.h - drawn.high as f32) / 2.0).round();
        let area = Rect::new(x, y, drawn.wide as f32, drawn.high as f32);
        let (left, top, right, bottom) = self.inside(area);
        for row in top..bottom {
            for column in left..right {
                let (from_y, from_x) = ((row as f32 - y) as usize, (column as f32 - x) as usize);
                let pixel = drawn.pixels[from_y * drawn.wide + from_x];
                if pixel >> 24 != 0 {
                    self.dot(column, row, pixel, pixel >> 24);
                }
            }
        }
    }
    /// The sound that is heard, drawn like on the desktop and as large as fits. Returns false for
    /// a text that is no waveform.
    pub fn sound(&mut self, levels: &str, at: Rect, color: u32) -> bool {
        let Some(heights) = dictation_waveform::heights(levels) else {
            return false;
        };
        let size = |scale: i32| {
            dictation_waveform::drawing_size(heights.len(), move |value| value * scale)
        };
        let one = size(1);
        let scale = (at.w as i32 / one.0).min(at.h as i32 / one.1).max(1);
        let (wide, high) = size(scale);
        let left = (at.x + (at.w - wide as f32) / 2.0).round();
        let top = (at.y + (at.h - high as f32) / 2.0).round();
        for block in dictation_waveform::drawing(heights, |value| value * scale) {
            let [x, y, w, h] = block.map(|value| value as f32);
            self.fill(Rect::new(left + x, top + y, w, h), color);
        }
        true
    }
    /// Colours an area as far as each byte of a square mask says.
    pub fn mask(&mut self, mask: &[u8], side: usize, at: (f32, f32), color: u32) {
        let area = Rect::new(at.0, at.1, side as f32, side as f32);
        let (left, top, right, bottom) = self.inside(area);
        for y in top..bottom {
            for x in left..right {
                let from = (y as f32 - at.1) as usize * side + (x as f32 - at.0) as usize;
                if mask[from] > 0 {
                    self.dot(x, y, color, u32::from(mask[from]));
                }
            }
        }
    }
    /// A thick line with round ends.
    pub fn stroke(&mut self, from: (f32, f32), to: (f32, f32), thick: f32, color: u32) {
        let radius = thick / 2.0;
        let area = Rect::new(
            from.0.min(to.0) - radius - 1.0,
            from.1.min(to.1) - radius - 1.0,
            (from.0 - to.0).abs() + thick + 2.0,
            (from.1 - to.1).abs() + thick + 2.0,
        );
        let (left, top, right, bottom) = self.inside(area);
        let way = (to.0 - from.0, to.1 - from.1);
        let long = (way.0 * way.0 + way.1 * way.1).max(1e-6);
        for y in top..bottom {
            for x in left..right {
                let here = (x as f32 + 0.5 - from.0, y as f32 + 0.5 - from.1);
                let part = ((here.0 * way.0 + here.1 * way.1) / long).clamp(0.0, 1.0);
                let far = (here.0 - way.0 * part).hypot(here.1 - way.1 * part);
                let alpha = ((radius - far + 0.5).clamp(0.0, 1.0) * 255.0) as u32;
                if alpha > 0 {
                    self.dot(x, y, color, alpha);
                }
            }
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Surface {
    Raised,
    Pressed,
    Sunken,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Start,
    Middle,
    End,
}

/// All that decides how one key looks. A key is drawn again when this changes.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    at: Rect,
    surface: Option<Surface>,
    face: u32,
    ink: u32,
    label: String,
    /// Before the label, or alone.
    icon: Option<&'static Icon>,
    /// The label is a small word below the icon.
    below: bool,
    size: f32,
    place: Place,
    /// A small sign in the corner: what holding the key offers first.
    corner: String,
    /// In the other corner: what Ctrl does with the key.
    hint: Option<&'static Icon>,
    /// The text stands this much below the middle.
    lower: f32,
    hint_word: String,
    over: bool,
}

/// Around the keys, what the board cannot know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Around {
    /// The program that gets the text.
    pub target: String,
    /// The text that will be sent, when it is not the line that was typed.
    pub text: Option<String>,
    /// Something to tell the user, shown in place of the text.
    pub note: String,
    /// The moving bars while listening.
    pub waveform: String,
}

pub struct Painter {
    pub picture: Picture,
    text: Text,
    colors: Palette,
    background: bool,
    /// From 0, all through, to 255, solid.
    solid: u32,
    looks: Vec<Look>,
    trails: Vec<Vec<(f32, f32)>>,
}
impl Painter {
    pub fn new(colors: Palette) -> Self {
        Self {
            picture: Picture::new(1, HIGH),
            text: Text::new(),
            colors,
            background: false,
            solid: 255,
            looks: Vec::new(),
            trails: Vec::new(),
        }
    }
    pub fn set_colors(&mut self, colors: Palette) {
        if self.colors != colors {
            self.colors = colors;
            self.looks.clear();
        }
    }

    pub fn background(&self) -> bool {
        self.background
    }
    /// Whether there is a board behind the keys.
    pub fn set_background(&mut self, background: bool) {
        if self.background != background {
            self.background = background;
            self.looks.clear();
        }
    }

    /// `percent` of the room shows through the keys.
    pub fn set_transparency(&mut self, percent: u32) {
        let solid = 255 - percent.min(90) * 255 / 100;
        if self.solid != solid {
            self.solid = solid;
            self.looks.clear();
        }
    }

    /// Draws what changed, and tells which rows of the picture that is.
    pub fn draw(&mut self, board: &Board, around: &Around) -> Option<(u32, u32)> {
        if self.picture.wide != board.wide() as usize {
            self.picture = Picture::new(board.wide(), HIGH);
            self.looks.clear();
        }
        let looks = looks(board, around, &self.colors);
        let trails: Vec<Vec<(f32, f32)>> = board.trails().map(<[_]>::to_vec).collect();
        let all = looks.len() != self.looks.len()
            || trails != self.trails
            || looks
                .iter()
                .zip(&self.looks)
                .any(|(new, old)| new.at != old.at);
        let mut rows: Option<(f32, f32)> = None;
        if all {
            let whole = Rect::new(0.0, 0.0, self.picture.wide as f32, HIGH as f32);
            self.picture.clip = whole;
            if self.background {
                self.picture
                    .surface(whole, &self.colors, self.colors.face, Surface::Raised);
                if self.solid < 255 {
                    let bare = self.picture.copy(whole);
                    self.picture.fade(whole, &bare, self.solid);
                }
            } else {
                self.picture.clear(whole, self.colors.dk);
            }
            rows = Some((0.0, HIGH as f32));
        }
        for (at, look) in looks.iter().enumerate() {
            if !all && self.looks[at] == *look {
                continue;
            }
            let (top, bottom) = rows.unwrap_or((look.at.y, look.at.y));
            rows = Some((top.min(look.at.y), bottom.max(look.at.y + look.at.h)));
            self.key(look);
        }
        self.picture.clip = Rect::new(0.0, 0.0, self.picture.wide as f32, HIGH as f32);
        for trail in &trails {
            for pair in trail.windows(2) {
                self.picture
                    .stroke(pair[0], pair[1], 14.0, self.colors.thumb);
            }
        }
        self.looks = looks;
        self.trails = trails;
        rows.map(|(top, bottom)| (top.max(0.0) as u32, bottom.min(HIGH as f32) as u32))
    }

    fn key(&mut self, look: &Look) {
        self.picture.clip = look.at;
        let (at, colors) = (look.at, self.colors);
        if self.background {
            self.picture.fill(at, colors.face);
        } else {
            self.picture.clear(at, colors.dk);
        }
        let gap = 4.0;
        let at = Rect::new(at.x + gap, at.y + gap, at.w - 2.0 * gap, at.h - 2.0 * gap);
        // On its own in the air, everything needs something behind it.
        let alone = (!self.background).then_some(Surface::Raised);
        if let Some(surface) = look.surface.or(alone) {
            self.picture.surface(at, &colors, look.face, surface);
        }
        if look.over {
            self.picture.frame(at, colors.thumb);
        }
        if self.solid == 255 {
            return self.write(look, at);
        }
        let bare = self.picture.copy(look.at);
        self.write(look, at);
        // What is pointed at stands out.
        let solid = if look.over {
            255 - (255 - self.solid) / 3
        } else {
            self.solid
        };
        self.picture.fade(look.at, &bare, solid);
    }
    /// What is on a key.
    fn write(&mut self, look: &Look, at: Rect) {
        let colors = self.colors;
        let sunk = if look.surface == Some(Surface::Pressed) {
            3.0
        } else {
            0.0
        };
        let mut inner = Rect::new(
            at.x + 10.0 + sunk,
            at.y + sunk + look.lower,
            at.w - 20.0,
            at.h,
        );
        if let Some(icon) = look.icon {
            let middle = (at.x + sunk + at.w / 2.0, at.y + sunk + at.h / 2.0);
            if look.below {
                let middle = (middle.0, middle.1 - at.h * 0.14);
                icon.draw(&mut self.picture, middle, at.h * 0.5, look.ink);
                (inner.y, inner.h) = (inner.y + at.h * 0.66, at.h * 0.28);
            } else if look.label.is_empty() {
                let size = (at.h * 0.56).min(at.w * 0.6);
                icon.draw(&mut self.picture, middle, size, look.ink);
            } else {
                let size = at.h * 0.62;
                let middle = (inner.x + size * 0.7, inner.y + inner.h / 2.0);
                icon.draw(&mut self.picture, middle, size, look.ink);
                // Text in the middle keeps away by itself.
                let beside = if look.place == Place::Start {
                    size * 1.4
                } else {
                    size
                };
                (inner.x, inner.w) = (inner.x + beside, inner.w - beside);
            }
        }
        let sound = Rect::new(
            inner.x + 8.0,
            inner.y + 14.0,
            inner.w - 16.0,
            inner.h - 28.0,
        );
        if self.picture.sound(&look.label, sound, look.ink) {
            return;
        }
        self.picture.text(
            &mut self.text,
            &look.label,
            inner,
            look.size,
            look.ink,
            look.place,
        );
        if let Some(hint) = look.hint {
            let middle = (at.x + 26.0 + sunk, at.y + 24.0 + sunk);
            hint.draw(&mut self.picture, middle, 26.0, colors.hint);
        }
        if !look.hint_word.is_empty() {
            let corner = Rect::new(at.x + 10.0 + sunk, at.y + 6.0 + sunk, at.w - 50.0, 30.0);
            self.picture.text(
                &mut self.text,
                &look.hint_word,
                corner,
                22.0,
                colors.hint,
                Place::Start,
            );
        }
        if !look.corner.is_empty() {
            let corner = Rect::new(at.x + at.w - 38.0 + sunk, at.y + 6.0 + sunk, 28.0, 30.0);
            self.picture.text(
                &mut self.text,
                &look.corner,
                corner,
                22.0,
                colors.off,
                Place::End,
            );
        }
    }
}

fn looks(board: &Board, around: &Around, colors: &Palette) -> Vec<Look> {
    board
        .cells()
        .iter()
        .map(|cell| {
            let key = &cell.key;
            let over = board.is_over(key) && !matches!(key, Key::Line);
            let mut look = Look {
                at: cell.at,
                surface: Some(if board.is_down(key) {
                    Surface::Pressed
                } else {
                    Surface::Raised
                }),
                face: colors.face,
                ink: colors.ink,
                label: String::new(),
                icon: None,
                below: false,
                size: 34.0,
                place: Place::Middle,
                corner: String::new(),
                hint: None,
                hint_word: String::new(),
                lower: 0.0,
                over,
            };
            describe(&mut look, key, board, around, colors);
            look
        })
        .collect()
}

/// The words and colours of one key.
fn describe(look: &mut Look, key: &Key, board: &Board, around: &Around, colors: &Palette) {
    match key {
        Key::Text(text, others) => {
            look.label = board.cased(text);
            look.size = 54.0;
            look.face = colors.key;
            let small = |other: &&String| other.chars().all(char::is_numeric);
            let first = others.first().filter(|other| !small(other));
            look.corner = first.cloned().unwrap_or_default();
            if let Some(tool) = board.tool(text) {
                if board.held(Modifier::Ctrl) == Held::Off {
                    look.hint = tool_icon(tool);
                } else {
                    by_ctrl(look, tool_icon(tool), tr(&format!("vr.{tool}")), colors);
                }
            }
        }
        Key::Other(at) => {
            look.label = board.other(*at).to_owned();
            look.size = 50.0;
            if look.over {
                lit(look, colors);
            } else {
                look.face = colors.field;
            }
        }
        Key::Emoji(_) | Key::Found(_) => {
            look.label = match key {
                Key::Emoji(at) => board.emoji(*at),
                Key::Found(at) => board.found(*at),
                _ => "",
            }
            .to_owned();
            look.size = 58.0;
            // Their font draws them above the middle of a line.
            look.lower = 7.0;
            look.surface = look.over.then_some(Surface::Raised);
        }
        Key::Suggestion(at) => {
            look.label = board.suggestions.get(*at).cloned().unwrap_or_default();
            look.size = 40.0;
            look.over &= !look.label.is_empty();
        }
        Key::Line => line(look, board, around, colors),
        Key::Target => {
            look.label =
                smalltalkai::localization::format("vr.target", &[("place", &around.target)]);
            look.size = 28.0;
        }
        Key::Talk => talk(look, board, around, colors),
        Key::CancelTalk => {
            look.icon = Some(&pictures::CLOSE);
            look.face = RED;
            look.ink = ON_BLUE;
        }
        Key::Backspace => {
            look.icon = Some(&pictures::DELETE);
            if board.held(Modifier::Ctrl) == Held::Off {
                look.hint_word = tr("vr.word");
            } else {
                by_ctrl(look, look.icon, tr("vr.word"), colors);
            }
        }
        Key::Page(Page::Emoji) if board.page == Page::Emoji => {
            look.icon = Some(&pictures::EMOJI);
            look.surface = Some(Surface::Pressed);
            look.face = colors.thumb;
            look.ink = ON_THUMB;
        }
        Key::Enter => {
            look.icon = Some(if board.chat {
                &pictures::SEND
            } else {
                &pictures::ENTER
            });
            look.face = colors.thumb;
            look.ink = ON_THUMB;
        }
        Key::Mod(modifier) => held(look, *modifier, board, colors),
        Key::Shift => held(look, Modifier::Shift, board, colors),
        key if picture_of(key, board).is_some() => look.icon = picture_of(key, board),
        Key::Named(named) => {
            look.label = named.label().into();
            if matches!(named, Named::Left | Named::Right | Named::Up | Named::Down) {
                look.size = 44.0;
            }
        }
        Key::Search => {
            look.icon = Some(&pictures::SEARCH);
            look.label = tr("vr.emoji_search");
            look.surface = Some(Surface::Sunken);
            look.face = colors.field;
            look.ink = colors.off;
            look.size = 30.0;
        }
        Key::Group(group) => {
            look.icon = GROUP_ICONS.get(*group).copied();
            if board.emoji_page().0 == *group {
                look.surface = Some(Surface::Pressed);
                look.face = colors.thumb;
                look.ink = ON_THUMB;
            }
        }
        Key::NoneFound => {
            look.label = tr("vr.emoji_none");
            look.over = false;
        }
        Key::PageNumber => {
            let (_, page, count) = board.emoji_page();
            look.label = format!("{} / {count}", page + 1);
            look.surface = None;
            look.over = false;
        }
        Key::MoreBar => {
            (look.label, look.size) = plain(key, board);
            let page = if board.searching() {
                board.found_page()
            } else {
                board.bar_page().0
            };
            look.corner = (page + 1).to_string();
        }
        other => (look.label, look.size) = plain(other, board),
    }
}
fn plain(key: &Key, board: &Board) -> (String, f32) {
    match key {
        Key::Space => (
            tr(if board.language == Language::Arabic {
                "vr.arabic"
            } else {
                "vr.english"
            }),
            28.0,
        ),
        Key::Language => (
            if board.language == Language::Arabic {
                "EN"
            } else {
                "ع"
            }
            .into(),
            38.0,
        ),
        Key::Page(page) => match page {
            Page::Letters => (
                if board.language == Language::Arabic {
                    "ابج"
                } else {
                    "ABC"
                }
                .into(),
                34.0,
            ),
            Page::Symbols => ("?123".into(), 34.0),
            Page::More => ("~°€".into(), 34.0),
            Page::Emoji => (String::new(), 46.0),
        },
        Key::MoreBar => ("›".into(), 54.0),
        Key::Turn(by) => (if *by < 0 { "‹" } else { "›" }.into(), 60.0),
        _ => (String::new(), 34.0),
    }
}
/// With Ctrl on, a key shows what that does, and its letter in the corner.
fn by_ctrl(look: &mut Look, icon: Option<&'static Icon>, name: String, colors: &Palette) {
    look.corner = std::mem::replace(&mut look.label, name);
    look.icon = icon;
    look.below = true;
    look.size = 25.0;
    look.ink = colors.hint;
}
/// In the order of the groups of the emoji.
static GROUP_ICONS: [&Icon; crate::emoji::GROUPS] = [
    &pictures::RECENT,
    &pictures::EMOJI,
    &pictures::PEOPLE,
    &pictures::ANIMALS,
    &pictures::FOOD,
    &pictures::TRAVEL,
    &pictures::ACTIVITIES,
    &pictures::OBJECTS,
    &pictures::SYMBOLS,
    &pictures::FLAGS,
];
fn tool_icon(name: &str) -> Option<&'static Icon> {
    Some(match name {
        "all" => &pictures::SELECT,
        "undo" => &pictures::UNDO,
        "redo" => &pictures::REDO,
        "cut" => &pictures::CUT,
        "copy" => &pictures::COPY,
        "paste" => &pictures::PASTE,
        _ => return None,
    })
}
/// Keys that are a picture and no words.
fn picture_of(key: &Key, board: &Board) -> Option<&'static Icon> {
    Some(match key {
        Key::Repeat => &pictures::REPEAT,
        Key::Page(Page::Emoji) => &pictures::EMOJI,
        Key::Close | Key::EndSearch => &pictures::CLOSE,
        Key::Ctrl(_, name) => return tool_icon(name),
        Key::Smaller => &pictures::SMALLER,
        Key::Larger => &pictures::LARGER,
        Key::Narrower => &pictures::NARROWER,
        Key::Wider => &pictures::WIDER,
        Key::Flatter => &pictures::FLATTER,
        Key::Bent => &pictures::BENT,
        Key::Fainter => &pictures::FAINTER,
        Key::Clearer => &pictures::CLEARER,
        Key::Move => &pictures::MOVE,
        // With one language, nobody needs to be told which.
        Key::Space if !board.both_languages() => &pictures::SPACE,
        Key::Named(named) => match named {
            Named::PrintScreen => &pictures::PRINT_SCREEN,
            Named::Menu => &pictures::MENU_KEY,
            Named::PlayPause => &pictures::PLAY_PAUSE,
            Named::Previous => &pictures::PREVIOUS,
            Named::Next => &pictures::SKIP,
            Named::Mute => &pictures::MUTE,
            Named::VolumeDown => &pictures::VOLUME_DOWN,
            Named::VolumeUp => &pictures::VOLUME_UP,
            _ => return None,
        },
        _ => return None,
    })
}
fn lit(look: &mut Look, colors: &Palette) {
    look.face = colors.blue;
    look.ink = ON_BLUE;
}
fn held(look: &mut Look, modifier: Modifier, board: &Board, colors: &Palette) {
    look.label = match modifier {
        Modifier::Ctrl => "Ctrl",
        Modifier::Alt => "Alt",
        Modifier::Win | Modifier::Shift => "",
    }
    .into();
    look.icon = match (modifier, board.held(modifier)) {
        (Modifier::Win, _) => Some(&pictures::WINDOWS),
        (Modifier::Shift, Held::Off) => Some(&pictures::SHIFT),
        (Modifier::Shift, Held::Once) => Some(&pictures::SHIFT_ON),
        (Modifier::Shift, Held::Locked) => Some(&pictures::SHIFT_LOCK),
        _ => None,
    };
    match board.held(modifier) {
        Held::Off if modifier == Modifier::Ctrl => look.ink = colors.hint,
        Held::Off => {}
        Held::Once => {
            look.surface = Some(Surface::Pressed);
            look.face = colors.thumb;
            look.ink = ON_THUMB;
        }
        Held::Locked => {
            look.surface = Some(Surface::Pressed);
            lit(look, colors);
        }
    }
}
fn line(look: &mut Look, board: &Board, around: &Around, colors: &Palette) {
    look.surface = Some(Surface::Sunken);
    look.face = colors.field;
    look.size = 36.0;
    if board.searching() && around.note.is_empty() {
        look.icon = Some(&pictures::SEARCH);
        look.label = board.line().to_owned();
        if look.label.is_empty() {
            look.label = tr("vr.emoji_search");
            look.ink = colors.off;
        }
        look.place = Place::Start;
        return;
    }
    let shown = if around.note.is_empty() {
        around.text.as_deref().unwrap_or(board.line())
    } else {
        &around.note
    };
    if !around.note.is_empty() {
        look.ink = colors.off;
    }
    look.label = shown.replace('\n', " ");
    let first = shown.chars().find(|c| c.is_alphabetic());
    let arabic = first.is_some_and(crate::words::is_arabic);
    look.place = if arabic { Place::End } else { Place::Start };
}
fn talk(look: &mut Look, board: &Board, around: &Around, colors: &Palette) {
    look.size = 36.0;
    look.label = match board.talk {
        Talk::Off => tr("vr.talk"),
        Talk::Writing => tr("vr.writing"),
        Talk::Listening => around.waveform.clone(),
    };
    match board.talk {
        Talk::Off => {
            look.icon = Some(&pictures::RECORD);
            look.face = colors.thumb;
            look.ink = ON_THUMB;
        }
        Talk::Listening => {
            look.surface = Some(Surface::Pressed);
            lit(look, colors);
        }
        Talk::Writing => {}
    }
}
#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::board::tests::{at, board};

    /// Set VR_PICTURES to a folder to look at the result.
    pub fn save(picture: &Picture, name: &str) {
        let Some(folder) = std::env::var_os("VR_PICTURES") else {
            return;
        };
        let bytes = picture
            .pixels
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]);
        image::RgbaImage::from_raw(picture.wide as u32, picture.high as u32, bytes.collect())
            .unwrap()
            .save(std::path::Path::new(&folder).join(format!("{name}.png")))
            .unwrap();
    }

    #[test]
    fn only_what_changed_is_drawn_and_it_is_the_same_as_drawing_all() {
        let mut board = board();
        let around = Around {
            target: "Notepad".into(),
            ..Default::default()
        };
        let mut painter = Painter::new(DARK);
        assert_eq!(painter.draw(&board, &around), Some((0, HIGH)));
        assert_eq!(painter.draw(&board, &around), None);
        let shift = at(&board, &Key::Shift);
        board.point(0, Some(shift), 0.0);
        let (top, bottom) = painter.draw(&board, &around).unwrap();
        assert!(bottom - top <= 112, "{top}..{bottom}");
        board.press(0, shift, 10.0);
        board.release(0, 20.0);
        board.point(0, None, 30.0);
        painter.draw(&board, &around);
        let mut fresh = Painter::new(DARK);
        fresh.draw(&board, &around);
        assert!(painter.picture.pixels == fresh.picture.pixels);
        save(&painter.picture, "shift");
    }

    #[test]
    fn without_a_background_only_the_keys_are_there() {
        let mut board = board();
        let mut painter = Painter::new(DARK);
        painter.draw(&board, &Around::default());
        let shows = |painter: &Painter, at: (f32, f32)| {
            painter.picture.pixels[at.1 as usize * painter.picture.wide + at.0 as usize] >> 24
        };
        let letter = |cell: &&crate::board::Cell| matches!(&cell.key, Key::Text(t, _) if t == "a");
        let a = board.cells().iter().find(letter).unwrap().at.middle();
        let beside = (a.0, 842.0);
        assert_eq!(shows(&painter, a), 255);
        assert_eq!(shows(&painter, beside), 0);
        // Pressing there does nothing.
        assert_eq!(board.key_at(beside), None);
        board.press(0, beside, 0.0);
        board.release(0, 50.0);
        assert_eq!(board.take(), []);
        board.point(0, None, 60.0);
        painter.set_background(true);
        painter.draw(&board, &Around::default());
        assert!(painter
            .picture
            .pixels
            .iter()
            .all(|pixel| pixel >> 24 == 255));
    }

    #[test]
    fn the_room_shows_through_the_keys_but_not_through_their_letters() {
        let board = board();
        let mut painter = Painter::new(LIGHT);
        painter.set_transparency(70);
        painter.draw(&board, &Around::default());
        let letter = |cell: &&crate::board::Cell| matches!(&cell.key, Key::Text(t, _) if t == "h");
        let at = board.cells().iter().find(letter).unwrap().at;
        let alpha = |x: f32, y: f32| {
            painter.picture.pixels[y as usize * painter.picture.wide + x as usize] >> 24
        };
        // Away from the letter, and through its left line.
        assert_eq!(alpha(at.x + 20.0, at.y + at.h - 20.0), 255 - 70 * 255 / 100);
        let middle = at.middle();
        assert!((-40..40).any(|x| alpha(middle.0 + x as f32, middle.1) == 255));
        assert_eq!(
            alpha(at.x + 1.0, at.y + 1.0),
            0,
            "between the keys is nothing"
        );
        save(&painter.picture, "see-through");
        let mut dark = Painter::new(DARK);
        dark.set_transparency(70);
        dark.draw(&board, &Around::default());
        save(&dark.picture, "see-through-dark");
    }

    #[test]
    fn a_louder_voice_makes_higher_bars() {
        let count = |levels: &str| {
            let mut picture = Picture::new(300, 80);
            let drawn = picture.sound(levels, Rect::new(0.0, 0.0, 300.0, 80.0), ON_BLUE);
            let filled = picture.pixels.iter().filter(|pixel| **pixel != 0).count();
            (drawn, filled)
        };
        let (quiet, loud) = (count("▁▁▁▁▁"), count("▂▅▇▅▂"));
        assert!(
            quiet.0 && quiet.1 > 0 && loud.1 > 3 * quiet.1,
            "{quiet:?} {loud:?}"
        );
        assert_eq!(count("Writing…"), (false, 0));
        assert_eq!(count(""), (false, 0));
    }

    #[test]
    fn every_key_has_something_on_it() {
        for (name, colors) in [("dark", DARK), ("light", LIGHT), ("oled", OLED)] {
            let mut painter = Painter::new(colors);
            let mut board = board();
            for (page, key) in [
                ("letters", None),
                ("symbols", Some(Key::Page(Page::Symbols))),
                ("more", Some(Key::Page(Page::More))),
                ("arabic", Some(Key::Language)),
                ("emoji", Some(Key::Page(Page::Emoji))),
                ("search", Some(Key::Search)),
            ] {
                if let Some(key) = key {
                    if matches!(key, Key::Language) {
                        let back = at(&board, &Key::Page(Page::Letters));
                        board.press(0, back, 0.0);
                        board.release(0, 1.0);
                    }
                    let place = at(&board, &key);
                    board.press(0, place, 0.0);
                    board.release(0, 1.0);
                    board.point(0, None, 2.0);
                }
                if page == "search" {
                    board.spoken(if name == "dark" { "birthday" } else { "قلب" });
                }
                painter.draw(
                    &board,
                    &Around {
                        target: "VRChat".into(),
                        ..Default::default()
                    },
                );
                for cell in board.cells() {
                    let area = cell.at;
                    if matches!(cell.key, Key::Line | Key::Suggestion(_))
                        || !area.has((cell.at.x, cell.at.y))
                        || !area.has((cell.at.x + cell.at.w - 1.0, cell.at.y + cell.at.h - 1.0))
                    {
                        continue;
                    }
                    let mut shades = std::collections::HashSet::new();
                    for y in (cell.at.y + 14.0) as usize..(cell.at.y + cell.at.h - 14.0) as usize {
                        for x in
                            (cell.at.x + 14.0) as usize..(cell.at.x + cell.at.w - 14.0) as usize
                        {
                            shades.insert(painter.picture.pixels[y * painter.picture.wide + x]);
                        }
                    }
                    assert!(shades.len() > 1, "{page} {:?} is empty", cell.key);
                }
                save(&painter.picture, &format!("{name}-{page}"));
            }
        }
    }
}
