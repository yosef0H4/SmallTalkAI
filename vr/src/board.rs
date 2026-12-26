//! What the keyboard does: where its keys are, and what pressing, holding, swiping and scrolling
//! mean. It knows nothing about VR or about the program that gets the text, so tests can use it.
use crate::emoji::{Emoji, Uses, GROUPS};
use crate::glide::{Engine, Glide, Places};
use crate::words::{letter, Before, Behind, LETTERS};
use serde::Deserialize;
pub use smalltalkai::config::BarKey as Named;
use std::collections::VecDeque;
use std::sync::Arc;

/// How many letter keys fit beside each other: ten letters, and what stands around them on a desk.
const ACROSS: f32 = 13.0;
/// Each is this many pixels at the normal width.
const UNIT: f32 = 156.0;
pub const MARGIN: f32 = 20.0;
pub const HIGH: u32 = 952;
const LINE: f32 = 80.0;
const BAR: f32 = 96.0;
const STRIP: f32 = 88.0;
const NUMBERS: f32 = 100.0;
const ROW: f32 = 112.0;
const HANDLE: f32 = 80.0;
/// The bar shows this many keys at a time, and one that turns to the next ones.
const SUGGESTIONS: usize = 5;
/// The emoji have the place of all the keys, so many beside and below each other.
const EMOJI_ACROSS: usize = 13;
const EMOJI_DOWN: usize = 4;
const EMOJI_COUNT: usize = EMOJI_ACROSS * EMOJI_DOWN;
/// More than this nobody looks through.
const FOUND: usize = 120;
/// Both lasers and both hands.
pub const POINTERS: usize = 4;

/// Held this long, a key repeats or shows its other letters.
const HOLD: f64 = 420.0;
const REPEAT: f64 = 60.0;
/// These are pixels, as the hand does not shake more on a wider keyboard.
/// A swipe starts only when the pointer has clearly left the key, as pressing shakes the hand.
const SWIPE: f32 = 66.0;
/// Shorter than this, a press is a tap even if the hand moved a key further.
const QUICK: f64 = 150.0;
/// Pulling the trigger turns the controller a little, just before the press arrives.
const PULL: f64 = 90.0;
const PULLED: f32 = 54.0;
/// A laser that stays this near for this long is resting, in pixels and milliseconds.
const STILL: f32 = 12.0;
const RESTS: f64 = 30.0;
/// One flick of the stick turns one page.
const FLICK: f64 = 280.0;
/// What is remembered of the text, for suggestions.
const LONGEST: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, at: (f32, f32)) -> bool {
        at.0 >= self.x && at.1 >= self.y && at.0 < self.x + self.w && at.1 < self.y + self.h
    }
    pub fn middle(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Alt,
    Win,
    Shift,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Held {
    #[default]
    Off,
    /// For the next key.
    Once,
    Locked,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    Char(char),
    Named(Named),
}
/// What the board wants done.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Text(String),
    /// Take back this many characters.
    Back(usize),
    Key(Press, Vec<Modifier>),
    /// End the line, or send it.
    Enter,
    Talk,
    CancelTalk,
    Repeat,
    Close,
    /// Write to the other place: the computer or the game's chat.
    Target,
    /// The pointer took the board, and moves it until it lets go.
    Grab(usize),
    Bigger(i32),
    Wider(i32),
    Fainter(i32),
    /// The sides come nearer, or go back.
    Bend(i32),
    /// The pointer's hand should feel this: a key passed, or a key pressed.
    Feel(usize, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Letters,
    Symbols,
    More,
    Emoji,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    Arabic,
}
impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Arabic => "ar",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Talk {
    #[default]
    Off,
    Listening,
    Writing,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    /// Writes its text; holding it offers others.
    Text(String, Vec<String>),
    Shift,
    Backspace,
    Space,
    Enter,
    Page(Page),
    Language,
    Talk,
    CancelTalk,
    /// Writes what was said last once more.
    Repeat,
    Target,
    Line,
    Close,
    Mod(Modifier),
    Named(Named),
    /// A letter with Ctrl, by the name of what it does.
    Ctrl(char, &'static str),
    Suggestion(usize),
    Other(usize),
    Emoji(usize),
    /// Goes to a group of the emoji.
    Group(usize),
    /// Looks for an emoji by its name. The letters come back and write into the search.
    Search,
    /// One that was found.
    Found(usize),
    NoneFound,
    EndSearch,
    /// Turns to other keys of the bar. Nothing slides, as a press must never be taken for one.
    MoreBar,
    /// Turns the pages of the emoji.
    Turn(i32),
    /// Shows which page of the emoji this is.
    PageNumber,
    Smaller,
    Larger,
    Narrower,
    Wider,
    Flatter,
    Bent,
    Fainter,
    Clearer,
    Move,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub at: Rect,
    pub key: Key,
}

#[derive(Deserialize)]
struct Layout {
    #[serde(rename = "widthUnits")]
    width: f32,
    #[serde(rename = "numberRow")]
    numbers: Option<Row>,
    rows: Vec<Row>,
}
#[derive(Deserialize)]
struct Row {
    keys: Vec<Spec>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Spec {
    text: String,
    alternates: Vec<String>,
    action: String,
    only: Vec<String>,
}
impl Spec {
    fn writes(&self) -> bool {
        !self.text.is_empty() && self.only.is_empty()
    }
}
impl Row {
    /// The keys that write something. The others have places of their own here.
    fn texts(&self) -> impl Iterator<Item = Key> + '_ {
        self.keys.iter().filter(|spec| spec.writes()).map(|spec| {
            // The digits have a row of their own, always.
            let digit = |text: &String| text.chars().all(|c| c.is_ascii_digit());
            let others = spec.alternates.iter().filter(|text| !digit(text));
            Key::Text(spec.text.clone(), others.cloned().collect())
        })
    }
}
macro_rules! asset {
    ($name:literal) => {
        include_str!(concat!("../../android/keyboard/src/main/assets/", $name))
    };
}
fn layout(page: Page, language: Language) -> Layout {
    let text = match (page, language) {
        (Page::Symbols, _) => asset!("layouts/code.json"),
        (Page::More, _) => asset!("layouts/more.json"),
        (Page::Letters, Language::Arabic) => asset!("layouts/text_arabic.json"),
        _ => asset!("layouts/text_qwerty.json"),
    };
    serde_json::from_str(text).expect("the keyboard's own layouts are valid")
}
/// Ctrl with these is known to everyone, in both alphabets by their place, as in the Android
/// keyboard's `CtrlTool`. Their keys tell what they do.
const TOOLS: [(char, char, &str); 6] = [
    ('a', 'ش', "all"),
    ('z', 'ذ', "undo"),
    ('x', 'ء', "cut"),
    ('c', 'ؤ', "copy"),
    ('v', 'ر', "paste"),
    ('y', 'غ', "redo"),
];
/// The Latin letter on the key where a real keyboard has this Arabic one. Programs know shortcuts
/// only by those.
fn latin(c: char) -> char {
    const ARABIC: &str = "ضصثقفعهخحشسيبلاتنمىة";
    const LATIN: &str = "qwertuiopasdfghjklnm";
    let tool = TOOLS.iter().find(|tool| tool.1 == c).map(|tool| tool.0);
    let place = || ARABIC.chars().position(|arabic| arabic == c);
    tool.or_else(|| LATIN.chars().nth(place()?)).unwrap_or(c)
}
fn bar_key(key: Named) -> Key {
    let tool = |name| {
        let (letter, _, name) = TOOLS.iter().find(|tool| tool.2 == name).unwrap();
        Key::Ctrl(*letter, name)
    };
    match key {
        Named::Talk => Key::Talk,
        Named::Repeat => Key::Repeat,
        Named::Language => Key::Language,
        Named::Emoji => Key::Page(Page::Emoji),
        Named::Ctrl => Key::Mod(Modifier::Ctrl),
        Named::Alt => Key::Mod(Modifier::Alt),
        Named::Win => Key::Mod(Modifier::Win),
        Named::Shift => Key::Mod(Modifier::Shift),
        Named::SelectAll => tool("all"),
        Named::Undo => tool("undo"),
        Named::Redo => tool("redo"),
        Named::Cut => tool("cut"),
        Named::Copy => tool("copy"),
        Named::Paste => tool("paste"),
        Named::Backspace => Key::Backspace,
        Named::Enter => Key::Enter,
        Named::Space => Key::Space,
        other => Key::Named(other),
    }
}
/// Keys that go on while they are held, as on a real keyboard.
fn repeats(key: Named) -> bool {
    use Named::*;
    matches!(
        key,
        Left | Right | Up | Down | Delete | PageUp | PageDown | VolumeDown | VolumeUp
    )
}

/// Special keys of the bar that are there on each of its pages.
fn stays(key: &Key) -> bool {
    matches!(
        key,
        Key::Talk | Key::Repeat | Key::Language | Key::Page(Page::Emoji)
    )
}

enum Doing {
    /// Waits to see what it becomes. Acts when let go.
    Tap,
    /// Has acted already.
    Done,
    Repeat(f64),
    Swipe(Box<Glide>, Vec<(f32, f32)>),
    /// Shows a key's other letters.
    Others,
    Grab,
}
struct Down {
    key: Key,
    from: (f32, f32),
    since: f64,
    doing: Doing,
}
#[derive(Default)]
struct Pointer {
    at: Option<(f32, f32)>,
    over: Option<Key>,
    down: Option<Down>,
    /// Where it was lately, and when.
    lately: VecDeque<(f64, (f32, f32))>,
}

/// What the last step wrote, while it can still be changed as a whole.
#[derive(Clone, PartialEq, Default)]
enum Last {
    #[default]
    Typed,
    /// A whole word and a space, from a swipe or a suggestion.
    Word(String),
    /// Space changed the first word into the second.
    Fixed(String, String),
    /// The space after a word was added, not typed.
    Spaced,
}

/// While an emoji is looked for, the keys write what is looked for into `Board::line`. This is what
/// was there before.
struct Search {
    line: String,
    last: Last,
}

pub struct Board {
    unit: f32,
    pub language: Language,
    pub page: Page,
    pub shift: Held,
    pub talk: Talk,
    /// Whether what is written goes to the game's chat.
    pub chat: bool,
    pub suggestions: Vec<String>,
    mods: [Held; 3],
    /// The pages of the bar and of the emoji, and when the stick turned one.
    bar: usize,
    bar_keys: Vec<Key>,
    /// What the user types in, one or two.
    languages: Vec<Language>,
    emoji_page: usize,
    turned: f64,
    /// Read when they are first wanted.
    emoji: Option<Arc<Emoji>>,
    /// The pages of the emoji: the group, which page of it, and what is on it.
    emoji_pages: Vec<(usize, usize, Vec<&'static str>)>,
    pub uses: Uses,
    search: Option<Search>,
    found: Vec<&'static str>,
    found_page: usize,
    engine: Option<Arc<Engine>>,
    pointers: [Pointer; POINTERS],
    others: Vec<String>,
    others_at: (f32, f32),
    line: String,
    last: Last,
    shift_at: f64,
    cells: Vec<Cell>,
    out: Vec<Out>,
}

impl Board {
    pub fn new(language: Language) -> Self {
        let mut board = Self {
            unit: UNIT,
            language,
            page: Page::Letters,
            shift: Held::Off,
            talk: Talk::Off,
            chat: false,
            suggestions: Vec::new(),
            mods: [Held::Off; 3],
            bar: 0,
            bar_keys: Named::USUAL.map(bar_key).to_vec(),
            languages: vec![language],
            emoji_page: 0,
            turned: f64::MIN,
            emoji: None,
            emoji_pages: Vec::new(),
            uses: Uses::default(),
            search: None,
            found: Vec::new(),
            found_page: 0,
            engine: None,
            pointers: Default::default(),
            others: Vec::new(),
            others_at: (0.0, 0.0),
            line: String::new(),
            last: Last::Typed,
            shift_at: f64::MIN,
            cells: Vec::new(),
            out: Vec::new(),
        };
        board.place();
        board
    }

    // What is shown.

    pub fn wide(&self) -> u32 {
        (ACROSS * self.unit + 2.0 * MARGIN).round() as u32
    }
    /// In percent of the normal width. The height stays, so the keys change their shape.
    pub fn set_width(&mut self, percent: u32) {
        let unit = UNIT * percent as f32 / 100.0;
        if self.unit != unit {
            self.unit = unit;
            self.others.clear();
            self.place();
        }
    }
    pub fn set_languages(&mut self, languages: Vec<Language>) {
        if self.languages != languages {
            self.languages = languages;
            if !self.languages.contains(&self.language) {
                self.act(&Key::Language, 0.0);
            }
            self.place();
        }
    }
    pub fn both_languages(&self) -> bool {
        self.languages.len() > 1
    }
    /// The keys of the bar.
    pub fn set_bar(&mut self, bar: &[Named]) {
        let bar: Vec<Key> = bar.iter().copied().map(bar_key).collect();
        if self.bar_keys != bar {
            self.bar_keys = bar;
            self.bar = 0;
            self.others.clear();
            self.place();
        }
    }
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }
    /// The page of the bar that is shown, and how many there are.
    pub fn bar_page(&self) -> (usize, usize) {
        let (_, turning, each) = self.bar();
        (self.bar, turning.len().div_ceil(each).max(1))
    }
    /// The keys of the bar that stay, those that are turned, and how many of these fit.
    fn bar(&self) -> (Vec<&Key>, Vec<&Key>, usize) {
        let shown = |key: &&Key| **key != Key::Language || self.both_languages();
        let (stay, turning): (Vec<&Key>, Vec<&Key>) = self
            .bar_keys
            .iter()
            .filter(shown)
            .partition(|key| stays(key));
        let room = ACROSS - stay.iter().map(|key| Self::wide_on_bar(key)).sum::<f32>();
        // One place is for the key that turns.
        let all = turning.len() as f32 <= room;
        let each = if all { room } else { room - 1.0 }.max(1.0) as usize;
        (stay, turning, each)
    }
    fn wide_on_bar(key: &Key) -> f32 {
        if *key == Key::Talk {
            2.5
        } else {
            1.0
        }
    }
    /// The group of the emoji that is shown, its page, and how many it has.
    pub fn emoji_page(&self) -> (usize, usize, usize) {
        let Some((group, page, _)) = self.emoji_pages.get(self.emoji_page) else {
            return (0, 0, 1);
        };
        let count = self.emoji_pages.iter().filter(|p| p.0 == *group).count();
        (*group, *page, count)
    }
    pub fn searching(&self) -> bool {
        self.search.is_some()
    }
    pub fn found(&self, at: usize) -> &'static str {
        self.found.get(at).copied().unwrap_or_default()
    }
    pub fn found_page(&self) -> usize {
        self.found_page
    }
    /// What was typed, also while an emoji is looked for.
    pub fn typed(&self) -> &str {
        self.search
            .as_ref()
            .map_or(&self.line, |before| &before.line)
    }
    pub fn line(&self) -> &str {
        &self.line
    }
    pub fn emoji(&self, at: usize) -> &'static str {
        let page = self.emoji_pages.get(self.emoji_page);
        page.and_then(|page| page.2.get(at).copied())
            .unwrap_or_default()
    }
    pub fn other(&self, at: usize) -> &str {
        self.others.get(at).map_or("", String::as_str)
    }
    pub fn held(&self, modifier: Modifier) -> Held {
        match modifier {
            Modifier::Shift => self.shift,
            other => self.mods[other as usize],
        }
    }
    pub fn is_over(&self, key: &Key) -> bool {
        self.pointers.iter().any(|p| p.over.as_ref() == Some(key))
    }
    pub fn is_down(&self, key: &Key) -> bool {
        self.pointers.iter().any(|p| {
            p.down
                .as_ref()
                .is_some_and(|down| down.key == *key && !matches!(down.doing, Doing::Swipe(..)))
        })
    }
    /// The paths of the swipes going on.
    pub fn trails(&self) -> impl Iterator<Item = &[(f32, f32)]> {
        self.pointers
            .iter()
            .filter_map(|p| match &p.down.as_ref()?.doing {
                Doing::Swipe(_, trail) => Some(trail.as_slice()),
                _ => None,
            })
    }
    pub fn is_held(&self) -> bool {
        self.pointers.iter().any(|p| p.down.is_some())
    }
    /// The name of what Ctrl does with a letter, where that works.
    pub fn tool(&self, text: &str) -> Option<&'static str> {
        let mut letters = text.chars();
        let letter = letters.next().filter(|_| letters.next().is_none())?;
        TOOLS
            .iter()
            .find(|tool| tool.0 == letter || tool.1 == letter)
            .map(|tool| tool.2)
            .filter(|_| !self.searching())
            // What the chat can do too.
            .filter(|name| !self.chat || *name == "undo" || cfg!(windows) && *name == "paste")
    }
    /// How a letter key looks and writes now.
    pub fn cased(&self, text: &str) -> String {
        if self.shift == Held::Off || self.page != Page::Letters {
            text.to_owned()
        } else {
            text.to_uppercase()
        }
    }

    fn place(&mut self) {
        let mut cells = Vec::with_capacity(96);
        let mut add = |x: f32, y: f32, w: f32, h: f32, key: Key| {
            cells.push(Cell {
                at: Rect::new(x, y, w, h),
                key,
            });
        };
        let unit = self.unit;
        let right = MARGIN + ACROSS * unit;
        let mut y = MARGIN;
        let ends = right - unit;
        let searching = self.searching();
        let top = if searching {
            (Key::Page(Page::Emoji), Key::EndSearch)
        } else {
            (Key::Target, Key::Close)
        };
        add(MARGIN, y, 2.5 * unit, LINE, top.0);
        add(
            MARGIN + 2.5 * unit,
            y,
            (ACROSS - 3.5) * unit,
            LINE,
            Key::Line,
        );
        add(ends, y, unit, LINE, top.1);
        y += LINE;
        let (mut stay, turning, each) = self.bar();
        if searching {
            stay.retain(|key| matches!(key, Key::Talk | Key::Language));
        }
        let mut x = MARGIN;
        for key in stay {
            let wide = Self::wide_on_bar(key) * unit;
            // As on the phone: one place to say it again, or to stop saying it.
            let key = match key {
                Key::Repeat if self.talk != Talk::Off => Key::CancelTalk,
                key => key.clone(),
            };
            add(x, y, wide, BAR, key);
            x += wide;
        }
        if searching {
            // What was found fills this row and the next one.
            let first = self.found_beside();
            let wide = (ends - x) / first as f32;
            let from = self.found_page * (first + EMOJI_ACROSS);
            for at in from..(from + first + EMOJI_ACROSS).min(self.found.len()) {
                let (row, column) = match at - from {
                    at if at < first => (0, at),
                    at => (1, at - first),
                };
                if row == 0 {
                    add(x + column as f32 * wide, y, wide, BAR, Key::Found(at));
                } else {
                    let x = MARGIN + column as f32 * unit;
                    add(x, y + BAR, unit, STRIP, Key::Found(at));
                }
            }
            if self.found.is_empty() {
                add(x, y, ends - x, BAR, Key::NoneFound);
            } else if self.found.len() > first + EMOJI_ACROSS {
                add(ends, y, unit, BAR, Key::MoreBar);
            }
        } else {
            let more = turning.len() > each;
            let wide = if more { (ends - x) / each as f32 } else { unit };
            for key in turning.into_iter().skip(self.bar * each).take(each) {
                add(x, y, wide, BAR, key.clone());
                x += wide;
            }
            if more {
                add(ends, y, unit, BAR, Key::MoreBar);
            }
            let y = y + BAR;
            if self.page == Page::Emoji {
                let search = ACROSS - GROUPS as f32;
                add(MARGIN, y, search * unit, STRIP, Key::Search);
                for group in 0..GROUPS {
                    let x = MARGIN + (search + group as f32) * unit;
                    add(x, y, unit, STRIP, Key::Group(group));
                }
            } else {
                let part = ACROSS * unit / SUGGESTIONS as f32;
                for at in 0..SUGGESTIONS {
                    add(
                        MARGIN + at as f32 * part,
                        y,
                        part,
                        STRIP,
                        Key::Suggestion(at),
                    );
                }
            }
        }
        y += BAR + STRIP;

        if self.page == Page::Emoji {
            // They have the place of all keys. Only what goes with them is below.
            let high = (NUMBERS + 3.0 * ROW) / EMOJI_DOWN as f32;
            let count = self
                .emoji_pages
                .get(self.emoji_page)
                .map_or(0, |p| p.2.len());
            for at in 0..count {
                let x = MARGIN + (at % EMOJI_ACROSS) as f32 * unit;
                let y = y + (at / EMOJI_ACROSS) as f32 * high;
                add(x, y, unit, high, Key::Emoji(at));
            }
            let y = y + NUMBERS + 3.0 * ROW;
            let mut x = MARGIN;
            for (key, wide) in [
                (Key::Page(Page::Letters), 1.5),
                (Key::Turn(-1), 1.0),
                (Key::PageNumber, 1.25),
                (Key::Turn(1), 1.0),
                (Key::Space, 4.75),
                (Key::Backspace, 1.5),
                (Key::Enter, 2.0),
            ] {
                add(x, y, wide * unit, ROW, key);
                x += wide * unit;
            }
        } else {
            self.place_keys(y, &mut add);
        }

        let y = HIGH as f32 - MARGIN - HANDLE;
        // Changes nobody makes by accident: apart from the keys, and with words on them.
        let wide = 1.1 * unit;
        for (at, key) in [Key::Smaller, Key::Larger, Key::Narrower, Key::Wider]
            .into_iter()
            .enumerate()
        {
            add(MARGIN + at as f32 * wide, y, wide, HANDLE, key);
        }
        let grip = ACROSS * unit - 8.0 * wide;
        add(MARGIN + 4.0 * wide, y, grip, HANDLE, Key::Move);
        for (at, key) in [Key::Flatter, Key::Bent, Key::Fainter, Key::Clearer]
            .into_iter()
            .enumerate()
        {
            add(right - (4 - at) as f32 * wide, y, wide, HANDLE, key);
        }
        for at in 0..self.others.len() {
            let x = self.others_at.0 + at as f32 * self.unit;
            add(x, self.others_at.1, self.unit, ROW, Key::Other(at));
        }
        self.cells = cells;
    }

    /// How many found emoji have a place in the row of the bar.
    fn found_beside(&self) -> usize {
        let kept = self.bar_keys.iter().filter(|key| match key {
            Key::Talk => true,
            Key::Language => self.both_languages(),
            _ => false,
        });
        (ACROSS - 1.0 - kept.map(Self::wide_on_bar).sum::<f32>()) as usize
    }
    fn found_pages(&self) -> usize {
        let each = self.found_beside() + EMOJI_ACROSS;
        self.found.len().div_ceil(each).max(1)
    }

    /// The keys that write, from the row with the numbers to the one with the space key.
    fn place_keys(&self, mut y: f32, add: &mut impl FnMut(f32, f32, f32, f32, Key)) {
        let unit = self.unit;
        // The letters are the phone's. Around them stands what a desktop keyboard has there.
        let layout = layout(self.page, self.language);
        let rows: Vec<&Row> = layout.numbers.iter().chain(&layout.rows).collect();
        let (bottom, rows) = rows.split_last().expect("a layout has rows");
        let other_page = match self.page {
            Page::Letters => Page::Symbols,
            _ => Page::Letters,
        };
        for (index, row) in rows.iter().enumerate() {
            let high = if index == 0 { NUMBERS } else { ROW };
            let mut texts: Vec<Key> = row.texts().collect();
            if index == 0 && self.searching() {
                // Words to look for, right above the letters. No emoji is called by a number.
                texts = (0..SUGGESTIONS).map(Key::Suggestion).collect();
            }
            let count = texts.len() as f32;
            let across = if index == 0 { count } else { layout.width };
            let wide = 10.0 * unit / across;
            let (left, after): (Vec<Key>, Vec<Key>) = match index {
                0 => (vec![Key::Named(Named::Escape)], vec![Key::Backspace]),
                1 => (
                    vec![Key::Named(Named::Tab)],
                    vec![Key::Named(Named::Delete)],
                ),
                2 => (vec![Key::Page(other_page)], vec![Key::Enter]),
                _ => (
                    match self.page {
                        Page::Letters => vec![Key::Shift],
                        Page::Symbols => vec![Key::Page(Page::More), Key::Shift],
                        _ => vec![Key::Page(Page::Symbols), Key::Shift],
                    },
                    [Named::Home, Named::Up, Named::End]
                        .map(Key::Named)
                        .to_vec(),
                ),
            };
            let free = ACROSS * unit - count * wide;
            let after_wide = match index {
                0 | 1 => 1.5 * unit,
                2 => free / 2.0,
                _ => 3.0 * unit,
            };
            let mut x = MARGIN;
            let mut put = |keys: Vec<Key>, wide: f32| {
                let each = wide / keys.len().max(1) as f32;
                for key in keys {
                    add(x, y, each, high, key);
                    x += each;
                }
            };
            put(left, free - after_wide);
            put(texts, count * wide);
            put(after, after_wide);
            y += high;
        }
        let is_space = |spec: &Spec| spec.action == "space";
        let before = bottom.keys.iter().take_while(|spec| !is_space(spec));
        let before = before.filter(|spec| spec.writes()).count();
        let mut row = vec![
            (Key::Mod(Modifier::Ctrl), 1.5),
            (Key::Mod(Modifier::Win), 1.25),
            (Key::Mod(Modifier::Alt), 1.25),
        ];
        let at_space = row.len() + before;
        row.extend(bottom.texts().map(|key| (key, 1.0)));
        row.extend([Named::Left, Named::Down, Named::Right].map(|key| (Key::Named(key), 1.0)));
        let taken: f32 = row.iter().map(|key| key.1).sum();
        row.insert(at_space, (Key::Space, ACROSS - taken));
        let mut x = MARGIN;
        for (key, wide) in row {
            add(x, y, wide * unit, ROW, key);
            x += wide * unit;
        }
    }

    pub fn key_at(&self, at: (f32, f32)) -> Option<Key> {
        // The last one is on top.
        self.cells
            .iter()
            .rev()
            .find(|cell| cell.at.has(at))
            .map(|cell| cell.key.clone())
    }
    fn places(&self) -> Places {
        let mut places = [None; LETTERS];
        for cell in &self.cells {
            if let Key::Text(text, _) = &cell.key {
                let mut letters = text.chars();
                if let (Some(slot), None) = (letters.next().and_then(letter), letters.next()) {
                    let (x, y) = cell.at.middle();
                    places[slot] = Some(self.in_keys(x, y));
                }
            }
        }
        places
    }
    fn in_keys(&self, x: f32, y: f32) -> (f32, f32) {
        let across = if self.language == Language::Arabic {
            11.0
        } else {
            10.0
        };
        (x * across / (10.0 * self.unit), y / ROW)
    }

    // What the user does.

    /// A key pressed elsewhere, such as on the hand.
    pub fn tap(&mut self, key: &Key) {
        self.act(key, 0.0);
    }
    pub fn take(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }
    pub fn set_engine(&mut self, engine: Option<Arc<Engine>>) {
        self.engine = engine;
        self.suggest();
    }
    pub fn set_talk(&mut self, talk: Talk) {
        if self.talk != talk {
            self.talk = talk;
            self.place();
        }
    }
    /// The text is no longer behind the cursor: another window, or another place in it.
    pub fn forget_line(&mut self) {
        if let Some(before) = &mut self.search {
            before.line.clear();
            before.last = Last::Typed;
            return;
        }
        self.line.clear();
        self.last = Last::Typed;
        self.suggest();
    }

    // Looking for an emoji.

    fn emoji_list(&mut self) -> Arc<Emoji> {
        let list = self.emoji.get_or_insert_with(|| Arc::new(Emoji::new()));
        Arc::clone(list)
    }
    fn start_search(&mut self) {
        self.emoji_list();
        self.search = Some(Search {
            line: std::mem::take(&mut self.line),
            last: std::mem::take(&mut self.last),
        });
        self.page = Page::Letters;
        self.shift = Held::Off;
        self.suggest();
    }
    pub fn end_search(&mut self) {
        if let Some(before) = self.search.take() {
            (self.line, self.last) = (before.line, before.last);
            self.found.clear();
            self.suggest();
            self.place();
        }
    }
    /// Shows what the search finds now.
    fn look_up(&mut self) {
        let list = self.emoji_list();
        self.found = list.find(&self.line, &self.uses, FOUND);
        self.found_page = 0;
        let arabic = self.language == Language::Arabic;
        self.suggestions = list.suggest(&self.line, arabic, SUGGESTIONS);
        self.place();
    }
    /// The search stays, as a second one is often wanted.
    fn write_emoji(&mut self, emoji: &str) {
        if emoji.is_empty() {
            return;
        }
        self.uses.count(emoji);
        if let Some(before) = &mut self.search {
            before.line.push_str(emoji);
            before.last = Last::Typed;
            self.out.push(Out::Text(emoji.to_owned()));
        } else {
            self.append(emoji);
            self.last = Last::Typed;
            self.suggest();
        }
    }

    /// The pointer is at a place, or nowhere.
    pub fn point(&mut self, id: usize, at: Option<(f32, f32)>, now: f64) {
        let over = at.and_then(|at| self.key_at(at));
        let pointer = &mut self.pointers[id];
        pointer.at = at;
        if let Some(at) = at {
            pointer.lately.push_back((now, at));
            while pointer.lately.front().is_some_and(|p| now - p.0 > PULL) {
                pointer.lately.pop_front();
            }
        } else {
            pointer.lately.clear();
        }
        if pointer.over != over {
            let felt = over.is_some()
                && !matches!(over, Some(Key::Line | Key::PageNumber | Key::NoneFound));
            let swiping = matches!(
                pointer.down,
                Some(Down {
                    doing: Doing::Swipe(..) | Doing::Grab,
                    ..
                })
            );
            pointer.over = over;
            if felt && !swiping {
                self.out.push(Out::Feel(id, false));
            }
        }
        let (Some(at), Some(mut down)) = (at, self.pointers[id].down.take()) else {
            return;
        };
        let moved = (at.0 - down.from.0, at.1 - down.from.1);
        match &mut down.doing {
            Doing::Tap => match &down.key {
                Key::Text(..) if moved.0.hypot(moved.1) > SWIPE => {
                    if let Some(glide) = self.start_swipe(&down, at, now) {
                        down.doing = Doing::Swipe(Box::new(glide), vec![down.from, at]);
                    }
                }
                _ => {}
            },
            Doing::Swipe(glide, trail) => {
                let (x, y) = self.in_keys(at.0, at.1);
                glide.add(x, y, (now - down.since) as f32);
                let last = trail.last().copied().unwrap_or(at);
                if (at.0 - last.0).hypot(at.1 - last.1) >= 6.0 {
                    trail.push(at);
                    if trail.len() % 4 == 0 {
                        if let Some(word) = glide.preview(self.behind()) {
                            let word = self
                                .engine
                                .as_ref()
                                .map(|e| e.words.spelled(word).to_owned());
                            self.suggestions = word.into_iter().collect();
                        }
                    }
                }
            }
            _ => {}
        }
        self.pointers[id].down = Some(down);
    }

    fn start_swipe(&self, down: &Down, at: (f32, f32), now: f64) -> Option<Glide> {
        let Key::Text(text, _) = &down.key else {
            return None;
        };
        let letters = self.page == Page::Letters && text.chars().all(|c| letter(c).is_some());
        if !letters || self.mods.iter().any(|held| *held != Held::Off) {
            return None;
        }
        let engine = Arc::clone(self.engine.as_ref()?);
        let from = self.in_keys(down.from.0, down.from.1);
        let mut glide = Glide::new(engine, self.places(), from.0, from.1);
        let (x, y) = self.in_keys(at.0, at.1);
        glide.add(x, y, (now - down.since) as f32);
        Some(glide)
    }

    /// Where the pointer was before the trigger moved it. A hand that touches has no trigger.
    fn meant(&self, id: usize, at: (f32, f32)) -> (f32, f32) {
        if id >= 2 {
            return at;
        }
        let far = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let lately = &self.pointers[id].lately;
        // The first place it rested at. Before that, the aim was still on its way.
        let rested = lately.iter().enumerate().find(|(index, (since, place))| {
            let soon = lately.iter().skip(index + 1);
            far(*place, at) < PULLED
                && soon
                    .take_while(|(time, _)| time - since <= RESTS)
                    .all(|(_, next)| far(*next, *place) < STILL)
        });
        rested.map_or(at, |(_, (_, place))| *place)
    }

    pub fn press(&mut self, id: usize, at: (f32, f32), now: f64) {
        self.point(id, Some(at), now);
        let at = self.meant(id, at);
        // The other hand has not let go yet, but was first.
        for other in 0..POINTERS {
            let tapping = |p: &Pointer| {
                matches!(
                    &p.down,
                    Some(Down {
                        doing: Doing::Tap,
                        key: Key::Text(..),
                        ..
                    })
                )
            };
            if other != id && tapping(&self.pointers[other]) {
                let down = self.pointers[other].down.as_mut().unwrap();
                down.doing = Doing::Done;
                let key = down.key.clone();
                self.act(&key, now);
            }
        }
        let Some(key) = self.key_at(at) else {
            return;
        };
        self.out.push(Out::Feel(id, true));
        let doing = match key {
            Key::Text(..)
            | Key::Mod(_)
            | Key::Named(_)
            | Key::Ctrl(..)
            | Key::Emoji(_)
            | Key::Found(_) => Doing::Tap,
            // Or holding it would go on into the text.
            Key::Backspace if self.searching() && self.line.is_empty() => {
                self.end_search();
                Doing::Done
            }
            Key::Backspace => {
                let once = self.for_one_key();
                self.act(&key, now);
                if once {
                    Doing::Done
                } else {
                    Doing::Repeat(now + HOLD)
                }
            }
            Key::Smaller
            | Key::Larger
            | Key::Narrower
            | Key::Wider
            | Key::Flatter
            | Key::Bent
            | Key::Fainter
            | Key::Clearer => {
                self.act(&key, now);
                Doing::Repeat(now + HOLD)
            }
            Key::Move => {
                self.out.push(Out::Grab(id));
                Doing::Grab
            }
            Key::Line => Doing::Done,
            _ => {
                self.act(&key, now);
                Doing::Done
            }
        };
        self.pointers[id].down = Some(Down {
            key,
            from: at,
            since: now,
            doing,
        });
    }

    pub fn release(&mut self, id: usize, now: f64) {
        let Some(down) = self.pointers[id].down.take() else {
            return;
        };
        match down.doing {
            Doing::Tap => self.act(&down.key, now),
            Doing::Swipe(glide, trail) => {
                let far = trail.iter().fold(0.0, |far: f32, at| {
                    far.max((at.0 - down.from.0).hypot(at.1 - down.from.1))
                });
                if now - down.since < QUICK && far < 1.1 * self.unit {
                    self.act(&down.key, now);
                } else {
                    self.swiped(*glide);
                }
            }
            Doing::Others => {
                let picked = match self.pointers[id].over {
                    Some(Key::Other(at)) => Some(at),
                    // Let go without moving.
                    ref over if over.as_ref() == Some(&down.key) => Some(0),
                    _ => None,
                };
                let text = picked.map(|at| self.other(at).to_owned());
                self.others.clear();
                self.place();
                if let Some(text) = text {
                    self.write(&text);
                }
            }
            _ => {}
        }
    }
    /// The pointer is gone, for example because the board was closed.
    pub fn leave(&mut self, id: usize) {
        self.pointers[id] = Pointer::default();
        if !self.others.is_empty() && !self.is_held() {
            self.others.clear();
            self.place();
        }
    }

    /// The thumbstick: positive moves on. One flick is one page, however long it is held.
    pub fn scroll(&mut self, across: f32, down: f32, now: f64) {
        let by = if across.abs() > down.abs() {
            across
        } else {
            down
        };
        if by.abs() < 0.02 {
            return;
        }
        let still = now - self.turned > FLICK;
        self.turned = now;
        if still {
            self.turn(if by > 0.0 { 1 } else { -1 });
        }
    }
    /// The emoji when they are shown, or else the bar. Goes around at the ends, and with the emoji
    /// also from one group to the next.
    fn turn(&mut self, by: i32) {
        let (pages, found_pages) = (self.bar_page().1, self.found_pages());
        let (page, count) = if self.page == Page::Emoji {
            (&mut self.emoji_page, self.emoji_pages.len())
        } else if self.searching() {
            (&mut self.found_page, found_pages)
        } else {
            (&mut self.bar, pages)
        };
        *page = (*page as i32 + by).rem_euclid(count.max(1) as i32) as usize;
        self.place();
    }

    /// Called often while a key is held.
    pub fn tick(&mut self, now: f64) {
        let once = self.for_one_key();
        for id in 0..POINTERS {
            let Some(down) = self.pointers[id].down.as_mut() else {
                continue;
            };
            let key = down.key.clone();
            let held = now - down.since >= HOLD;
            match &mut down.doing {
                // Taking back the search does not go on into the text.
                Doing::Repeat(_)
                    if key == Key::Backspace && self.search.is_some() && self.line.is_empty() => {}
                Doing::Repeat(next) if now >= *next => {
                    *next = now + REPEAT;
                    self.act(&key, now);
                }
                Doing::Tap if held => match &key {
                    Key::Named(named) if repeats(*named) => {
                        down.doing = if once {
                            Doing::Done
                        } else {
                            Doing::Repeat(now + REPEAT)
                        };
                        self.act(&key, now);
                    }
                    Key::Text(_, others) if !others.is_empty() => {
                        down.doing = Doing::Others;
                        self.open_others(&key, others.clone());
                        self.out.push(Out::Feel(id, true));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
    fn open_others(&mut self, key: &Key, mut others: Vec<String>) {
        others.truncate(10);
        let Some(cell) = self.cells.iter().find(|cell| cell.key == *key) else {
            return;
        };
        let wide = others.len() as f32 * self.unit;
        let x = (cell.at.middle().0 - self.unit / 2.0)
            .min(self.wide() as f32 - MARGIN - wide)
            .max(MARGIN);
        self.others_at = (x, cell.at.y - ROW);
        self.others = others.iter().map(|text| self.cased(text)).collect();
        self.place();
    }

    fn act(&mut self, key: &Key, now: f64) {
        match key {
            Key::Text(text, _) => {
                let text = self.cased(text);
                self.write(&text);
            }
            Key::Emoji(at) => {
                self.write_emoji(self.emoji(*at));
            }
            Key::Found(at) => self.write_emoji(self.found(*at)),
            Key::Group(group) => {
                let first = self.emoji_pages.iter().position(|p| p.0 == *group);
                self.emoji_page = first.unwrap_or(0);
                self.place();
            }
            Key::Search => self.start_search(),
            Key::EndSearch => self.end_search(),
            Key::Named(Named::Escape) if self.searching() && !self.any_mod() => self.end_search(),
            Key::Enter if self.searching() => {
                // The best one, or without words back to typing.
                if self.line.trim().is_empty() {
                    self.end_search();
                } else {
                    self.write_emoji(self.found(0));
                }
            }
            Key::Space => self.space(),
            Key::Backspace => self.backspace(),
            Key::Enter => {
                if self.any_mod() {
                    self.send(Press::Named(Named::Enter));
                } else {
                    self.out.push(Out::Enter);
                    self.forget_line();
                }
            }
            Key::Shift | Key::Mod(Modifier::Shift) => {
                self.shift = match self.shift {
                    Held::Off => Held::Once,
                    Held::Once if now - self.shift_at < 450.0 => Held::Locked,
                    _ => Held::Off,
                };
                self.shift_at = now;
            }
            // Twice is the key by itself, which opens the Start menu.
            Key::Mod(Modifier::Win) if self.held(Modifier::Win) == Held::Once => {
                self.mods[Modifier::Win as usize] = Held::Off;
                self.send(Press::Named(Named::Win));
            }
            Key::Mod(modifier) => {
                let held = &mut self.mods[*modifier as usize];
                *held = match held {
                    Held::Off => Held::Once,
                    Held::Once => Held::Locked,
                    Held::Locked => Held::Off,
                };
            }
            Key::Named(named) => self.send(Press::Named(*named)),
            Key::Ctrl(letter, _) => {
                self.out
                    .push(Out::Key(Press::Char(*letter), vec![Modifier::Ctrl]));
                self.forget_line();
            }
            Key::Page(page) => {
                // The emoji key of the bar also leads back.
                let page = match page {
                    Page::Emoji if self.page == Page::Emoji => &Page::Letters,
                    page => page,
                };
                self.page = *page;
                self.others.clear();
                if *page == Page::Emoji {
                    self.end_search();
                    self.emoji_page = 0;
                    // In the order of now. It stays while they are open, so nothing moves.
                    let groups = self.emoji_list().groups(&self.uses, EMOJI_COUNT);
                    let pages = |(group, all): (usize, &Vec<&'static str>)| {
                        let pages = all.chunks(EMOJI_COUNT).enumerate();
                        let page = move |(page, some): (usize, &[&'static str])| {
                            (group, page, some.to_vec())
                        };
                        pages.map(page).collect::<Vec<_>>()
                    };
                    self.emoji_pages = groups.iter().enumerate().flat_map(pages).collect();
                }
                self.place();
            }
            Key::Language => {
                self.language = match self.language {
                    Language::English => Language::Arabic,
                    Language::Arabic => Language::English,
                };
                self.engine = None;
                self.shift = Held::Off;
                self.suggest();
                self.place();
            }
            Key::Suggestion(at) => self.pick(*at),
            Key::Talk => self.out.push(Out::Talk),
            Key::CancelTalk => self.out.push(Out::CancelTalk),
            Key::Repeat => self.out.push(Out::Repeat),
            Key::Target => self.out.push(Out::Target),
            Key::Close => self.out.push(Out::Close),
            Key::Smaller => self.out.push(Out::Bigger(-1)),
            Key::Larger => self.out.push(Out::Bigger(1)),
            Key::Narrower => self.out.push(Out::Wider(-1)),
            Key::Wider => self.out.push(Out::Wider(1)),
            Key::Flatter => self.out.push(Out::Bend(-1)),
            Key::Bent => self.out.push(Out::Bend(1)),
            Key::Fainter => self.out.push(Out::Fainter(1)),
            Key::Clearer => self.out.push(Out::Fainter(-1)),
            Key::MoreBar => self.turn(1),
            Key::Turn(by) => self.turn(*by),
            Key::Line | Key::Move | Key::Other(_) | Key::PageNumber | Key::NoneFound => {}
        }
    }

    /// Whether a modifier is on for the next key only. That key then does not go on while it is
    /// held, or Shift and an arrow would lose what they selected.
    fn for_one_key(&self) -> bool {
        self.mods.contains(&Held::Once) || self.shift == Held::Once
    }
    fn any_mod(&self) -> bool {
        self.mods.iter().any(|held| *held != Held::Off)
    }
    /// A key as such, with the modifiers that are on.
    fn send(&mut self, press: Press) {
        let mut with: Vec<Modifier> = [Modifier::Ctrl, Modifier::Alt, Modifier::Win]
            .into_iter()
            .filter(|modifier| self.held(*modifier) != Held::Off)
            .collect();
        if self.shift != Held::Off {
            with.push(Modifier::Shift);
        }
        self.out.push(Out::Key(press, with));
        for held in self.mods.iter_mut().chain([&mut self.shift]) {
            if *held == Held::Once {
                *held = Held::Off;
            }
        }
        self.forget_line();
    }

    // Writing.

    /// The word at the end of the line, as far as it is typed.
    fn word(&self) -> &str {
        let from = self
            .line
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_alphabetic() || *c == '\'')
            .last()
            .map_or(self.line.len(), |(at, _)| at);
        self.line[from..].trim_start_matches('\'')
    }
    /// The two words before the one being written.
    fn behind(&self) -> Behind {
        let Some(engine) = &self.engine else {
            return Behind::default();
        };
        let before = &self.line[..self.line.len() - self.word().len()];
        let mut found = [Before::Start; 2];
        let mut rest = before.trim_end();
        for place in found.iter_mut().rev() {
            let word = rest.rsplit(char::is_whitespace).next().unwrap_or_default();
            if word.is_empty() || word.ends_with(['.', '!', '?', '؟', '…']) {
                break;
            }
            *place = engine
                .words
                .before(word.trim_matches(|c: char| !c.is_alphanumeric()));
            rest = rest[..rest.len() - word.len()].trim_end();
        }
        found.into()
    }
    fn suggest(&mut self) {
        if self.searching() {
            return self.look_up();
        }
        let Some(engine) = self.engine.clone() else {
            self.suggestions.clear();
            return;
        };
        let (word, behind) = (self.word().to_owned(), self.behind());
        self.suggestions = if word.is_empty() {
            engine.words.next(behind, SUGGESTIONS)
        } else {
            engine.words.suggest(&word, behind, SUGGESTIONS)
        };
    }

    fn append(&mut self, text: &str) {
        self.line.push_str(text);
        if self.line.len() > LONGEST {
            let cut = self.line.len() - LONGEST / 2;
            let cut = (cut..)
                .find(|at| self.line.is_char_boundary(*at))
                .unwrap_or(0);
            self.line.drain(..cut);
        }
        if !self.searching() {
            self.out.push(Out::Text(text.to_owned()));
        }
    }
    fn take_back(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        for _ in 0..count {
            self.line.pop();
        }
        if !self.searching() {
            self.out.push(Out::Back(count));
        }
    }

    fn write(&mut self, text: &str) {
        let one = {
            let mut letters = text.chars();
            letters.next().filter(|_| letters.next().is_none())
        };
        if let (true, Some(c)) = (self.any_mod(), one) {
            return self.send(Press::Char(latin(c.to_lowercase().next().unwrap_or(c))));
        }
        let ends = matches!(
            one,
            Some('.' | ',' | '!' | '?' | ';' | ':' | ')' | '…' | '،' | '؟' | '؛')
        );
        if ends && matches!(self.last, Last::Word(_) | Last::Spaced) {
            // "word ." is meant as "word. "
            self.take_back(1);
        }
        self.append(text);
        self.last = Last::Typed;
        if self.shift == Held::Once {
            self.shift = Held::Off;
        }
        self.suggest();
    }

    fn space(&mut self) {
        if self.any_mod() {
            return self.send(Press::Named(Named::Space));
        }
        if matches!(self.last, Last::Word(_) | Last::Spaced) {
            // The space is there already.
            self.last = Last::Typed;
            return;
        }
        let typed = self.word().to_owned();
        let fixed = self
            .engine
            .as_ref()
            // The search forgives slips itself, and knows words that this does not.
            .filter(|_| !self.searching())
            .and_then(|engine| engine.words.correct(&typed, self.behind()));
        self.last = Last::Typed;
        if let Some(fixed) = fixed {
            self.take_back(typed.chars().count());
            self.append(&fixed);
            self.last = Last::Fixed(typed, fixed);
        }
        self.append(" ");
        self.suggest();
    }

    fn backspace(&mut self) {
        if self.any_mod() {
            if !self.searching() {
                return self.send(Press::Named(Named::Backspace));
            }
            // As in a program: the last word.
            self.last = Last::Typed;
            self.line.truncate(self.line.trim_end().len());
            self.line.truncate(self.line.len() - self.word().len());
            let once = self.mods.iter_mut().filter(|held| **held == Held::Once);
            once.for_each(|held| *held = Held::Off);
            return self.suggest();
        }
        match std::mem::take(&mut self.last) {
            Last::Word(word) => self.take_back(word.chars().count() + 1),
            Last::Fixed(typed, fixed) => {
                self.take_back(fixed.chars().count() + 1);
                self.append(&typed);
            }
            _ => {
                // An emoji can be several characters that programs delete together.
                while let Some(c) = self.line.pop() {
                    let part = matches!(c, '\u{fe0f}' | '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}');
                    if !part && !self.line.ends_with('\u{200d}') {
                        break;
                    }
                }
                if !self.searching() {
                    self.out.push(Out::Back(1));
                }
            }
        }
        self.suggest();
    }

    /// Writes a whole word, with the spaces it needs.
    fn write_word(&mut self, word: &str) {
        let apart = self.line.chars().last().is_some_and(|c| {
            !c.is_whitespace() && !matches!(c, '(' | '"' | '[' | '/' | '@' | '#' | '-')
        });
        if apart {
            self.append(" ");
        }
        self.append(&format!("{word} "));
        self.last = Last::Word(word.to_owned());
    }
    fn swiped(&mut self, glide: Glide) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let word = |at: &usize| {
            let word = engine.words.spelled(*at);
            match self.shift {
                Held::Off => word.to_owned(),
                Held::Once => crate::words::capital(word),
                Held::Locked => word.to_uppercase(),
            }
        };
        let found: Vec<String> = glide.finish(self.behind(), 4).iter().map(word).collect();
        if self.shift == Held::Once {
            self.shift = Held::Off;
        }
        let Some((first, others)) = found.split_first() else {
            return self.suggest();
        };
        self.write_word(first);
        if self.searching() {
            self.suggest();
        } else {
            self.suggestions = others.to_vec();
        }
    }
    fn pick(&mut self, at: usize) {
        let Some(word) = self.suggestions.get(at).cloned() else {
            return;
        };
        if self.searching() {
            self.line = format!("{word} ");
            self.last = Last::Word(word);
            return self.suggest();
        }
        match std::mem::take(&mut self.last) {
            Last::Word(old) => self.take_back(old.chars().count() + 1),
            _ => self.take_back(self.word().chars().count()),
        }
        self.write_word(&word);
        self.last = Last::Spaced;
        self.suggest();
    }
    /// What was said, already as it should be written.
    pub fn spoken(&mut self, text: &str) {
        let asked;
        let mut text = text.trim();
        if self.searching() {
            // Said anew, not added.
            asked = crate::emoji::asked_for(text);
            text = &asked;
            self.line.clear();
        }
        if text.is_empty() {
            return;
        }
        self.write_word(text);
        self.last = Last::Spaced;
        self.suggest();
    }
    /// Whether `word` stands at the end of the line, for tests and the picture.
    #[cfg(test)]
    fn ends_with_word(&self, word: &str) -> bool {
        use crate::words::fold;
        fold(self.line.trim_end()).ends_with(&fold(word))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::words::tests as lists;

    /// A program that gets the text, as a real one would.
    #[derive(Default)]
    pub struct Program(pub String);
    impl Program {
        pub fn get(&mut self, board: &mut Board) -> Vec<Out> {
            let all = board.take();
            for out in &all {
                match out {
                    Out::Text(text) => self.0.push_str(text),
                    Out::Back(count) => (0..*count).for_each(|_| _ = self.0.pop()),
                    _ => {}
                }
            }
            all
        }
    }
    pub fn board() -> Board {
        let mut board = Board::new(Language::English);
        board.set_languages(vec![Language::English, Language::Arabic]);
        board.set_engine(Some(lists::english().clone()));
        board
    }
    pub fn at(board: &Board, key: &Key) -> (f32, f32) {
        board
            .cells()
            .iter()
            .find(|cell| cell.key == *key)
            .unwrap_or_else(|| panic!("{key:?}"))
            .at
            .middle()
    }
    fn letter_key(board: &Board, text: &str) -> Key {
        let found = board
            .cells()
            .iter()
            .find(|cell| matches!(&cell.key, Key::Text(t, _) if t == text));
        found.unwrap_or_else(|| panic!("{text}")).key.clone()
    }
    fn tap(board: &mut Board, key: &Key, now: &mut f64) {
        let at = at(board, key);
        *now += 100.0;
        board.press(0, at, *now);
        board.release(0, *now + 50.0);
    }
    fn typed(board: &mut Board, text: &str, now: &mut f64) {
        for c in text.chars() {
            let key = if c == ' ' {
                Key::Space
            } else {
                letter_key(board, &c.to_string())
            };
            tap(board, &key, now);
        }
    }
    fn swipe(board: &mut Board, word: &str, now: &mut f64) {
        let mut way: Vec<(f32, f32)> = Vec::new();
        for c in word.chars() {
            let place = at(board, &letter_key(board, &c.to_string()));
            if way.last() != Some(&place) {
                way.push(place);
            }
        }
        *now += 200.0;
        board.press(0, way[0], *now);
        for pair in way.windows(2) {
            for step in 1..=16 {
                let part = step as f32 / 16.0;
                let part = part * part * (3.0 - 2.0 * part);
                *now += 11.0;
                let x = pair[0].0 + (pair[1].0 - pair[0].0) * part;
                let y = pair[0].1 + (pair[1].1 - pair[0].1) * part;
                board.point(0, Some((x, y)), *now);
            }
        }
        board.release(0, *now);
    }

    #[test]
    fn typing_swiping_and_picking_leave_the_right_text() {
        let (mut board, mut program, mut now) = (board(), Program::default(), 0.0);
        typed(&mut board, "teh ", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "the ");
        tap(&mut board, &Key::Backspace, &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "teh", "backspace takes the correction back");
        for _ in 0..3 {
            tap(&mut board, &Key::Backspace, &mut now);
        }
        tap(&mut board, &Key::Shift, &mut now);
        swipe(&mut board, "hello", &mut now);
        swipe(&mut board, "world", &mut now);
        typed(&mut board, ".", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "Hello world.");
        swipe(&mut board, "thanks", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "Hello world. thanks ");
        let other = board.suggestions[0].clone();
        tap(&mut board, &Key::Suggestion(0), &mut now);
        program.get(&mut board);
        assert_eq!(program.0, format!("Hello world. {other} "));
        assert_eq!(program.0, board.line());
    }

    #[test]
    fn a_swipe_is_taken_back_as_a_whole() {
        let (mut board, mut program, mut now) = (board(), Program::default(), 0.0);
        typed(&mut board, "my ", &mut now);
        swipe(&mut board, "house", &mut now);
        assert!(board.ends_with_word("house"));
        tap(&mut board, &Key::Backspace, &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "my ");
    }

    #[test]
    fn a_shaking_press_is_still_a_tap() {
        let (mut board, mut program) = (board(), Program::default());
        let key = letter_key(&board, "g");
        let (x, y) = at(&board, &key);
        board.press(0, (x + 40.0, y), 0.0);
        board.point(0, Some((x + 80.0, y + 20.0)), 30.0);
        board.release(0, 60.0);
        program.get(&mut board);
        assert_eq!(program.0, "g");
    }

    #[test]
    fn two_hands_keep_their_order() {
        let (mut board, mut program) = (board(), Program::default());
        let (h, i) = (letter_key(&board, "h"), letter_key(&board, "i"));
        board.press(0, at(&board, &h), 0.0);
        board.press(1, at(&board, &i), 40.0);
        board.release(1, 60.0);
        board.release(0, 90.0);
        program.get(&mut board);
        assert_eq!(program.0, "hi");
    }

    #[test]
    fn modifiers_hold_for_one_key_or_until_pressed_again() {
        let (mut board, mut now) = (board(), 0.0);
        let ctrl = Key::Mod(Modifier::Ctrl);
        let c = letter_key(&board, "c");
        tap(&mut board, &ctrl, &mut now);
        tap(&mut board, &c, &mut now);
        tap(&mut board, &c, &mut now);
        let out = board.take();
        assert!(out.contains(&Out::Key(Press::Char('c'), vec![Modifier::Ctrl])));
        assert!(
            out.contains(&Out::Text("c".into())),
            "only one key had Ctrl"
        );
        tap(&mut board, &ctrl, &mut now);
        tap(&mut board, &ctrl, &mut now);
        tap(&mut board, &c, &mut now);
        tap(&mut board, &c, &mut now);
        assert!(!board.take().iter().any(|out| matches!(out, Out::Text(_))));
        assert_eq!(board.held(Modifier::Ctrl), Held::Locked);
    }

    #[test]
    fn ctrl_pressed_twice_deletes_word_after_word_until_it_is_pressed_again() {
        let (mut board, mut now) = (board(), 0.0);
        let ctrl = Key::Mod(Modifier::Ctrl);
        let word = Out::Key(Press::Named(Named::Backspace), vec![Modifier::Ctrl]);
        tap(&mut board, &ctrl, &mut now);
        tap(&mut board, &ctrl, &mut now);
        (0..3).for_each(|_| tap(&mut board, &Key::Backspace, &mut now));
        let words = |out: Vec<Out>| out.iter().filter(|out| **out == word).count();
        assert_eq!(words(board.take()), 3);
        tap(&mut board, &ctrl, &mut now);
        tap(&mut board, &Key::Backspace, &mut now);
        assert_eq!(words(board.take()), 0);
    }

    #[test]
    fn ctrl_is_beside_the_letters_and_works_in_both_alphabets() {
        let copy = Out::Key(Press::Char('c'), vec![Modifier::Ctrl]);
        let ctrl = Key::Mod(Modifier::Ctrl);
        for (language, letter) in [(Language::English, "c"), (Language::Arabic, "ؤ")] {
            let (mut board, mut now) = (Board::new(language), 0.0);
            let row = at(&board, &Key::Space).1;
            assert_eq!(at(&board, &ctrl).1, row);
            tap(&mut board, &ctrl, &mut now);
            let key = letter_key(&board, letter);
            tap(&mut board, &key, &mut now);
            assert!(board.take().contains(&copy), "{letter}");
            assert_eq!(board.tool(letter), Some("copy"));
            board.chat = true;
            assert_eq!(board.tool(letter), None, "the chat cannot do it");
            assert_eq!(board.tool("z"), Some("undo"));
        }
        // Both keyboards agree about the letters.
        let android = include_str!(concat!(
            "../../android/keyboard/src/main/kotlin/dev/shebang/devboard/input/",
            "CtrlTool.kt"
        ));
        for (latin, arabic, name) in TOOLS {
            assert!(android.contains(&format!("\"{latin}{arabic}\"")));
            let id = format!("vr.{name}");
            assert_ne!(smalltalkai::localization::tr(&id), id, "it has a text");
        }
        assert_eq!(
            ["ق", "ة"].map(|c| latin(c.chars().next().unwrap())),
            ['r', 'm']
        );
    }

    fn shown_language(board: &Board) -> bool {
        board.cells().iter().any(|cell| cell.key == Key::Language)
    }

    #[test]
    fn the_bar_has_what_the_settings_say() {
        let (mut board, mut now) = (board(), 0.0);
        board.set_bar(&[Named::Talk, Named::Paste, Named::Win, Named::Language]);
        assert!(shown_language(&board));
        board.set_languages(vec![Language::Arabic]);
        assert_eq!(board.language, Language::Arabic);
        assert!(
            !shown_language(&board),
            "with one there is nothing to switch"
        );
        let shown = |board: &Board, key: &Key| board.cells().iter().any(|cell| cell.key == *key);
        assert!(!shown(&board, &Key::MoreBar), "one page needs no turning");
        assert!(shown(&board, &Key::Ctrl('v', "paste")));
        let win = Key::Mod(Modifier::Win);
        tap(&mut board, &win, &mut now);
        tap(&mut board, &win, &mut now);
        assert!(board
            .take()
            .contains(&Out::Key(Press::Named(Named::Win), vec![])));
        assert_eq!(board.held(Modifier::Win), Held::Off);
        board.set_bar(&[]);
        board.scroll(0.0, -0.4, 6000.0);
        assert!(!shown(&board, &Key::Page(Page::Emoji)));
    }

    #[test]
    fn a_desktop_can_be_used_from_every_page() {
        for (page, language) in [
            (Page::Letters, Language::English),
            (Page::Letters, Language::Arabic),
            (Page::Symbols, Language::English),
            (Page::More, Language::English),
        ] {
            let mut board = Board::new(language);
            board.act(&Key::Page(page), 0.0);
            use Named::*;
            let named = [Escape, Tab, Delete, Home, End, Left, Up, Down, Right].map(Key::Named);
            let held = [Modifier::Ctrl, Modifier::Win, Modifier::Alt].map(Key::Mod);
            let shift = at(&board, &Key::Shift);
            named
                .iter()
                .chain(&held)
                .for_each(|key| _ = at(&board, key));
            // Ctrl is in the corner, right below Shift.
            let ctrl = at(&board, &held[0]);
            assert!(ctrl.1 > shift.1 && ctrl.0 < 200.0);
            let (up, down) = (at(&board, &Key::Named(Up)), at(&board, &Key::Named(Down)));
            assert!((up.0 - down.0).abs() < 1.0);
        }
    }

    fn found(board: &Board) -> Vec<&'static str> {
        let keys = board.cells().iter().filter_map(|cell| match cell.key {
            Key::Found(at) => Some(board.found(at)),
            _ => None,
        });
        keys.collect()
    }
    fn open_search(board: &mut Board, now: &mut f64) {
        tap(board, &Key::Page(Page::Emoji), now);
        tap(board, &Key::Search, now);
    }

    #[test]
    fn an_emoji_is_found_by_typing_what_it_is_called() {
        let (mut board, mut program, mut now) = (board(), Program::default(), 0.0);
        typed(&mut board, "hi ", &mut now);
        open_search(&mut board, &mut now);
        assert!(found(&board).contains(&"😂"), "the most used before a word");
        typed(&mut board, "piz", &mut now);
        assert_eq!(found(&board)[0], "🍕");
        assert!(board.suggestions.contains(&"pizza".into()));
        let first = board.cells().iter().find(|cell| cell.key == Key::Found(0));
        let first = first.unwrap().key.clone();
        tap(&mut board, &first, &mut now);
        // A swipe, a suggestion and the voice look for something too.
        tap(&mut board, &Key::Backspace, &mut now);
        tap(&mut board, &Key::Backspace, &mut now);
        tap(&mut board, &Key::Backspace, &mut now);
        swipe(&mut board, "fire", &mut now);
        tap(&mut board, &Key::Enter, &mut now);
        board.spoken("I want a birthday emoji.");
        assert_eq!(board.line(), "birthday ");
        assert!(found(&board).contains(&"🎂"));
        tap(&mut board, &Key::Suggestion(0), &mut now);
        assert!(!found(&board).is_empty());
        program.get(&mut board);
        assert_eq!(program.0, "hi 🍕🔥", "only the emoji are written");
        // Another window: what was typed there is gone, the search is not.
        let query = board.line().to_owned();
        board.forget_line();
        assert_eq!(board.line(), query);
        tap(&mut board, &Key::EndSearch, &mut now);
        assert_eq!(board.line(), "");
        typed(&mut board, "a", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "hi 🍕🔥a");
    }

    #[test]
    fn deleting_the_search_does_not_go_on_into_the_text() {
        let (mut board, mut program, mut now) = (board(), Program::default(), 0.0);
        typed(&mut board, "hi", &mut now);
        open_search(&mut board, &mut now);
        typed(&mut board, "cat", &mut now);
        let back = at(&board, &Key::Backspace);
        board.press(0, back, 9000.0);
        (0..200).for_each(|step| board.tick(9000.0 + step as f64 * 11.0));
        board.release(0, 11500.0);
        assert!(board.searching() && board.line().is_empty());
        now = 12000.0;
        typed(&mut board, "red cat", &mut now);
        tap(&mut board, &Key::Mod(Modifier::Ctrl), &mut now);
        tap(&mut board, &Key::Backspace, &mut now);
        assert_eq!(board.line(), "red ");
        assert_eq!(board.held(Modifier::Ctrl), Held::Off);
        tap(&mut board, &Key::Backspace, &mut now);
        (0..3).for_each(|_| tap(&mut board, &Key::Backspace, &mut now));
        assert!(board.searching());
        // Once more, and held: that only ends the search.
        board.press(0, back, 20000.0);
        (0..200).for_each(|step| board.tick(20000.0 + step as f64 * 11.0));
        board.release(0, 23000.0);
        assert!(!board.searching());
        program.get(&mut board);
        assert_eq!((program.0.as_str(), board.line()), ("hi", "hi"));
    }

    #[test]
    fn every_emoji_can_be_reached_by_its_group_or_page() {
        let (mut board, mut now) = (board(), 0.0);
        tap(&mut board, &Key::Page(Page::Emoji), &mut now);
        let mut seen = std::collections::HashSet::new();
        for page in 0..board.emoji_pages.len() {
            let all = board.cells().iter().filter_map(|cell| match cell.key {
                Key::Emoji(at) => Some(board.emoji(at)),
                _ => None,
            });
            let before = seen.len();
            seen.extend(all);
            assert!(page < 1 || seen.len() > before, "page {page} has new ones");
            tap(&mut board, &Key::Turn(1), &mut now);
        }
        assert!(seen.len() > 1800, "{}", seen.len());
        assert_eq!(board.emoji_page().0, 0, "it goes around");
        for group in 0..GROUPS {
            tap(&mut board, &Key::Group(group), &mut now);
            assert_eq!((board.emoji_page().0, board.emoji_page().1), (group, 0));
        }
        // What was used stands first the next time, and not at once.
        let flag = board.emoji(0);
        tap(&mut board, &Key::Emoji(0), &mut now);
        tap(&mut board, &Key::Page(Page::Letters), &mut now);
        tap(&mut board, &Key::Page(Page::Emoji), &mut now);
        assert_eq!(board.emoji(0), flag);
    }

    #[test]
    fn more_found_emoji_are_turned_to() {
        let (mut board, mut now) = (board(), 0.0);
        open_search(&mut board, &mut now);
        typed(&mut board, "face", &mut now);
        let first = found(&board);
        tap(&mut board, &Key::MoreBar, &mut now);
        let second = found(&board);
        assert!(!second.is_empty() && !first.iter().any(|emoji| second.contains(emoji)));
        board.scroll(0.0, -0.4, now + 1000.0);
        assert_eq!(found(&board), first);
        typed(&mut board, "qqqq", &mut now);
        at(&board, &Key::NoneFound);
    }

    #[test]
    fn repeat_becomes_cancel_in_its_place_while_talking() {
        let (mut board, mut now) = (board(), 0.0);
        let place = at(&board, &Key::Repeat);
        tap(&mut board, &Key::Repeat, &mut now);
        assert!(board.take().contains(&Out::Repeat));
        board.set_talk(Talk::Listening);
        assert_eq!(at(&board, &Key::CancelTalk), place);
        let count = board.cells().len();
        board.set_talk(Talk::Off);
        assert_eq!(board.cells().len(), count, "nothing else moves");
    }

    #[test]
    fn a_held_arrow_goes_on_but_a_selection_is_kept() {
        let mut board = board();
        let right = at(&board, &Key::Named(Named::Right));
        let presses = |board: &mut Board, start: f64| {
            board.press(0, right, start);
            (0..60).for_each(|step| board.tick(start + step as f64 * 11.0));
            board.release(0, start + 700.0);
            let out = board.take();
            out.iter().filter(|out| matches!(out, Out::Key(..))).count()
        };
        assert!(presses(&mut board, 1000.0) > 2);
        board.act(&Key::Shift, 2000.0);
        assert_eq!(presses(&mut board, 3000.0), 1);
    }

    #[test]
    fn nothing_on_the_bar_slides_away_and_every_key_can_be_reached() {
        let mut board = board();
        let up = Key::Named(Named::Up);
        let (x, y) = at(&board, &up);
        // A hand that moves while it presses still presses what it aimed at.
        board.press(0, (x, y), 0.0);
        for step in 1..20 {
            board.point(0, Some((x - step as f32 * 12.0, y)), step as f64 * 10.0);
        }
        board.release(0, 200.0);
        assert!(board
            .take()
            .contains(&Out::Key(Press::Named(Named::Up), vec![])));
        assert_eq!(at(&board, &up), (x, y));
        let mut found = Vec::new();
        let mut now = 1000.0;
        for _ in 0..board.bar_page().1 {
            found.extend(board.cells().iter().map(|cell| cell.key.clone()));
            tap(&mut board, &Key::MoreBar, &mut now);
        }
        assert!(Named::USUAL
            .iter()
            .all(|key| found.contains(&bar_key(*key))));
        assert_eq!(at(&board, &up), (x, y), "it goes around");
        // One flick of the stick reports many small steps.
        (0..20).for_each(|step| board.scroll(0.0, 0.1, 5000.0 + step as f64 * 11.0));
        assert_eq!(board.bar_page().0, 1);
        board.scroll(0.0, -0.4, 6000.0);
        assert_eq!(board.bar_page().0, 0);
    }

    #[test]
    fn pulling_the_trigger_does_not_change_the_key() {
        let (mut board, mut program) = (board(), Program::default());
        let key = letter_key(&board, "g");
        let (x, y) = at(&board, &key);
        // Aimed at the upper edge; the pull lifts the laser into the row above.
        board.point(0, Some((x, y - 40.0)), 0.0);
        board.point(0, Some((x, y - 41.0)), 40.0);
        board.press(0, (x, y - 75.0), 95.0);
        board.release(0, 180.0);
        program.get(&mut board);
        assert_eq!(program.0, "g");
        // Still on its way from another key: what is under the laser now counts.
        board.point(0, Some((x + 200.0, y)), 1000.0);
        board.press(0, (x, y), 1050.0);
        board.release(0, 1100.0);
        program.get(&mut board);
        assert_eq!(program.0, "gg");
        // Seen halfway, over the key before, and then resting on this one.
        for (time, away) in [
            (2000.0, 156.0),
            (2008.0, 50.0),
            (2016.0, 0.0),
            (2060.0, 0.0),
        ] {
            board.point(0, Some((x + away + 45.0, y)), time);
        }
        board.press(0, (x + 45.0, y), 2097.0);
        board.release(0, 2150.0);
        program.get(&mut board);
        assert_eq!(program.0, "ggg");
    }

    #[test]
    fn a_quick_press_is_a_tap_even_if_the_hand_slips_to_the_next_key() {
        let (mut board, mut program) = (board(), Program::default());
        let key = letter_key(&board, "g");
        let (x, y) = at(&board, &key);
        board.press(0, (x, y), 0.0);
        board.point(0, Some((x + 60.0, y)), 40.0);
        board.point(0, Some((x + 115.0, y)), 80.0);
        board.release(0, 110.0);
        program.get(&mut board);
        assert_eq!(program.0, "g");
    }

    #[test]
    fn holding_repeats_or_offers_other_letters() {
        let (mut board, mut program) = (board(), Program::default());
        let e = letter_key(&board, "e");
        let place = at(&board, &e);
        board.press(0, place, 0.0);
        board.tick(500.0);
        let other = Key::Other(1);
        board.point(0, Some(at(&board, &other)), 520.0);
        board.release(0, 540.0);
        program.get(&mut board);
        assert_eq!(program.0, "é");
        assert!(!board
            .cells()
            .iter()
            .any(|cell| matches!(cell.key, Key::Other(_))));
        let back = at(&board, &Key::Backspace);
        board.press(0, back, 1000.0);
        for step in 0..60 {
            board.tick(1000.0 + step as f64 * 11.0);
        }
        board.release(0, 1700.0);
        let count = board
            .take()
            .iter()
            .filter(|out| **out == Out::Back(1))
            .count();
        assert!((3..=6).contains(&count), "{count}");
    }

    fn check(board: &Board, name: &str) {
        for (index, cell) in board.cells().iter().enumerate() {
            assert!(cell.at.w >= 88.0 && cell.at.h >= 80.0, "{cell:?}");
            assert!(cell.at.x + cell.at.w <= board.wide() as f32);
            let (x, y) = cell.at.middle();
            let same = board.cells().iter().position(|other| other.at.has((x, y)));
            assert_eq!(same, Some(index), "{name} {cell:?} is covered");
            assert!(cell.at.y + cell.at.h <= HIGH as f32);
        }
        for key in [Key::Enter, Key::Space, Key::Backspace, Key::Talk, Key::Move] {
            at(board, &key);
        }
    }

    #[test]
    fn every_page_has_its_keys_apart_and_large_enough() {
        for language in [Language::English, Language::Arabic] {
            let mut board = Board::new(language);
            let pages = [Page::Letters, Page::Symbols, Page::More, Page::Emoji];
            for (percent, page) in [70, 100, 150].map(|w| pages.map(|p| (w, p))).concat() {
                board.set_width(percent);
                // Looking for an emoji needs the letters, so it is tried with each page too.
                board.end_search();
                board.act(&Key::Page(page), 0.0);
                check(&board, &format!("{page:?}"));
                if page != Page::Emoji {
                    board.act(&Key::Search, 0.0);
                    board.act(&Key::Page(page), 0.0);
                    check(&board, &format!("{page:?} searching"));
                }
            }
        }
    }

    #[test]
    fn spoken_words_join_the_text() {
        let (mut board, mut program, mut now) = (board(), Program::default(), 0.0);
        typed(&mut board, "hey", &mut now);
        board.spoken(" are you there? ");
        board.spoken("Yes");
        typed(&mut board, ".", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "hey are you there? Yes.");
    }

    #[test]
    fn a_missing_word_list_only_costs_the_suggestions() {
        let (mut board, mut program, mut now) =
            (Board::new(Language::Arabic), Program::default(), 0.0);
        typed(&mut board, "سلام ", &mut now);
        program.get(&mut board);
        assert_eq!(program.0, "سلام ");
    }
}
