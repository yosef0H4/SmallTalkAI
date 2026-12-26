//! The small panel for talking without the keyboard. The same one is worn on the wrist and is a page
//! of SteamVR's menu. It shows only what is of use now.
use crate::board::{Key, Rect};
use crate::draw::{Palette, Picture, Place, Surface, ON_BLUE, ON_THUMB, RED};
use crate::icons::Icon;
use crate::key_icons as pictures;
use crate::text::Text;
use smalltalkai::config::Wrist;
use smalltalkai::localization::tr;

const POINTERS: usize = crate::board::POINTERS;
/// Delete goes on while it is held, like on the keyboard.
const HOLD: f64 = 420.0;
const REPEAT: f64 = 70.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Keyboard,
    Talk,
    /// Cancels while talking.
    Repeat,
    Backspace,
    Enter,
    /// Writes for the chat of a game that has one apart from its text boxes, or not any more.
    Chat,
    All,
    Copy,
    Paste,
    Undo,
    Subtitles,
    Smaller,
    Larger,
    Fainter,
    Clearer,
    /// Sizes, transparency and places as they were at first.
    Reset,
    /// Shows or hides what is rarely needed.
    More,
    /// Puts the panel on a wrist, or only in SteamVR's menu.
    Wear(Wrist),
    /// Keeps the panel on the hand however it is held, until it is held as it should be to show it.
    Lock,
    /// Sliders: how far the wrist is turned over to show the panel, and how easily it appears.
    Turn,
    Ease,
}
impl Button {
    pub fn slides(self) -> bool {
        matches!(self, Self::Turn | Self::Ease)
    }
    /// The same key of the keyboard.
    pub fn key(self) -> Option<Key> {
        Some(match self {
            Self::Talk => Key::Talk,
            Self::Repeat => Key::Repeat,
            Self::Backspace => Key::Backspace,
            Self::Enter => Key::Enter,
            Self::All => Key::Ctrl('a', "all"),
            Self::Copy => Key::Ctrl('c', "copy"),
            Self::Paste => Key::Ctrl('v', "paste"),
            Self::Undo => Key::Ctrl('z', "undo"),
            _ => return None,
        })
    }
}

/// Which buttons there are now, and where. What is not needed is not there.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub high: u32,
    /// Shows what was said or typed.
    line: Option<Rect>,
    /// What the small buttons beside it are for.
    label: Option<Rect>,
    buttons: Vec<(Button, Rect)>,
}
pub const WIDE: u32 = 760;
/// The slider goes so many degrees to each side.
pub const TURN: f32 = 180.0;
const EDGE: f32 = 20.0;
const ROW: f32 = WIDE as f32 - 2.0 * EDGE;
/// The first row never moves. The others come below it.
pub const FIRST: u32 = 178;
impl Layout {
    /// `more` was asked for by its button.
    pub fn new(on: &On, more: bool) -> Self {
        let mut new = Self {
            high: 0,
            line: None,
            label: None,
            buttons: Vec::new(),
        };
        let mut y = 16.0;
        let first = [
            Button::Repeat,
            Button::Subtitles,
            Button::Keyboard,
            Button::More,
        ];
        new.buttons
            .push((Button::Talk, Rect::new(EDGE, y, 240.0, 146.0)));
        new.row(&first, 240.0, y, 146.0);
        y += 146.0;
        if more {
            let place = [
                Button::Wear(Wrist::Left),
                Button::Wear(Wrist::Right),
                Button::Wear(Wrist::Float),
                Button::Wear(Wrist::Off),
                Button::Reset,
                Button::Lock,
            ];
            // Without a wrist there is nothing to lock it to, and the others stay in their places.
            let wide = ROW / place.len() as f32;
            let worn = matches!(on.wrist, Wrist::Left | Wrist::Right);
            let count = place.len() - usize::from(!worn);
            for (at, button) in place[..count].iter().enumerate() {
                let x = EDGE + at as f32 * wide;
                new.buttons.push((*button, Rect::new(x, y, wide, 104.0)));
            }
            y += 104.0;
            if worn {
                new.row(&[Button::Turn, Button::Ease], 0.0, y, 100.0);
                y += 100.0;
            }
        }
        if on.edit || more {
            new.line = Some(Rect::new(EDGE + 5.0, y + 5.0, ROW - 10.0, 62.0));
            let mut edit = vec![Button::Backspace, Button::Enter];
            if on.has_chat {
                edit.push(Button::Chat);
            }
            edit.extend([Button::Undo, Button::Paste]);
            if !on.chat {
                // The chat has nothing to copy from.
                edit.extend([Button::Copy, Button::All]);
            }
            new.row(&edit, 0.0, y + 72.0, 116.0);
            y += 188.0;
        }
        if on.subtitles {
            new.label = Some(Rect::new(EDGE + 5.0, y, 190.0, 108.0));
            let look = [
                Button::Smaller,
                Button::Larger,
                Button::Fainter,
                Button::Clearer,
            ];
            new.row(&look, 200.0, y, 108.0);
            y += 108.0;
        }
        new.high = y as u32 + 16;
        new
    }
    /// With everything open.
    pub fn highest() -> u32 {
        let on = On {
            edit: true,
            subtitles: true,
            ..Default::default()
        };
        Self::new(&on, true).high
    }
    /// Buttons of one width, to the right edge.
    fn row(&mut self, buttons: &[Button], left: f32, y: f32, high: f32) {
        let wide = (ROW - left) / buttons.len() as f32;
        for (at, button) in buttons.iter().enumerate() {
            let x = EDGE + left + at as f32 * wide;
            self.buttons.push((*button, Rect::new(x, y, wide, high)));
        }
    }
}

/// What is on, and so shown as pressed in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct On {
    pub keyboard: bool,
    pub subtitles: bool,
    pub wrist: Wrist,
    /// The panel stays on the hand.
    pub locked: bool,
    /// Where the sliders are: degrees and percent.
    pub turn: i32,
    pub ease: u32,
    /// There is something to correct.
    pub edit: bool,
    /// The moving bars, or "Writing…", while dictating.
    pub talk: Option<String>,
    /// The game in front has a chat, and the text goes there.
    pub has_chat: bool,
    pub chat: bool,
    /// Where the text goes, shown while there is none.
    pub target: String,
    /// The end of the text, or something the user should know.
    pub line: String,
}

/// Where a slider begins and how long it is.
fn track(place: &Rect) -> (f32, f32) {
    (place.x + 28.0, place.w - 56.0)
}

/// What is on, the places, and which buttons are pointed at and held down.
type Look = (On, Layout, Vec<bool>, Vec<bool>, Palette);

pub struct Buttons {
    pub layout: Layout,
    /// Always as high as with everything open, with nothing below the last row.
    fixed: bool,
    pub picture: Picture,
    text: Text,
    over: [Option<Button>; POINTERS],
    /// The button, and when it acts again.
    down: [Option<(Button, f64)>; POINTERS],
    /// Sliders that were moved, and how far to the right: 0 to 1.
    slid: Vec<(Button, f32)>,
    /// How it looked when it was drawn last.
    drawn: Option<Look>,
}
impl Buttons {
    pub fn new(fixed: bool) -> Self {
        let layout = Layout::new(&On::default(), false);
        let high = if fixed {
            Layout::highest()
        } else {
            layout.high
        };
        Self {
            layout,
            fixed,
            picture: Picture::new(WIDE, high),
            text: Text::new(),
            over: [None; POINTERS],
            down: [None; POINTERS],
            slid: Vec::new(),
            drawn: None,
        }
    }
    fn at(&self, at: (f32, f32)) -> Option<Button> {
        let found = self.layout.buttons.iter().find(|button| button.1.has(at));
        found.map(|button| button.0)
    }
    /// Returns whether the pointer came over another button.
    pub fn point(&mut self, id: usize, at: Option<(f32, f32)>) -> bool {
        if let (Some((button, _)), Some(at)) = (self.down[id], at) {
            if button.slides() {
                // It goes on beside the slider, and the pointer means nothing else until it lets go.
                self.slide(button, at.0);
                return false;
            }
        }
        let over = at.and_then(|at| self.at(at));
        let news = over.is_some() && self.over[id] != over;
        self.over[id] = over;
        news
    }
    /// Whether a hand points at a button, or touches it.
    pub fn is_over(&self, side: usize, button: Button) -> bool {
        [side, side + 2]
            .iter()
            .any(|id| self.over[*id] == Some(button))
    }
    /// Acts at once: these are too large to miss.
    pub fn press(&mut self, id: usize, at: (f32, f32), now: f64) -> Option<Button> {
        self.point(id, Some(at));
        let button = self.at(at);
        self.down[id] = button.map(|button| (button, now + HOLD));
        if let Some(button) = button.filter(|button| button.slides()) {
            self.slide(button, at.0);
        }
        button
    }
    fn slide(&mut self, button: Button, x: f32) {
        let mut all = self.layout.buttons.iter();
        if let Some((_, place)) = all.find(|(one, _)| *one == button) {
            let (left, wide) = track(place);
            self.slid
                .push((button, ((x - left) / wide).clamp(0.0, 1.0)));
        }
    }
    /// Which sliders were moved since the last time, and where to.
    pub fn take_slid(&mut self) -> Vec<(Button, f32)> {
        std::mem::take(&mut self.slid)
    }
    /// The buttons that act again because they are held.
    pub fn held(&mut self, now: f64) -> Vec<Button> {
        let mut again = Vec::new();
        for (button, next) in self.down.iter_mut().flatten() {
            if *button == Button::Backspace && now >= *next {
                *next = now + REPEAT;
                again.push(*button);
            }
        }
        again
    }
    pub fn release(&mut self, id: usize) {
        self.down[id] = None;
    }
    pub fn leave(&mut self, id: usize) {
        (self.over[id], self.down[id]) = (None, None);
    }

    /// Returns whether the picture changed.
    pub fn draw(&mut self, on: &On, more: bool, colors: Palette) -> bool {
        self.layout = Layout::new(on, more);
        let state = |has: &dyn Fn(Button) -> bool| {
            let buttons = self.layout.buttons.iter();
            buttons.map(|button| has(button.0)).collect::<Vec<_>>()
        };
        let over = state(&|button| self.over.contains(&Some(button)));
        let down = state(&|button| self.down.iter().flatten().any(|down| down.0 == button));
        let look = (on.clone(), self.layout.clone(), over, down, colors);
        if self.drawn.as_ref() == Some(&look) {
            return false;
        }
        let high = self.layout.high;
        if self.fixed {
            self.picture.pixels.fill(0);
        } else if self.picture.high != high as usize {
            self.picture = Picture::new(WIDE, high);
        }
        let whole = Rect::new(0.0, 0.0, WIDE as f32, high as f32);
        self.picture
            .surface(whole, &colors, colors.face, Surface::Raised);
        for (at, (button, place)) in look.1.buttons.iter().enumerate() {
            let state = (look.2[at], look.3[at]);
            self.button(*button, *place, &(on, more), state, &colors);
        }
        let mut write = |words: &str, at: Rect, size: f32, place: Place| {
            self.picture
                .text(&mut self.text, words, at, size, colors.ink, place);
        };
        if let Some(label) = self.layout.label {
            write(&tr("vr.subtitles"), label, 30.0, Place::Middle);
        }
        if let Some(at) = self.layout.line {
            self.picture
                .surface(at, &colors, colors.field, Surface::Sunken);
            let inner = Rect::new(at.x + 16.0, at.y, at.w - 32.0, at.h);
            let (line, ink) = if on.line.is_empty() {
                (&on.target, colors.off)
            } else {
                (&on.line, colors.ink)
            };
            let first = line.chars().find(|c| c.is_alphabetic());
            let place = if first.is_some_and(crate::words::is_arabic) {
                Place::End
            } else {
                Place::Start
            };
            let line = line.replace('\n', " ");
            self.picture
                .text(&mut self.text, &line, inner, 32.0, ink, place);
        }
        self.drawn = Some(look);
        true
    }
    fn button(
        &mut self,
        button: Button,
        place: Rect,
        (on, more): &(&On, bool),
        (over, down): (bool, bool),
        colors: &Palette,
    ) {
        if button.slides() {
            return self.slider(button, place, on, over || down, colors);
        }
        let talking = on.talk.is_some();
        let at = Rect::new(place.x + 5.0, place.y + 5.0, place.w - 10.0, place.h - 10.0);
        let (icon, name, lit): (&Icon, String, bool) = match button {
            Button::Keyboard => (&pictures::KEYBOARD, String::new(), on.keyboard),
            Button::Talk => (
                &pictures::RECORD,
                on.talk.clone().unwrap_or_else(|| tr("vr.talk")),
                talking,
            ),
            Button::Repeat if talking => (&pictures::CLOSE, String::new(), false),
            Button::Repeat => (&pictures::REPEAT, String::new(), false),
            Button::Backspace => (&pictures::DELETE, String::new(), false),
            Button::Enter if on.chat => (&pictures::SEND, String::new(), false),
            Button::Enter => (&pictures::ENTER, String::new(), false),
            Button::Chat => (&pictures::CHAT, String::new(), on.chat),
            Button::All => (&pictures::SELECT, String::new(), false),
            Button::Copy => (&pictures::COPY, String::new(), false),
            Button::Paste => (&pictures::PASTE, String::new(), false),
            Button::Undo => (&pictures::UNDO, String::new(), false),
            Button::Subtitles => (&pictures::SUBTITLES, String::new(), on.subtitles),
            Button::Smaller => (&pictures::SMALLER, String::new(), false),
            Button::Larger => (&pictures::LARGER, String::new(), false),
            Button::Fainter => (&pictures::FAINTER, String::new(), false),
            Button::Clearer => (&pictures::CLEARER, String::new(), false),
            Button::Reset => (&pictures::RESET, String::new(), false),
            Button::More => (&pictures::MENU, String::new(), *more),
            Button::Lock if on.locked => (&pictures::LOCK, tr("vr.unlock"), true),
            Button::Lock => (&pictures::UNLOCK, tr("vr.lock"), false),
            Button::Turn | Button::Ease => return,
            Button::Wear(wrist) => {
                let (icon, name) = match wrist {
                    Wrist::Left => (&pictures::WATCH, "vr.left"),
                    Wrist::Right => (&pictures::WATCH, "vr.right"),
                    Wrist::Float => (&pictures::FLOAT, "vr.float"),
                    Wrist::Off => (&pictures::CLOSE, "vr.off"),
                };
                (icon, tr(name), on.wrist == wrist)
            }
        };
        let (face, ink) = if lit {
            (colors.blue, ON_BLUE)
        } else if button == Button::Repeat && talking {
            (RED, ON_BLUE)
        } else if matches!(button, Button::Talk | Button::Enter) {
            (colors.thumb, ON_THUMB)
        } else {
            (colors.key, colors.ink)
        };
        let surface = if lit || down {
            Surface::Pressed
        } else {
            Surface::Raised
        };
        self.picture.surface(at, colors, face, surface);
        if over {
            self.picture.frame(at, colors.thumb);
        }
        let sound = Rect::new(at.x + 20.0, at.y + 30.0, at.w - 40.0, at.h - 60.0);
        if button == Button::Talk && self.picture.sound(&name, sound, ink) {
            return;
        }
        let mut write = |words: &str, at: Rect, size: f32| {
            self.picture
                .text(&mut self.text, words, at, size, ink, Place::Middle);
        };
        let (middle, half) = (at.middle(), at.h / 2.0);
        if button == Button::Talk && talking {
            write(&name, at, 46.0);
        } else if name.is_empty() {
            icon.draw(&mut self.picture, middle, half, ink);
        } else if at.w < 160.0 {
            // One above the other.
            write(
                &name,
                Rect::new(at.x + 6.0, at.y + 50.0, at.w - 12.0, 36.0),
                26.0,
            );
            let place = (middle.0, at.y + 30.0);
            icon.draw(&mut self.picture, place, 40.0, ink);
        } else {
            // Side by side.
            let size = (at.h * 0.5).min(64.0);
            write(
                &name,
                Rect::new(at.x + size, at.y, at.w - size, at.h),
                size * 0.7,
            );
            icon.draw(&mut self.picture, (at.x + size, middle.1), size, ink);
        }
    }
    /// Its name and value above, and a knob on a track below.
    fn slider(&mut self, button: Button, place: Rect, on: &On, busy: bool, colors: &Palette) {
        let (name, value, part) = match button {
            Button::Turn => (
                "vr.turn",
                format!("{}°", on.turn),
                (on.turn as f32 + TURN) / (2.0 * TURN),
            ),
            _ => ("vr.ease", format!("{} %", on.ease), on.ease as f32 / 100.0),
        };
        let (left, wide) = track(&place);
        let words = Rect::new(left, place.y + 6.0, wide, 38.0);
        for (text, end) in [(tr(name), Place::Start), (value, Place::End)] {
            self.picture
                .text(&mut self.text, &text, words, 27.0, colors.ink, end);
        }
        let line = Rect::new(left, place.y + 62.0, wide, 12.0);
        self.picture
            .surface(line, colors, colors.field, Surface::Sunken);
        let knob = Rect::new(
            left + part.clamp(0.0, 1.0) * wide - 14.0,
            place.y + 46.0,
            28.0,
            44.0,
        );
        // While it is locked, the hand moves it.
        let face = if button == Button::Turn && on.locked {
            colors.blue
        } else {
            colors.key
        };
        self.picture.surface(knob, colors, face, Surface::Raised);
        if busy {
            self.picture.frame(knob, colors.thumb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{tests::save, DARK, LIGHT};

    fn place(buttons: &Buttons, button: Button) -> (f32, f32) {
        let mut all = buttons.layout.buttons.iter();
        all.find(|(one, _)| *one == button).unwrap().1.middle()
    }

    #[test]
    fn only_what_is_of_use_is_there_and_the_first_row_stays_in_its_place() {
        let first = Layout::new(&On::default(), false);
        assert_eq!((first.buttons.len(), first.high), (5, FIRST));
        let mut buttons = Buttons::new(false);
        for (more, edit, subtitles) in [
            (false, false, false),
            (false, true, false),
            (false, false, true),
            (true, false, false),
            (true, true, true),
        ] {
            let on = On {
                edit,
                subtitles,
                line: "Are you coming too?".into(),
                chat: edit,
                has_chat: edit,
                keyboard: more,
                ..Default::default()
            };
            let colors = if edit { DARK } else { LIGHT };
            assert!(buttons.draw(&on, more, colors));
            assert!(!buttons.draw(&on, more, colors), "nothing changed");
            save(
                &buttons.picture,
                &format!("panel-{more}-{edit}-{subtitles}"),
            );
            let layout = buttons.layout.clone();
            assert_eq!(buttons.picture.high as u32, layout.high);
            assert_eq!(layout.buttons[..5], first.buttons);
            let has = |button| layout.buttons.iter().any(|(one, _)| *one == button);
            assert_eq!(has(Button::Backspace), edit || more);
            assert_eq!(has(Button::Chat), edit);
            assert_eq!(has(Button::Copy), more && !edit);
            assert_eq!(has(Button::Larger), subtitles);
            assert_eq!(has(Button::Wear(Wrist::Off)), more);
            assert_eq!(has(Button::Lock) && has(Button::Turn), more);
            for (at, (button, place)) in layout.buttons.iter().enumerate() {
                assert_eq!(buttons.press(1, place.middle(), 0.0), Some(*button));
                buttons.release(1);
                assert!(place.x + place.w <= WIDE as f32);
                assert!(place.y + place.h < layout.high as f32);
                for (_, other) in &layout.buttons[at + 1..] {
                    assert!(!other.has(place.middle()));
                }
            }
            buttons.leave(1);
        }
    }

    #[test]
    fn a_slider_follows_the_pointer_until_it_lets_go() {
        let mut buttons = Buttons::new(false);
        buttons.draw(&On::default(), true, DARK);
        let (x, y) = place(&buttons, Button::Ease);
        assert_eq!(buttons.press(1, (x, y), 0.0), Some(Button::Ease));
        assert_eq!(buttons.take_slid(), [(Button::Ease, 0.5)]);
        // Over another button on the way, and past the end.
        assert!(!buttons.point(1, Some((x - 300.0, y - 90.0))));
        assert!(!buttons.point(1, Some((2000.0, y))));
        assert_eq!(
            buttons.take_slid(),
            [(Button::Ease, 0.0), (Button::Ease, 1.0)]
        );
        buttons.release(1);
        buttons.point(1, Some((x, y)));
        assert!(buttons.take_slid().is_empty());
        // Without a wrist there is nothing to lock.
        let floats = Layout::new(
            &On {
                wrist: Wrist::Float,
                ..Default::default()
            },
            true,
        );
        assert!(!floats
            .buttons
            .iter()
            .any(|(one, _)| *one == Button::Lock || one.slides()));
    }

    #[test]
    fn the_page_keeps_its_size() {
        let mut page = Buttons::new(true);
        let high = page.picture.high;
        assert!(page.draw(&On::default(), false, DARK));
        assert_eq!(page.picture.high, high);
        assert_eq!(page.picture.pixels.last(), Some(&0), "nothing below");
        assert!(page.draw(&On::default(), true, DARK));
        assert_eq!(page.picture.high, high);
    }

    #[test]
    fn only_delete_goes_on_while_it_is_held() {
        let mut buttons = Buttons::new(false);
        buttons.draw(&On::default(), true, DARK);
        buttons.press(0, place(&buttons, Button::Backspace), 0.0);
        buttons.press(1, place(&buttons, Button::Enter), 0.0);
        assert!(buttons.held(300.0).is_empty());
        assert_eq!(buttons.held(430.0), [Button::Backspace]);
        assert!(buttons.held(440.0).is_empty());
        buttons.release(0);
        assert!(buttons.held(900.0).is_empty());
    }
}
