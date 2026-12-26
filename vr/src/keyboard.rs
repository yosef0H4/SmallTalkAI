//! The keyboard as a thing in the room: it opens in front of the user, and can be moved, made
//! larger and made see-through.
use crate::board::{self, Board, Language, Out, Talk};
use crate::draw::{Around, Painter, Palette};
use crate::emoji::Uses;
use crate::glide::Engine;
use crate::openvr::OpenVr;
use crate::panel::{feel, Do, Grab, Hand, Hands, Panel, Pointers};
use crate::pose::Pose;
use crate::texture::Card;
use crate::words::Words;
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender};
use smalltalkai::config::{AppConfig, VrConfig};
use std::path::PathBuf;
use std::sync::Arc;

/// Meters of one pixel at the normal size, where a key is 61 mm wide and 44 mm high, and
/// the keyboard 80 cm.
/// A fingertip or a shaking laser needs 22.
const PIXEL: f32 = 0.00039;
/// So far in front of the hand it is when it is pulled out.
const PULLED: f32 = 0.30;
/// The word lists take some memory. Closed for this long, the keyboard lets go of them.
const FORGET: f64 = 120_000.0;

pub struct Keyboard {
    panel: Panel,
    pub board: Board,
    painter: Painter,
    pub around: Around,
    pointers: Pointers,
    grab: Option<Grab>,
    /// It is held with the grip button, and not by the handle.
    grips: bool,
    gripped: [bool; 2],
    engines: (Sender<Loaded>, Receiver<Loaded>),
    loaded: Option<Language>,
    closed: f64,
    /// As they are in the file.
    saved: Uses,
}
type Loaded = (Language, Result<Engine>);

/// Next to the program, or in the source folder while developing.
fn words_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let beside = program.with_file_name("words");
    let source = |folder: &std::path::Path| folder.join("android/keyboard/src/main/assets/dict");
    std::iter::once(beside)
        .chain(program.ancestors().map(source))
        .find(|folder| folder.join("en_words.txt").is_file())
}

/// Which emoji are used most, as the phone keeps it: only on this computer.
fn uses_file() -> PathBuf {
    AppConfig::state_dir().join("emoji-uses.txt")
}

impl Keyboard {
    pub fn new(
        vr: &OpenVr,
        card: &Card,
        colors: Palette,
        language: Language,
        all: Vec<Language>,
    ) -> Result<Self> {
        let overlay = vr.create("smalltalkai.keyboard", "SmallTalkAI")?;
        let mut board = Board::new(language);
        board.set_languages(all);
        board.uses = Uses::parse(&std::fs::read_to_string(uses_file()).unwrap_or_default());
        let size = (board.wide(), board::HIGH);
        vr.accept_lasers(overlay, size.0, size.1)?;
        let saved = board.uses.clone();
        Ok(Self {
            panel: Panel::new(vr, card, overlay, size, 20)?,
            board,
            painter: Painter::new(colors),
            around: Around::default(),
            pointers: Pointers::default(),
            grab: None,
            grips: false,
            gripped: [false; 2],
            engines: crossbeam_channel::unbounded(),
            loaded: None,
            closed: 0.0,
            saved,
        })
    }
    pub fn is_open(&self) -> bool {
        self.panel.is_shown()
    }
    pub fn busy(&self) -> bool {
        self.pointers.busy() || self.grab.is_some()
    }
    /// Where our own lasers meet it.
    pub fn spots(&self) -> [Option<Pose>; 2] {
        self.pointers.spots()
    }
    /// Whether a hand works with the keyboard, or carries it.
    pub fn uses(&self, side: usize) -> bool {
        self.pointers.here()[side] || self.carries(side)
    }
    /// Whether a hand types or carries, and does not only point here.
    pub fn works(&self, side: usize) -> bool {
        self.pointers.presses(side) || self.carries(side)
    }
    /// How far away a hand meets it.
    pub fn distance(&self, hand: &Hand) -> Option<f32> {
        let (at, far) = self.panel.met(hand)?;
        let solid = self.painter.background() || self.board.key_at(at).is_some();
        solid.then_some(far)
    }
    pub fn carries(&self, side: usize) -> bool {
        self.grab.as_ref().is_some_and(|grab| grab.side == side)
    }
    pub fn set_colors(&mut self, colors: Palette) {
        self.painter.set_colors(colors);
    }

    pub fn open(&mut self, vr: &OpenVr, card: &Card, head: &Pose, config: &VrConfig) -> Result<()> {
        self.put(vr, head, config)?;
        self.look(vr, card, config)?;
        self.load();
        // Drawn before it appears, so nobody sees an old picture.
        self.draw(vr, card)?;
        self.panel.show(vr, true)
    }
    /// Into a hand that grips: it stays there until that lets go.
    pub fn pull(&mut self, vr: &OpenVr, side: usize, hand: &Hand, head: &Pose) -> Result<()> {
        let at = hand.tip.at + hand.tip.forward() * PULLED;
        self.panel.place(vr, Pose::facing(at, head.at))?;
        self.take(side, hand, true);
        self.gripped[side] = true;
        Ok(())
    }
    /// In front of the head, where it was the last time.
    pub fn put(&mut self, vr: &OpenVr, head: &Pose, config: &VrConfig) -> Result<()> {
        self.grab = None;
        let place = head.ahead(config.keyboard_place, config.keyboard_turn);
        self.panel.place(vr, place)
    }
    pub fn close(&mut self, vr: &OpenVr, now: f64) -> Result<()> {
        self.closed = now;
        self.grab = None;
        self.board.end_search();
        self.save_uses();
        (0..board::POINTERS).for_each(|id| self.board.leave(id));
        self.panel.show(vr, false)?;
        self.pointers.reset(vr, &self.panel)
    }
    fn save_uses(&mut self) {
        if self.saved != self.board.uses {
            self.saved.clone_from(&self.board.uses);
            if let Err(error) = std::fs::write(uses_file(), self.saved.save()) {
                tracing::warn!(%error, "the most used emoji are not remembered");
            }
        }
    }
    /// Size, width, background and transparency from the settings.
    pub fn look(&mut self, vr: &OpenVr, card: &Card, config: &VrConfig) -> Result<()> {
        self.board.set_width(config.keyboard_width);
        self.board.set_bar(&config.keyboard_bar);
        self.painter.set_background(config.keyboard_background);
        let size = (self.board.wide(), board::HIGH);
        self.panel.resize(vr, card, size)?;
        let pixel = PIXEL * config.keyboard_size as f32 / 100.0;
        self.panel.set_width(vr, size.0 as f32 * pixel)?;
        self.panel.set_bend(vr, config.keyboard_bend)?;
        // Only the keys: what is written on them stays solid.
        self.painter.set_transparency(config.keyboard_transparency);
        Ok(())
    }

    /// Reads the words of the language in use, on another thread.
    fn load(&mut self) {
        let language = self.board.language;
        if self.loaded == Some(language) {
            return;
        }
        self.loaded = Some(language);
        let tell = self.engines.0.clone();
        std::thread::spawn(move || {
            let engine = words_folder()
                .ok_or_else(|| anyhow::anyhow!("the word lists are missing"))
                .and_then(|folder| Words::load(&folder, language.code()))
                .map(Engine::new);
            let _ = tell.send((language, engine));
        });
    }
    fn words(&mut self, now: f64) {
        while let Ok((language, engine)) = self.engines.1.try_recv() {
            match engine {
                Ok(engine) if self.loaded == Some(language) => {
                    self.board.set_engine(Some(Arc::new(engine)));
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "typing without suggestions"),
            }
        }
        if !self.is_open() && self.loaded.is_some() && now - self.closed > FORGET {
            self.loaded = None;
            self.board.set_engine(None);
        }
    }

    /// One step. Returns what the user wants beyond the keyboard itself.
    pub fn step(
        &mut self,
        vr: &OpenVr,
        controls: &Hands,
        hands: &[Option<Hand>; 2],
        now: f64,
    ) -> Result<Vec<Out>> {
        self.words(now);
        if !self.is_open() {
            return Ok(Vec::new());
        }
        let (board, filled) = (&self.board, self.painter.background());
        let solid = |at| filled || board.key_at(at).is_some();
        let actions = self
            .pointers
            .read(vr, &self.panel, hands, None, solid, now)?;
        self.grip(vr, controls, hands);
        for action in actions {
            self.act(action, now);
        }
        self.board.tick(now);
        if let Some(grab) = &mut self.grab {
            if let Some(hand) = &hands[grab.side] {
                self.panel.place(vr, grab.carry(hand))?;
            }
        }
        let mut wants = Vec::new();
        for out in self.board.take() {
            match out {
                Out::Feel(id, strong) => {
                    feel(vr, &self.panel, controls, &self.pointers, id, strong);
                    if strong {
                        wants.push(out);
                    }
                }
                Out::Grab(id) => {
                    if let Some(hand) = &hands[id % 2] {
                        self.take(id % 2, hand, false);
                    }
                }
                other => wants.push(other),
            }
        }
        // After the language key.
        self.load();
        Ok(wants)
    }
    fn take(&mut self, side: usize, hand: &Hand, grips: bool) {
        self.grab = Some(Grab::new(side, hand, &self.panel.pose));
        self.grips = grips;
    }
    /// The grip button grabs the keyboard anywhere.
    fn grip(&mut self, vr: &OpenVr, controls: &Hands, hands: &[Option<Hand>; 2]) {
        for side in 0..2 {
            let hand = hands[side].as_ref();
            let (grips, here) = hand.map_or((false, false), |h| self.pointers.grips(side, h));
            let begins = !std::mem::replace(&mut self.gripped[side], grips) && grips;
            if let Some(hand) = hand.filter(|_| begins && here) {
                // Also from one hand to the other.
                self.take(side, hand, true);
                controls.feel(vr, side, true);
                self.board.leave(side);
                self.board.leave(side + 2);
            }
        }
    }
    fn act(&mut self, action: Do, now: f64) {
        let holds =
            |id: usize| matches!(&self.grab, Some(grab) if self.grips && grab.side == id % 2);
        match action {
            // A hand that carries the keyboard does not type.
            Do::Point(id, _) | Do::Press(id, _) if holds(id) => {}
            Do::Point(id, at) => self.board.point(id, Some(at), now),
            Do::Press(id, at) => self.board.press(id, at, now),
            Do::Release(id) => self.board.release(id, now),
            Do::Leave(id) => self.board.point(id, None, now),
            Do::Scroll(id, across, down) => match &mut self.grab {
                // Nearer and farther along the laser.
                Some(grab) if grab.side == id % 2 => {
                    grab.farther(1.0 - down * 0.06);
                }
                _ => self.board.scroll(across, down, now),
            },
        }
    }
    /// Where it was put, once it has been let go: centimeters right, up and forward of the head,
    /// and the degrees it is turned away from the eyes.
    pub fn moved(&mut self, head: &Pose) -> Option<([i32; 3], [i32; 3])> {
        let grab = self.grab.as_ref()?;
        let held = if self.grips {
            self.gripped[grab.side]
        } else {
            self.board.is_held()
        };
        if held {
            return None;
        }
        self.grab = None;
        Some(head.place_ahead(&self.panel.pose, VrConfig::REACH))
    }
    pub fn talk(&mut self, talk: Talk) {
        self.board.set_talk(talk);
    }
    pub fn draw(&mut self, vr: &OpenVr, card: &Card) -> Result<()> {
        if let Some(rows) = self.painter.draw(&self.board, &self.around) {
            self.panel
                .draw(vr, card, &self.painter.picture.pixels, rows)?;
        }
        Ok(())
    }
}
