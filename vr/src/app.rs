//! Puts everything together: one loop that sleeps as long as nothing needs it.
use crate::board::{Language, Modifier, Named, Out, Press, Talk};
use crate::buttons::{Button, On};
use crate::captions::Captions;
use crate::draw::{Palette, DARK, LIGHT, OLED};
use crate::keyboard::Keyboard;
use crate::lasers::Lasers;
use crate::openvr::{Event, OpenVr};
use crate::panel::{Hand, Hands};
use crate::pose::Pose;
use crate::speech::{self, Heard, Say};
use crate::texture::Card;
use crate::wrist::WristAndPage;
use crate::writer::{self, Chat};
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender};
use smalltalkai::config::{AppConfig, TypingLanguage, UiLanguage, UiTheme, VrConfig, Wrist};
use smalltalkai::localization::{tr, Locale};
use smalltalkai::subtitles::live::Caption;
use std::time::{Duration, Instant};

/// Changes made with the keyboard's own buttons are saved this long after the last one.
const SAVE: f64 = 1200.0;
/// How long something the user should know stays, in milliseconds.
const NOTE: f64 = 4000.0;

pub struct App {
    vr: OpenVr,
    card: Card,
    config: AppConfig,
    keyboard: Keyboard,
    buttons: WristAndPage,
    captions: Captions,
    hands: Hands,
    lasers: Lasers,
    heard: Receiver<Heard>,
    say: Sender<Say>,
    chat: Chat,
    /// The window in front and its program.
    front: Option<(isize, String)>,
    looked: f64,
    /// The user wants the chat of games that have one, and not their text boxes.
    wants_chat: bool,
    talk: Talk,
    waveform: String,
    subtitles: (bool, Caption),
    note: Option<(String, f64)>,
    unsaved: Option<f64>,
    started: Instant,
    last: f64,
}

fn colors(theme: UiTheme) -> Palette {
    match theme {
        UiTheme::Light => LIGHT,
        UiTheme::Oled => OLED,
        // Bright white in the dark of a headset hurts, so "automatic" is dark here.
        UiTheme::Dark | UiTheme::Auto => DARK,
    }
}
fn set_language(language: UiLanguage) -> Language {
    match smalltalkai::localization::set_language(language) {
        Locale::Ar => Language::Arabic,
        Locale::En => Language::English,
    }
}
/// What the user types in. By itself, what the computer has keyboards for.
fn languages(chosen: TypingLanguage, shown: Language) -> Vec<Language> {
    static COMPUTER: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let both = [Language::English, Language::Arabic];
    match chosen {
        TypingLanguage::En => vec![Language::English],
        TypingLanguage::Ar => vec![Language::Arabic],
        TypingLanguage::Both => both.to_vec(),
        TypingLanguage::Auto => {
            let computer = COMPUTER.get_or_init(|| {
                let found = smalltalkai::capture::input_language::keyboard_languages();
                found.languages.into_iter().map(|one| one.id).collect()
            });
            let used = |language: &Language| {
                *language == shown || computer.iter().any(|id| id.starts_with(language.code()))
            };
            both.into_iter().filter(used).collect()
        }
    }
}

impl App {
    pub fn new(vr: OpenVr, config: AppConfig) -> Result<Self> {
        let language = set_language(config.general.ui_language);
        let typed = languages(config.vr.typing_language, language);
        let card = Card::new(&vr)?;
        let (tell, heard) = crossbeam_channel::unbounded();
        let watch = tell.clone();
        smalltalkai::common::settings_watch::spawn(AppConfig::config_path(), move || {
            watch.send(Heard::Settings).is_ok()
        });
        speech::captions(tell.clone());
        Ok(Self {
            keyboard: Keyboard::new(&vr, &card, colors(config.general.ui_theme), language, typed)?,
            buttons: WristAndPage::new(&vr, &card)?,
            captions: Captions::new(&vr, &card, &config)?,
            say: speech::dictation(tell),
            hands: Hands::new(&vr),
            lasers: Lasers::new(&vr)?,
            heard,
            chat: Chat::new(),
            front: None,
            looked: f64::MIN,
            wants_chat: false,
            talk: Talk::Off,
            waveform: String::new(),
            subtitles: Default::default(),
            note: None,
            unsaved: None,
            started: Instant::now(),
            last: 0.0,
            vr,
            card,
            config,
        })
    }

    /// Until SteamVR closes or the settings turn this off.
    pub fn run(mut self) -> Result<()> {
        loop {
            self.wait();
            while let Some(event) = self.vr.event() {
                if event == Event::Quit {
                    self.vr.quitting();
                    self.save(true);
                    return Ok(());
                }
            }
            while let Ok(heard) = self.heard.try_recv() {
                self.hear(heard)?;
            }
            if !self.config.vr.enabled {
                return Ok(());
            }
            self.step()?;
        }
    }
    /// With each picture while something moves, and now and then while nothing is shown.
    fn wait(&self) {
        let close = self.keyboard.busy() || self.buttons.busy() || self.captions.is_moving();
        if close && self.vr.wait_frame(30) {
            return;
        }
        let milliseconds = if close {
            10
        } else if self.keyboard.is_open() || self.buttons.is_shown() || self.captions.is_shown() {
            25
        } else {
            100
        };
        // Whatever is heard ends the sleep, and is then read by the loop.
        let mut select = crossbeam_channel::Select::new();
        select.recv(&self.heard);
        let _ = select.ready_timeout(Duration::from_millis(milliseconds));
    }

    fn step(&mut self) -> Result<()> {
        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let passed = now - std::mem::replace(&mut self.last, now);
        self.chat.tick();
        let poses = self.vr.poses();
        if !poses[0].valid {
            return Ok(());
        }
        let head = Pose::from(&poses[0].matrix);
        let spots = self.spots();
        let aimed = spots.map(|spot| spot.is_some());
        let hands = self.hands.read(&self.vr, &poses, aimed);
        if self.keyboard.is_open() || self.buttons.is_shown() {
            self.look_front(now);
        }

        // What is nearer gets the hand, until it lets go.
        let side_worn = match self.config.vr.wrist {
            Wrist::Left => Some(0),
            Wrist::Right => Some(1),
            Wrist::Float | Wrist::Off => None,
        };
        let taken = |side: usize, hand: &Hand| {
            if side_worn == Some(side) {
                // The buttons do not come up in front of a keyboard that the hand points at. But when
                // they are there already, they stay until it types: it may have opened behind them.
                if self.buttons.wears(side) {
                    return self.keyboard.works(side);
                }
                return self.keyboard.uses(side);
            }
            let keys = self.keyboard.distance(hand).unwrap_or(f32::MAX);
            let buttons = self.buttons.distance(hand).unwrap_or(f32::MAX);
            !self.buttons.carries(side) && (self.keyboard.works(side) || keys < buttons)
        };
        let free = [0, 1].map(|side| hands[side].filter(|hand| !taken(side, hand)));
        let (vr, controls) = (&self.vr, &self.hands);
        let config = &self.config.vr;
        let did = self.buttons.step(vr, controls, &free, &head, config, now)?;
        if let Some((place, turn)) = did.moved {
            let vr = &mut self.config.vr;
            if vr.wrist == Wrist::Float {
                (vr.float_place, vr.float_turn) = (place, turn);
            } else {
                (vr.wrist_place, vr.wrist_turn) = (place, turn);
            }
            self.unsaved = Some(now);
        }
        if let Some((pose, reach)) = did.posed {
            (self.config.vr.wrist_pose, self.config.vr.wrist_reach) = (pose, reach);
            let what = if crate::wrist::is_common(pose) {
                "vr.lock_common"
            } else {
                "vr.lock_done"
            };
            self.note = Some((tr(what), now + NOTE));
            self.unsaved = Some(now);
        }
        for (slider, part) in did.slid {
            let vr = &mut self.config.vr;
            if slider == Button::Ease {
                // In steps of 5.
                vr.wrist_ease = (part * 20.0).round() as u32 * 5;
            } else if !self.buttons.is_locked() {
                vr.wrist_pose[2] = ((1.0 - 2.0 * part) * crate::buttons::TURN).round() as i32;
            }
            self.unsaved = Some(now);
        }
        for button in did.pressed {
            self.button(button, &head, now)?;
        }
        if let Some((side, hand)) = did.pulls.and_then(|side| Some((side, hands[side]?))) {
            if !self.keyboard.is_open() {
                self.button(Button::Keyboard, &head, now)?;
            }
            self.keyboard.pull(&self.vr, side, &hand, &head)?;
        }
        // What is nearer gets the hand.
        let here = self.buttons.here();
        let others =
            [0, 1].map(|side| hands[side].filter(|_| !here[side] || self.keyboard.carries(side)));
        self.keyboard(&others, &head, now)?;
        let spots = self.spots();
        self.lasers.draw(&self.vr, &hands, spots, head.at)?;
        self.show(now)?;
        self.captions.step(&self.vr, &head, &self.config, passed)?;
        if self.unsaved.is_some_and(|since| now - since > SAVE) {
            self.save(false);
        }
        Ok(())
    }

    /// Where the lasers end, on the buttons or on the keyboard.
    fn spots(&self) -> [Option<Pose>; 2] {
        let (buttons, keys) = (self.buttons.spots(), self.keyboard.spots());
        [0, 1].map(|side| buttons[side].or(keys[side]))
    }

    // The keyboard and the buttons.

    fn button(&mut self, button: Button, head: &Pose, now: f64) -> Result<()> {
        if let Some(key) = button.key() {
            self.keyboard.board.tap(&key);
            return self.obey_all(now);
        }
        if button == Button::Chat {
            self.change_target();
            return Ok(());
        }
        let vr = &mut self.config.vr;
        match button {
            Button::Keyboard if self.keyboard.is_open() => self.keyboard.close(&self.vr, now)?,
            Button::Keyboard => {
                self.keyboard
                    .open(&self.vr, &self.card, head, &self.config.vr)?;
            }
            Button::Subtitles => speech::toggle_subtitles(),
            Button::Smaller => bigger(&mut vr.subtitles_size, -1),
            Button::Larger => bigger(&mut vr.subtitles_size, 1),
            Button::Fainter => fainter(&mut vr.subtitles_transparency, 1),
            Button::Clearer => fainter(&mut vr.subtitles_transparency, -1),
            Button::Wear(wrist) => {
                if wrist == Wrist::Float && vr.wrist != wrist {
                    if let Some((place, turn)) = self.buttons.pop(head) {
                        (vr.float_place, vr.float_turn) = (place, turn);
                    }
                }
                vr.wrist = wrist;
                let how = match wrist {
                    Wrist::Left | Wrist::Right => "vr.wrist_on",
                    Wrist::Float => "vr.wrist_float",
                    Wrist::Off => "vr.wrist_off",
                };
                self.note = Some((tr(how), now + NOTE));
                self.show_captions()?;
            }
            // The others are keys.
            _ => {
                let wrist = vr.wrist;
                copy_own(&VrConfig::default(), vr);
                vr.wrist = wrist;
                self.keyboard.look(&self.vr, &self.card, vr)?;
                if self.keyboard.is_open() {
                    self.keyboard.put(&self.vr, head, vr)?;
                }
            }
        }
        if !matches!(button, Button::Keyboard | Button::Subtitles) {
            self.unsaved = Some(now);
            self.captions
                .configure(&self.vr, &self.card, &self.config)?;
        }
        Ok(())
    }
    fn keyboard(&mut self, hands: &[Option<Hand>; 2], head: &Pose, now: f64) -> Result<()> {
        for out in self.keyboard.step(&self.vr, &self.hands, hands, now)? {
            self.obey(out, now)?;
        }
        if let Some((place, turn)) = self.keyboard.moved(head) {
            self.config.vr.keyboard_place = place;
            self.config.vr.keyboard_turn = turn;
            self.unsaved = Some(now);
        }
        Ok(())
    }
    /// What was asked for while the keyboard is closed.
    fn obey_all(&mut self, now: f64) -> Result<()> {
        for out in self.keyboard.board.take() {
            self.obey(out, now)?;
        }
        Ok(())
    }
    fn obey(&mut self, out: Out, now: f64) -> Result<()> {
        match out {
            Out::Text(text) => self.write(&text),
            Out::Back(count) if self.to_chat() => self.chat.back(count),
            Out::Back(count) => {
                let back = Press::Named(Named::Backspace);
                (0..count).for_each(|_| writer::press(&back, &[]));
            }
            Out::Enter if self.to_chat() => self.chat.send(),
            Out::Enter => writer::text("\n"),
            // The chat has no cursor and few shortcuts.
            Out::Key(key, with) if self.to_chat() && !writer::beyond_text(&key, &with) => {
                if with == [Modifier::Ctrl] {
                    match key {
                        Press::Char('v') => self.chat.paste(),
                        Press::Char('z') => self.chat.undo(),
                        Press::Named(Named::Backspace) => self.chat.back_word(),
                        _ => {}
                    }
                }
            }
            Out::Key(key, with) => writer::press(&key, &with),
            Out::Talk => self.press_talk(),
            Out::CancelTalk => drop(self.say.send(Say::Cancel)),
            // As on the phone: one place to say it again, or to stop saying it.
            Out::Repeat if self.talk != Talk::Off => drop(self.say.send(Say::Cancel)),
            Out::Repeat => drop(self.say.send(Say::Repeat)),
            Out::Target => {
                self.change_target();
            }
            Out::Close => {
                self.chat.clear();
                self.keyboard.close(&self.vr, now)?;
            }
            Out::Bigger(by) => {
                bigger(&mut self.config.vr.keyboard_size, by);
                self.changed_keyboard(now)?;
            }
            Out::Wider(by) => {
                let width = &mut self.config.vr.keyboard_width;
                *width = stepped(*width, by, VrConfig::WIDTH);
                self.changed_keyboard(now)?;
            }
            Out::Fainter(by) => {
                fainter(&mut self.config.vr.keyboard_transparency, by);
                self.changed_keyboard(now)?;
            }
            Out::Bend(by) => {
                let bend = &mut self.config.vr.keyboard_bend;
                *bend = stepped(*bend, by * 2, VrConfig::BEND);
                self.changed_keyboard(now)?;
            }
            Out::Feel(..) if self.config.vr.key_sound => crate::click::click(),
            Out::Feel(..) | Out::Grab(_) => {}
        }
        Ok(())
    }
    fn changed_keyboard(&mut self, now: f64) -> Result<()> {
        self.unsaved = Some(now);
        self.keyboard.look(&self.vr, &self.card, &self.config.vr)
    }
    fn show(&mut self, now: f64) -> Result<()> {
        if self.note.as_ref().is_some_and(|(_, until)| now > *until) {
            self.note = None;
            self.show_captions()?;
        }
        let talk = match self.talk {
            Talk::Off => None,
            Talk::Listening => Some(self.waveform.clone()),
            Talk::Writing => Some(tr("vr.writing")),
        };
        let chat = self.to_chat();
        let line = match &self.note {
            Some((note, _)) => note.clone(),
            None if chat => self.chat.text().to_owned(),
            None => self.keyboard.board.typed().to_owned(),
        };
        let target = match &self.front {
            _ if chat => tr("vr.chat"),
            Some((_, program)) => program.clone(),
            None => "—".into(),
        };
        let on = On {
            chat,
            has_chat: self.has_chat(),
            target: smalltalkai::localization::format("vr.target", &[("place", &target)]),
            edit: talk.is_some() || self.note.is_none() && !line.is_empty(),
            line,
            wrist: self.config.vr.wrist,
            locked: false,
            turn: crate::wrist::turned_over(self.config.vr.wrist_pose),
            ease: self.config.vr.wrist_ease,
            keyboard: self.keyboard.is_open(),
            subtitles: self.subtitles.0,
            talk,
        };
        if self.buttons.is_shown() {
            let colors = colors(self.config.general.ui_theme);
            self.buttons.draw(&self.vr, &self.card, &on, colors)?;
        }
        if self.keyboard.is_open() {
            self.keyboard.board.chat = chat;
            let around = &mut self.keyboard.around;
            around.target = target;
            around.text = chat.then(|| self.chat.text().to_owned());
            around.note = self.note.as_ref().map_or(String::new(), |(n, _)| n.clone());
            around.waveform.clone_from(&self.waveform);
            self.keyboard.draw(&self.vr, &self.card)?;
        }
        Ok(())
    }

    // Where the text goes.

    fn look_front(&mut self, now: f64) {
        if now - self.looked < 300.0 {
            return;
        }
        self.looked = now;
        let front = writer::front();
        if front != self.front {
            self.front = front;
            self.keyboard.board.forget_line();
        }
    }
    fn has_chat(&self) -> bool {
        self.front
            .as_ref()
            .is_some_and(|(_, program)| writer::has_chat(program))
    }
    fn to_chat(&self) -> bool {
        // Without a way to type, a chat is all there is.
        cfg!(not(windows)) || self.wants_chat && self.has_chat()
    }
    /// Between the chat and the text boxes. What was written comes along into the chat, as no box may
    /// have been open for it.
    fn change_target(&mut self) {
        if !self.has_chat() {
            return;
        }
        let written = self.keyboard.board.typed().trim_end().to_owned();
        self.chat.clear();
        self.wants_chat = !self.to_chat();
        if self.to_chat() && !written.is_empty() {
            self.chat.write(&written);
        }
        self.keyboard.board.forget_line();
    }
    fn write(&mut self, text: &str) {
        if self.to_chat() {
            self.chat.write(text);
        } else {
            writer::text(text);
        }
    }

    // Voice typing and subtitles.

    fn press_talk(&mut self) {
        let order = match self.talk {
            Talk::Off => Say::Start,
            Talk::Listening => Say::Stop,
            Talk::Writing => return,
        };
        if order == Say::Start {
            self.waveform.clear();
            self.set_talk(Talk::Listening);
        }
        let _ = self.say.send(order);
    }
    fn set_talk(&mut self, talk: Talk) {
        self.talk = talk;
        self.keyboard.talk(talk);
    }
    fn hear(&mut self, heard: Heard) -> Result<()> {
        match heard {
            Heard::Waveform(bars) => {
                self.waveform = bars;
                return self.show_captions();
            }
            Heard::Writing => self.set_talk(Talk::Writing),
            Heard::Text(text) => self.spoken(&text),
            Heard::Ended(note) => {
                self.set_talk(Talk::Off);
                if !note.is_empty() {
                    let now = self.started.elapsed().as_secs_f64() * 1000.0;
                    self.note = Some((note, now + NOTE));
                }
            }
            Heard::Caption(on, caption) => self.subtitles = (on, caption),
            Heard::Settings => return self.reload(),
        }
        self.show_captions()
    }
    fn spoken(&mut self, text: &str) {
        self.looked = f64::MIN;
        self.look_front(0.0);
        self.keyboard.board.spoken(text);
        if self.keyboard.is_open() {
            return;
        }
        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        if let Err(error) = self.obey_all(now) {
            tracing::warn!(%error, "what was said could not be written");
        }
        if self.to_chat() && self.config.vr.wrist == Wrist::Off {
            // Nobody could press "Send".
            self.chat.send();
        }
    }
    /// The subtitles, or what dictation is doing while no keyboard shows it.
    fn show_captions(&mut self) -> Result<()> {
        let doing = match self.talk {
            _ if self.keyboard.is_open() => None,
            Talk::Listening => Some(self.waveform.clone()),
            Talk::Writing => Some(tr("vr.writing")),
            Talk::Off => self.note.as_ref().map(|(note, _)| note.clone()),
        };
        let caption = match doing {
            Some(text) => Caption {
                settled: text,
                unsure: String::new(),
            },
            None if self.config.vr.subtitles && self.subtitles.0 => self.subtitles.1.clone(),
            None => Caption::default(),
        };
        self.captions.show(&self.vr, &self.card, caption)
    }

    // The settings.

    fn reload(&mut self) -> Result<()> {
        let mut config = match AppConfig::load() {
            Ok(config) => config,
            Err(error) => {
                tracing::warn!(%error, "keeping the old settings");
                return Ok(());
            }
        };
        if self.unsaved.is_some() {
            // The user is changing these right now, with the buttons.
            copy_own(&self.config.vr, &mut config.vr);
        }
        let language = set_language(config.general.ui_language);
        self.keyboard
            .board
            .set_languages(languages(config.vr.typing_language, language));
        self.keyboard.set_colors(colors(config.general.ui_theme));
        self.config = config;
        self.keyboard.look(&self.vr, &self.card, &self.config.vr)?;
        self.captions
            .configure(&self.vr, &self.card, &self.config)?;
        self.show_captions()
    }
    /// The file is the only place these are kept, and the settings window shows them too.
    fn save(&mut self, now: bool) {
        if self.unsaved.take().is_none() {
            return;
        }
        let own = self.config.vr.clone();
        let saving = std::thread::spawn(move || {
            // Windows does not replace a file while another program reads it.
            for wait in [50, 200, 800, 0] {
                let saved = AppConfig::update(|config| {
                    copy_own(&own, &mut config.vr);
                    Ok(())
                });
                match saved {
                    Ok(_) => break,
                    Err(_) if wait > 0 => std::thread::sleep(Duration::from_millis(wait)),
                    Err(error) => tracing::warn!(%error, "size and place were not saved"),
                }
            }
        });
        if now {
            let _ = saving.join();
        }
    }
}

/// What can be changed inside the headset.
fn copy_own(from: &VrConfig, to: &mut VrConfig) {
    to.keyboard_size = from.keyboard_size;
    to.keyboard_width = from.keyboard_width;
    to.keyboard_transparency = from.keyboard_transparency;
    to.keyboard_place = from.keyboard_place;
    to.keyboard_turn = from.keyboard_turn;
    to.keyboard_bend = from.keyboard_bend;
    to.wrist = from.wrist;
    to.wrist_ease = from.wrist_ease;
    to.wrist_pose = from.wrist_pose;
    to.wrist_reach = from.wrist_reach;
    to.wrist_place = from.wrist_place;
    to.wrist_turn = from.wrist_turn;
    to.float_place = from.float_place;
    to.float_turn = from.float_turn;
    to.subtitles_size = from.subtitles_size;
    to.subtitles_transparency = from.subtitles_transparency;
}
fn stepped(value: u32, by: i32, range: std::ops::RangeInclusive<u32>) -> u32 {
    (value.saturating_add_signed(by * 5)).clamp(*range.start(), *range.end())
}
fn bigger(size: &mut u32, by: i32) {
    *size = stepped(*size, by, VrConfig::SIZE);
}
fn fainter(transparency: &mut u32, by: i32) {
    *transparency = stepped(*transparency, by, VrConfig::TRANSPARENCY);
}
