//! What is shown inside a VR headset, through SteamVR.
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VrConfig {
    /// Starts and ends the VR program together with SteamVR.
    pub enabled: bool,
    /// Shows the live subtitles in the headset while they are on.
    pub subtitles: bool,
    /// Percent of the normal width.
    pub subtitles_size: u32,
    /// How much of what is behind shows through, in percent. 0 is solid.
    pub subtitles_transparency: u32,
    /// Centimeters from the eyes.
    pub subtitles_distance: u32,
    /// Degrees from the middle of the view up to the last line. Negative is below.
    pub subtitles_height: i32,
    /// Percent of the normal width.
    pub keyboard_size: u32,
    /// Percent of the normal width, while the height stays.
    pub keyboard_width: u32,
    /// How much shows through the keys. What is written on them stays solid.
    pub keyboard_transparency: u32,
    /// How far its sides come towards you, in percent. 0 is flat, and 100 is a quarter of a circle.
    pub keyboard_bend: u32,
    /// A board behind the keys. Without it, only the keys can be seen and pressed.
    pub keyboard_background: bool,
    /// The letters. Auto follows the keyboards of the computer.
    pub typing_language: super::TypingLanguage,
    /// Space and the end of a sentence fix the word before them.
    pub autocorrect: bool,
    /// The keys above the letters. Talk, repeat, the languages and the emoji are always shown, the
    /// others in pages.
    pub keyboard_bar: Vec<BarKey>,
    /// Where the keyboard opens, seen from the head: centimeters right, up and forward.
    pub keyboard_place: [i32; 3],
    /// How it is turned away from the eyes, in degrees: up, to the left, and leaning to the left.
    pub keyboard_turn: [i32; 3],
    /// A soft click with each key.
    pub key_sound: bool,
    /// The arm with the buttons that open everything.
    pub wrist: Wrist,
    /// How easily the panel appears, in percent. 0 wants the hand held exactly like `wrist_pose`.
    pub wrist_ease: u32,
    /// How the left hand looks to the eyes when the panel appears, in degrees: up, to the left, and leaning to
    /// the left. On the right wrist it is the other way around.
    pub wrist_pose: [i32; 3],
    /// Centimeters from the eyes to the wrist, at most.
    pub wrist_reach: u32,
    /// Where the panel is, from the left wrist as the eyes see it: millimeters right, up and towards
    /// you. On the right wrist it is the other way around.
    pub wrist_place: [i32; 3],
    /// How it is turned away from the eyes, like `keyboard_turn`.
    pub wrist_turn: [i32; 3],
    /// Where it floats, like `keyboard_place` and `keyboard_turn`.
    pub float_place: [i32; 3],
    pub float_turn: [i32; 3],
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Wrist {
    #[default]
    Left,
    Right,
    /// On no wrist: it stays in the air where it was put.
    Float,
    Off,
}
/// A key that can stand above the letters. The names are those of `android.top_bar`, where that has
/// the same key.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BarKey {
    Talk,
    /// Writes the last words again, and cancels while talking.
    Repeat,
    /// Only shown to those who type in two.
    Language,
    Emoji,
    Escape,
    Tab,
    Ctrl,
    Alt,
    Win,
    Shift,
    Left,
    Up,
    Down,
    Right,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    PrintScreen,
    Menu,
    Pause,
    CapsLock,
    NumLock,
    ScrollLock,
    PlayPause,
    Previous,
    Next,
    Mute,
    VolumeDown,
    VolumeUp,
    SelectAll,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Backspace,
    Enter,
    Space,
}
impl BarKey {
    /// What the keyboard has no other place for, the most used first.
    pub const USUAL: [Self; 31] = [
        Self::Talk,
        Self::Repeat,
        Self::Language,
        Self::Emoji,
        Self::Mute,
        Self::VolumeDown,
        Self::VolumeUp,
        Self::PlayPause,
        Self::PageUp,
        Self::PageDown,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
        Self::PrintScreen,
        Self::Insert,
        Self::Menu,
        Self::Previous,
        Self::Next,
        Self::CapsLock,
        Self::NumLock,
        Self::ScrollLock,
        Self::Pause,
    ];
    /// What is printed on it, in every language. Empty where a picture or a translated word is used.
    pub fn label(self) -> &'static str {
        match self {
            Self::Escape => "Esc",
            Self::Tab => "Tab",
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Win => "Win",
            Self::Shift => "Shift",
            Self::Left => "←",
            Self::Up => "↑",
            Self::Down => "↓",
            Self::Right => "→",
            Self::Delete => "Del",
            Self::Insert => "Ins",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PgUp",
            Self::PageDown => "PgDn",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::PrintScreen => "PrtSc",
            Self::Menu => "Menu",
            Self::Pause => "Pause",
            Self::CapsLock => "Caps",
            Self::NumLock => "Num",
            Self::ScrollLock => "ScrLk",
            Self::PlayPause => "Play",
            Self::Previous => "Prev",
            Self::Next => "Next",
            Self::Mute => "Mute",
            Self::VolumeDown => "Vol−",
            Self::VolumeUp => "Vol+",
            Self::Talk
            | Self::Repeat
            | Self::Language
            | Self::Emoji
            | Self::SelectAll
            | Self::Undo
            | Self::Redo
            | Self::Cut
            | Self::Copy
            | Self::Paste
            | Self::Backspace
            | Self::Enter
            | Self::Space => "",
        }
    }
}
impl Default for VrConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            subtitles: true,
            subtitles_size: 100,
            subtitles_transparency: 0,
            subtitles_distance: 150,
            subtitles_height: -14,
            keyboard_size: 100,
            keyboard_width: 100,
            keyboard_transparency: 50,
            keyboard_bend: 50,
            keyboard_background: false,
            typing_language: Default::default(),
            autocorrect: true,
            keyboard_bar: BarKey::USUAL.to_vec(),
            keyboard_place: [0, -32, 42],
            keyboard_turn: [0; 3],
            key_sound: true,
            wrist: Wrist::default(),
            wrist_ease: 50,
            // Flat in the air with its back up, slanting across the view.
            wrist_pose: [-24, -64, -114],
            wrist_reach: 65,
            wrist_place: [0, 120, 0],
            wrist_turn: [0; 3],
            float_place: [-28, -14, 45],
            float_turn: [0; 3],
        }
    }
}
impl VrConfig {
    pub const SIZE: RangeInclusive<u32> = 50..=200;
    pub const WIDTH: RangeInclusive<u32> = 70..=150;
    /// Never all the way, or it would be there and nobody could see it.
    pub const TRANSPARENCY: RangeInclusive<u32> = 0..=90;
    pub const DISTANCE: RangeInclusive<u32> = 60..=400;
    pub const HEIGHT: RangeInclusive<i32> = -35..=35;
    pub const BEND: RangeInclusive<u32> = 0..=100;
    pub const EASE: RangeInclusive<u32> = 0..=100;
    pub const WRIST_REACH: RangeInclusive<u32> = 45..=95;
    /// Millimeters from the wrist.
    pub const NEAR_WRIST: i32 = 500;
    /// Centimeters to each side of the head.
    pub const REACH: i32 = 300;

    pub fn validate(&self) -> anyhow::Result<()> {
        let percent = |name, value, range: RangeInclusive<u32>| {
            anyhow::ensure!(
                range.contains(&value),
                "vr.{name} must be in [{}, {}]",
                range.start(),
                range.end()
            );
            Ok(())
        };
        percent("subtitles_size", self.subtitles_size, Self::SIZE)?;
        percent("keyboard_size", self.keyboard_size, Self::SIZE)?;
        percent("keyboard_width", self.keyboard_width, Self::WIDTH)?;
        percent(
            "subtitles_transparency",
            self.subtitles_transparency,
            Self::TRANSPARENCY,
        )?;
        percent(
            "keyboard_transparency",
            self.keyboard_transparency,
            Self::TRANSPARENCY,
        )?;
        percent("keyboard_bend", self.keyboard_bend, Self::BEND)?;
        percent("wrist_ease", self.wrist_ease, Self::EASE)?;
        percent("wrist_reach", self.wrist_reach, Self::WRIST_REACH)?;
        percent(
            "subtitles_distance",
            self.subtitles_distance,
            Self::DISTANCE,
        )?;
        anyhow::ensure!(
            Self::HEIGHT.contains(&self.subtitles_height),
            "vr.subtitles_height must be in [-35, 35]"
        );
        anyhow::ensure!(
            self.keyboard_place
                .iter()
                .chain(&self.float_place)
                .all(|at| (-Self::REACH..=Self::REACH).contains(at)),
            "vr.keyboard_place and vr.float_place must be in [-300, 300]"
        );
        let near = -Self::NEAR_WRIST..=Self::NEAR_WRIST;
        anyhow::ensure!(
            self.wrist_place.iter().all(|at| near.contains(at)),
            "vr.wrist_place must be in [-500, 500]"
        );
        Ok(())
    }
}
