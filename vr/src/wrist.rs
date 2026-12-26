//! The small panel in both its places: above a hand that is held flat, and a page of SteamVR's menu.
use crate::buttons::{Button, Buttons, On, FIRST, WIDE};
use crate::draw::{Palette, Picture, Surface, ON_BLUE};
use crate::key_icons::KEYBOARD;
use crate::openvr::OpenVr;
use crate::panel::{feel, Do, Grab, Hand, Hands, Panel, Pointers};
use crate::pose::{Pose, V3};
use crate::texture::{bytes, Card};
use anyhow::Result;
use smalltalkai::config::{VrConfig, Wrist};
use smalltalkai::localization::tr;

const METERS: f32 = 0.19;
/// The wrist is so far behind the middle of the controller.
const WRIST: f32 = 0.10;
const PAGE_METERS: f32 = 1.6;
/// A hand that moves farther while it is held like that only passes by. Meters.
const STILL: f32 = 0.05;
/// Out of sight or unused for this long, it goes back to the first row.
const FORGET: f64 = 5000.0;
/// Floating so far from the head, it comes along.
const LEFT_BEHIND: f32 = 1.5;

/// One set of buttons and where it is shown.
struct Set {
    panel: Panel,
    buttons: Buttons,
    pointers: Pointers,
}
impl Set {
    fn new(vr: &OpenVr, card: &Card, overlay: u64, fixed: bool) -> Result<Self> {
        let buttons = Buttons::new(fixed);
        let size = (WIDE, buttons.picture.high as u32);
        vr.accept_lasers(overlay, size.0, size.1)?;
        Ok(Self {
            panel: Panel::new(vr, card, overlay, size, 30)?,
            buttons,
            pointers: Pointers::default(),
        })
    }
    fn read(
        &mut self,
        vr: &OpenVr,
        controls: &Hands,
        hands: &[Option<Hand>; 2],
        own: Option<usize>,
        now: f64,
    ) -> Result<Vec<Button>> {
        let mut pressed = self.buttons.held(now);
        for action in self
            .pointers
            .read(vr, &self.panel, hands, own, |_| true, now)?
        {
            match action {
                Do::Point(id, at) => {
                    if self.buttons.point(id, Some(at)) {
                        feel(vr, &self.panel, controls, &self.pointers, id, false);
                    }
                }
                Do::Press(id, at) => {
                    if let Some(button) = self.buttons.press(id, at, now) {
                        feel(vr, &self.panel, controls, &self.pointers, id, true);
                        pressed.push(button);
                    }
                }
                Do::Release(id) => self.buttons.release(id),
                Do::Leave(id) => self.buttons.leave(id),
                Do::Scroll(..) => {}
            }
        }
        Ok(pressed)
    }
    fn draw(
        &mut self,
        vr: &OpenVr,
        card: &Card,
        on: &On,
        more: bool,
        colors: Palette,
    ) -> Result<()> {
        if self.buttons.draw(on, more, colors) {
            let picture = &self.buttons.picture;
            let high = picture.high as u32;
            self.panel.resize(vr, card, (WIDE, high))?;
            self.panel.draw(vr, card, &picture.pixels, (0, high))?;
        }
        Ok(())
    }
}

pub struct WristAndPage {
    wrist: Set,
    page: Set,
    /// The side and the hand that wear it now.
    worn: Option<(usize, Hand)>,
    /// The first row in the room. The others hang below it.
    first: Pose,
    /// `first` is where it floats.
    floats: bool,
    /// The other hand moves it.
    grab: Option<Grab>,
    /// The panel stays on the hand, however it is held.
    locked: bool,
    /// What the slider says about the hand now, while it is locked.
    turn: Option<i32>,
    /// Since when and where the hand rests as it should be to show the panel.
    looked: Option<(f64, V3)>,
    more: bool,
    /// Stays while it is in sight, so nothing goes away under the pointer.
    edit: bool,
    /// In sight, or in use while it floats, for the last time.
    seen: f64,
    now: f64,
    gripped: [bool; 2],
}

/// What `WristAndPage::step` found out.
#[derive(Default)]
pub struct Did {
    pub pressed: Vec<Button>,
    /// The hand that pulls the keyboard out.
    pub pulls: Option<usize>,
    /// Where the panel was put, as `VrConfig` has it for a wrist or for floating.
    pub moved: Option<([i32; 3], [i32; 3])>,
    /// How the hand was held when the panel was unlocked: `VrConfig::wrist_pose` and `wrist_reach`.
    pub posed: Option<([i32; 3], u32)>,
    /// Sliders that were moved, and how far to the right: 0 to 1.
    pub slid: Vec<(Button, f32)>,
}

fn wrist_of(grip: &Pose) -> V3 {
    grip.out(V3(0.0, 0.0, WRIST))
}
/// The middle of the whole panel, from its first row.
fn whole(first: &Pose, high: u32) -> Pose {
    let below = (high as f32 - FIRST as f32) / 2.0 * METERS / WIDE as f32;
    Pose {
        at: first.out(V3(0.0, -below, 0.0)),
        ..*first
    }
}
/// The same place at the other wrist.
fn mirrored(side: usize, place: [f32; 3], turn: [f32; 3]) -> (V3, [f32; 3]) {
    let way = if side == 0 { 1.0 } else { -1.0 };
    (
        V3(place[0] * way, place[1], place[2]),
        [turn[0], turn[1] * way, turn[2] * way],
    )
}
/// The first row, near the wrist as the eyes see it, however the wrist is turned. All is seen from the
/// head and nothing from the room, so it is the same for someone who lies down.
fn beside(wrist: V3, side: usize, head: &Pose, config: &VrConfig) -> Pose {
    let place = config.wrist_place.map(|mm| mm as f32 / 1000.0);
    let (place, turn) = mirrored(side, place, config.wrist_turn.map(|by| by as f32));
    let at = wrist + head.turn(place);
    Pose::facing_head(at, head).then(&Pose::turned(turn))
}
/// The other way: what to save after it was moved.
fn place_of(wrist: V3, side: usize, head: &Pose, first: &Pose) -> ([i32; 3], [i32; 3]) {
    let seen = Pose { at: wrist, ..*head };
    let at = seen.inside(first.at);
    let turn = Pose::facing_head(first.at, head).of(first).turns();
    let (at, turn) = mirrored(side, [at.0, at.1, at.2], turn);
    let most = VrConfig::NEAR_WRIST;
    let place = [at.0, at.1, at.2].map(|m| ((m * 1000.0).round() as i32).clamp(-most, most));
    (place, turn.map(|by| by.round() as i32))
}
/// How the hand must look to the eyes for the panel to appear. All is seen from the head and nothing from the
/// room, so it is the same for someone who lies down.
struct Watch {
    pose: Pose,
    /// Degrees that the hand may be turned another way.
    apart: f32,
    /// Meters from the eyes to the wrist.
    farthest: f32,
    /// How much the eyes are on it.
    seen: f32,
    /// Milliseconds that it rests there.
    hold: f32,
}
/// `apart`, `seen` and `hold` for `VrConfig::wrist_ease` 0, 50 and 100. Hands at play and at rest are 45
/// degrees and more away from the usual pose.
const EASE: [[f32; 3]; 3] = [
    [20.0, 0.93, 500.0],
    [32.0, 0.90, 300.0],
    [50.0, 0.82, 150.0],
];
impl Watch {
    /// When the panel is `shown`, less is enough, so it stays while its buttons are pressed.
    fn new(config: &VrConfig, side: usize, shown: bool) -> Self {
        let part = config.wrist_ease.min(100) as f32 / 50.0;
        let first = usize::from(part > 1.0);
        let [apart, seen, hold] = [0, 1, 2].map(|at| {
            EASE[first][at] + (EASE[first + 1][at] - EASE[first][at]) * (part - first as f32)
        });
        let farthest = config.wrist_reach as f32 / 100.0;
        let turn = mirrored(side, [0.0; 3], config.wrist_pose.map(|by| by as f32)).1;
        Self {
            pose: Pose::turned(turn),
            apart: if shown { apart + 25.0 } else { apart },
            farthest: if shown { farthest + 0.12 } else { farthest },
            seen: if shown { 0.70 } else { seen },
            hold: if shown { 0.0 } else { hold },
        }
    }
    fn is_met(&self, head: &Pose, grip: &Pose, panel: V3) -> bool {
        let wrist = wrist_of(grip);
        let looks = |at: V3| head.forward().dot((at - head.at).unit(V3::UP)) > self.seen;
        (head.at - wrist).length() < self.farthest
            && look_of(head, grip).apart(&self.pose) < self.apart
            && (looks(wrist) || looks(panel))
    }
}
/// How a hand looks to the eyes, wherever it is in the view.
fn look_of(head: &Pose, grip: &Pose) -> Pose {
    Pose::facing_head(wrist_of(grip), head).of(grip)
}
/// The other way: `VrConfig::wrist_pose` and `wrist_reach` for a hand as it is held now.
fn pose_of(head: &Pose, grip: &Pose, side: usize) -> ([i32; 3], u32) {
    let turn = mirrored(side, [0.0; 3], look_of(head, grip).turns()).1;
    let reach = (head.at - wrist_of(grip)).length() * 100.0 + 10.0;
    let (least, most) = VrConfig::WRIST_REACH.into_inner();
    (
        turn.map(|by| by.round() as i32),
        (reach as u32).clamp(least, most),
    )
}
/// What the slider says: 0 with the thumb up, and more the farther the back of the hand is turned up.
pub fn turned_over(pose: [i32; 3]) -> i32 {
    -pose[2]
}
/// Whether hands are often held like this while playing or at rest.
pub fn is_common(pose: [i32; 3]) -> bool {
    let pose = Pose::turned(pose.map(|by| by as f32));
    let usual = [[-45.0, 0.0, 0.0], [-45.0, 0.0, -45.0], [-15.0, 0.0, -20.0]];
    usual
        .iter()
        .any(|turn| Pose::turned(*turn).apart(&pose) < 35.0)
}

impl WristAndPage {
    pub fn new(vr: &OpenVr, card: &Card) -> Result<Self> {
        let mut wrist = Set::new(
            vr,
            card,
            vr.create("smalltalkai.hand", "SmallTalkAI")?,
            false,
        )?;
        wrist.panel.set_width(vr, METERS)?;
        let (page, sign) = vr.create_page("smalltalkai.menu", "SmallTalkAI")?;
        let mut page = Set::new(vr, card, page, true)?;
        page.panel.set_width(vr, PAGE_METERS)?;
        draw_sign(vr, sign)?;
        Ok(Self {
            wrist,
            page,
            worn: None,
            first: Pose::turned([0.0; 3]),
            floats: false,
            grab: None,
            locked: false,
            turn: None,
            looked: None,
            more: false,
            edit: false,
            seen: 0.0,
            now: 0.0,
            gripped: [false; 2],
        })
    }
    /// Where our own lasers meet the buttons on the hand.
    pub fn spots(&self) -> [Option<Pose>; 2] {
        self.wrist.pointers.spots()
    }
    /// The hands that point at the buttons on the other hand, or touch them.
    pub fn here(&self) -> [bool; 2] {
        let here = self.wrist.pointers.here();
        [0, 1].map(|side| here[side] || self.carries(side))
    }
    pub fn carries(&self, side: usize) -> bool {
        self.grab.as_ref().is_some_and(|grab| grab.side == side)
    }
    pub fn is_locked(&self) -> bool {
        self.locked
    }
    /// Whether the panel is seen at this wrist now.
    pub fn wears(&self, side: usize) -> bool {
        self.wrist.panel.is_shown() && self.worn.is_some_and(|worn| worn.0 == side)
    }
    pub fn is_shown(&self) -> bool {
        self.wrist.panel.is_shown() || self.page.panel.is_shown()
    }
    /// Whether everything should follow the hands closely. Floating with nobody there, it rests.
    pub fn busy(&self) -> bool {
        self.is_shown() && !(self.floats && self.rests())
    }
    fn rests(&self) -> bool {
        let page = self.page.panel.is_shown();
        !page && self.grab.is_none() && !self.wrist.pointers.busy()
    }
    /// How far away a hand meets it.
    pub fn distance(&self, hand: &Hand) -> Option<f32> {
        self.wrist.panel.met(hand).map(|(_, far)| far)
    }
    /// Lets go of the wrist and stays where it is. Returns that place, if it is seen now.
    pub fn pop(&mut self, head: &Pose) -> Option<([i32; 3], [i32; 3])> {
        let seen = self.wrist.panel.is_shown();
        self.floats = seen;
        seen.then(|| head.place_ahead(&self.first, VrConfig::REACH))
    }
    /// One step. `hands` are those with nothing else to do.
    pub fn step(
        &mut self,
        vr: &OpenVr,
        controls: &Hands,
        hands: &[Option<Hand>; 2],
        head: &Pose,
        config: &VrConfig,
        now: f64,
    ) -> Result<Did> {
        let side = match config.wrist {
            Wrist::Left => Some(0),
            Wrist::Right => Some(1),
            Wrist::Float | Wrist::Off => None,
        };
        self.now = now;
        self.locked &= side.is_some();
        if config.wrist == Wrist::Float {
            self.float(vr, hands, head, config)?;
        } else {
            self.floats = false;
            self.wear(vr, hands, side, (head, config), now)?;
        }
        let worn = self.worn.map(|worn| worn.0);
        let mut pressed = self.wrist.read(vr, controls, hands, worn, now)?;
        let mut did = self.grip(vr, controls, hands, head);
        if self.grab.is_some() {
            // The hand that carries it presses nothing.
            pressed.clear();
        }
        // SteamVR shows and places the page. Its laser is always on there.
        if vr.is_visible(self.page.panel.overlay) != self.page.panel.is_shown() {
            self.page.panel.appeared(!self.page.panel.is_shown());
        }
        pressed.extend(self.page.read(vr, controls, &[None; 2], None, now)?);
        if self.busy() {
            self.seen = now;
        } else if !self.is_awake() {
            (self.more, self.edit) = (false, false);
        }
        for button in &pressed {
            self.more ^= *button == Button::More;
            if *button == Button::Lock {
                let hand = side.and_then(|side| Some((side, hands[side].as_ref()?)));
                let hand = hand.filter(|_| self.locked);
                did.posed = hand.map(|(side, hand)| pose_of(head, &hand.grip, side));
                self.locked = !self.locked;
            }
        }
        pressed.retain(|button| !matches!(button, Button::More | Button::Lock) && !button.slides());
        did.slid = self.wrist.buttons.take_slid();
        did.slid.extend(self.page.buttons.take_slid());
        did.pressed = pressed;
        Ok(did)
    }
    /// The grip button pulls the keyboard out of its button, and moves the panel anywhere else.
    fn grip(
        &mut self,
        vr: &OpenVr,
        controls: &Hands,
        hands: &[Option<Hand>; 2],
        head: &Pose,
    ) -> Did {
        let mut did = Did::default();
        for side in 0..2 {
            let hand = hands[side].as_ref();
            let (grips, here) =
                hand.map_or((false, false), |hand| self.wrist.pointers.grips(side, hand));
            let begins = !std::mem::replace(&mut self.gripped[side], grips) && grips;
            if let Some(hand) = hand.filter(|_| begins && here) {
                if self.wrist.buttons.is_over(side, Button::Keyboard) {
                    did.pulls = Some(side);
                } else {
                    self.grab = Some(Grab::new(side, hand, &self.first));
                    controls.feel(vr, side, true);
                }
            }
            if !grips && self.carries(side) {
                self.grab = None;
                did.moved = match self.worn {
                    Some((worn, hand)) => {
                        Some(place_of(wrist_of(&hand.grip), worn, head, &self.first))
                    }
                    None => Some(head.place_ahead(&self.first, VrConfig::REACH)),
                };
            }
        }
        did
    }
    fn is_awake(&self) -> bool {
        self.now - self.seen <= FORGET
    }
    /// Where the other hand that moves the panel has it now.
    fn carried(&mut self, hands: &[Option<Hand>; 2]) -> Option<Pose> {
        let grab = self.grab.as_mut()?;
        Some(grab.carry(hands[grab.side].as_ref()?))
    }
    /// Shows the panel in the air. It stays there while the head moves, and comes along when the user
    /// goes elsewhere.
    fn float(
        &mut self,
        vr: &OpenVr,
        hands: &[Option<Hand>; 2],
        head: &Pose,
        config: &VrConfig,
    ) -> Result<()> {
        self.worn = None;
        if let Some(carried) = self.carried(hands) {
            self.first = carried;
        } else if !self.floats || (self.first.at - head.at).length() > LEFT_BEHIND {
            self.first = head.ahead(config.float_place, config.float_turn);
        }
        self.floats = true;
        self.place(vr)?;
        self.wrist.panel.show(vr, true)
    }
    /// Shows the panel near a hand that is held as it should be, or however it is held while it is locked.
    fn wear(
        &mut self,
        vr: &OpenVr,
        hands: &[Option<Hand>; 2],
        side: Option<usize>,
        (head, config): (&Pose, &VrConfig),
        now: f64,
    ) -> Result<()> {
        if self.worn.map(|worn| worn.0) != side {
            self.hide(vr)?;
        }
        let Some((side, hand)) = side.and_then(|side| Some((side, hands[side]?))) else {
            self.looked = None;
            return self.hide(vr);
        };
        let carried = self.carried(hands);
        let moves = carried.is_some();
        let first = carried.unwrap_or_else(|| beside(wrist_of(&hand.grip), side, head, config));
        let shown = self.wrist.panel.is_shown();
        let watch = Watch::new(config, side, shown);
        self.turn = Some(turned_over(pose_of(head, &hand.grip, side).0));
        // Nor does it go away from under the other hand, which may just be changing when it does.
        let used = shown && self.wrist.pointers.here().contains(&true);
        let stays = moves || used || self.locked;
        if !stays && !watch.is_met(head, &hand.grip, first.at) {
            self.looked = None;
            return self.hide(vr);
        }
        self.worn = Some((side, hand));
        self.first = first;
        let wrist = wrist_of(&hand.grip);
        let rests = |(_, at): &(f64, V3)| shown || (wrist - *at).length() < STILL;
        let (since, _) = *self
            .looked
            .insert(self.looked.filter(rests).unwrap_or((now, wrist)));
        self.place(vr)?;
        if self.locked || now - since >= watch.hold as f64 {
            self.wrist.panel.show(vr, true)?;
        }
        Ok(())
    }
    /// On a wrist, SteamVR moves it with the hand between our steps.
    fn place(&mut self, vr: &OpenVr) -> Result<()> {
        let pose = whole(&self.first, self.wrist.buttons.layout.high);
        if let Some((_, hand)) = &self.worn {
            self.wrist.panel.pose = pose;
            let from_hand = hand.grip.of(&pose).matrix();
            vr.place_on(self.wrist.panel.overlay, hand.device, &from_hand)
        } else if self.floats {
            self.wrist.panel.place(vr, pose)
        } else {
            Ok(())
        }
    }
    fn hide(&mut self, vr: &OpenVr) -> Result<()> {
        self.grab = None;
        if self.wrist.panel.is_shown() {
            self.wrist.panel.show(vr, false)?;
            self.wrist.pointers.reset(vr, &self.wrist.panel)?;
            (0..4).for_each(|id| self.wrist.buttons.leave(id));
        }
        Ok(())
    }
    pub fn draw(&mut self, vr: &OpenVr, card: &Card, on: &On, colors: Palette) -> Result<()> {
        if on.talk.is_some() {
            self.seen = self.now;
        }
        self.edit |= on.edit && self.is_awake();
        let mut on = On {
            edit: self.edit,
            locked: self.locked,
            ..on.clone()
        };
        if self.locked {
            on.target = tr("vr.lock_help");
            on.turn = self.turn.unwrap_or(on.turn);
        }
        self.wrist.draw(vr, card, &on, self.more, colors)?;
        // It may be higher now.
        self.place(vr)?;
        self.page.draw(vr, card, &on, self.more, colors)
    }
}

/// The small picture in SteamVR's menu.
fn draw_sign(vr: &OpenVr, sign: u64) -> Result<()> {
    const SIZE: u32 = 128;
    let mut picture = Picture::new(SIZE, SIZE);
    let whole = crate::board::Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
    let colors = crate::draw::LIGHT;
    picture.surface(whole, &colors, colors.blue, Surface::Raised);
    let middle = (whole.w / 2.0, whole.h / 2.0);
    KEYBOARD.draw(&mut picture, middle, 64.0, ON_BLUE);
    vr.set_pixels(sign, &bytes(&picture.pixels), SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::tests::head;

    /// A left hand at the chest. `turns` is down, to the left, and leaning to the left.
    fn hand(turns: [f32; 3]) -> Pose {
        Pose {
            at: V3(-0.05, 1.25, -0.32),
            ..Pose::turned(turns)
        }
    }
    fn other_hand(pose: &Pose) -> Pose {
        let flip = |v: V3| V3(-v.0, v.1, v.2);
        Pose {
            x: flip(pose.x) * -1.0,
            y: flip(pose.y),
            z: flip(pose.z),
            at: flip(pose.at),
        }
    }

    /// A hand at the chest that looks to the eyes as `VrConfig::wrist_pose` says, with more `turns`.
    fn flat(head: &Pose, turns: [f32; 3]) -> Pose {
        let usual = VrConfig::default().wrist_pose;
        let turn = [0, 1, 2].map(|at| usual[at] as f32 + turns[at]);
        let at = V3(-0.05, 1.25, -0.32);
        let grip = Pose::facing_head(at, head).then(&Pose::turned(turn));
        Pose {
            at: at - grip.turn(V3(0.0, 0.0, WRIST)),
            ..grip
        }
    }
    fn meets(head: &Pose, grip: &Pose, side: usize, config: &VrConfig, shown: bool) -> bool {
        let first = beside(wrist_of(grip), side, head, config);
        Watch::new(config, side, shown).is_met(head, grip, first.at)
    }

    #[test]
    fn a_flat_hand_shows_it_and_the_hands_of_someone_who_plays_do_not() {
        let down = head(0.0, -0.75);
        let mut hands = vec![
            (flat(&down, [0.0; 3]), true),
            (flat(&down, [0.0, 0.0, 25.0]), true),
            (flat(&down, [0.0, 0.0, -25.0]), true),
            (flat(&down, [15.0, 15.0, 0.0]), true),
            (flat(&down, [0.0, 0.0, 40.0]), false),
            (flat(&down, [0.0, 45.0, 0.0]), false),
        ];
        // The thumb is up while playing, hands at rest are half turned over, and some point ahead.
        for turns in [
            [0.0, 0.0, 0.0],
            [20.0, -20.0, 0.0],
            [-20.0, 10.0, 20.0],
            [0.0, 0.0, -45.0],
            [0.0, -40.0, 0.0],
            [0.0, 0.0, -90.0],
            [0.0, -70.0, -20.0],
            [0.0, 0.0, 80.0],
            [20.0, -60.0, 90.0],
        ] {
            hands.push((hand(turns), false));
        }
        let config = VrConfig::default();
        for (left, comes) in hands {
            for (side, grip) in [(0, left), (1, other_hand(&left))] {
                let name = format!("{:?} on side {side}", look_of(&down, &left).turns());
                assert_eq!(meets(&down, &grip, side, &config, false), comes, "{name}");
                assert!(
                    !meets(&head(0.0, 0.3), &grip, side, &config, false),
                    "{name}, looking up"
                );
                // Easier only ever adds.
                let eases = [0, 25, 50, 75, 100].map(|wrist_ease| {
                    let config = VrConfig {
                        wrist_ease,
                        ..config.clone()
                    };
                    meets(&down, &grip, side, &config, false)
                });
                assert!(eases.is_sorted(), "{name}: {eases:?}");
                if comes {
                    let far = Pose {
                        at: grip.at + down.forward() * 0.3,
                        ..grip
                    };
                    assert!(
                        !meets(&down, &far, side, &config, false),
                        "{name}, far away"
                    );
                    assert!(
                        meets(&head(0.2, -0.5), &grip, side, &config, true),
                        "{name}, it stays"
                    );
                }
            }
        }
    }

    #[test]
    fn it_comes_with_the_hand_held_as_it_was_unlocked() {
        let down = head(0.2, -0.6);
        for turns in [
            [0.0, 0.0, 80.0],
            [-30.0, -60.0, 100.0],
            [10.0, -20.0, 170.0],
        ] {
            let left = hand(turns);
            for (side, grip) in [(0, left), (1, other_hand(&left))] {
                assert!(!meets(&down, &grip, side, &VrConfig::default(), false));
                let head = if side == 0 { down } else { other_hand(&down) };
                let (wrist_pose, wrist_reach) = pose_of(&head, &grip, side);
                let config = VrConfig {
                    wrist_pose,
                    wrist_reach,
                    wrist_ease: 0,
                    ..Default::default()
                };
                assert!(config.validate().is_ok());
                let watch = Watch::new(&config, side, false);
                assert!(
                    look_of(&head, &grip).apart(&watch.pose) < 2.0,
                    "{turns:?} on side {side}"
                );
            }
        }
        assert!(!is_common(VrConfig::default().wrist_pose));
        assert!(
            is_common(pose_of(&down, &hand([0.0; 3]), 0).0),
            "the thumb up"
        );
    }

    #[test]
    fn it_floats_above_the_wrist_turned_to_the_eyes() {
        let down = head(0.3, -0.75);
        for turns in [[0.0, -80.0, -60.0], [0.0, 0.0, 80.0]] {
            let wrist = wrist_of(&hand(turns));
            let first = beside(wrist, 0, &down, &VrConfig::default());
            assert!((first.at - wrist - down.y * 0.12).length() < 1e-4);
            assert!(
                first.x.dot(down.y).abs() < 1e-5 && first.y.dot(down.y) > 0.0,
                "it is straight"
            );
            assert!(first.z.dot((down.at - first.at).unit(V3::UP)) > 0.99);
        }
    }

    #[test]
    fn it_is_the_same_for_someone_who_lies_down() {
        let down = head(0.0, -0.75);
        let near = |a: V3, b: V3| (a - b).length() < 1e-4;
        for left in [flat(&down, [0.0; 3]), hand([0.0, 0.0, -45.0])] {
            for side in [0, 1] {
                let grip = if side == 0 { left } else { other_hand(&left) };
                let of = |head: &Pose, grip: &Pose| {
                    let first = beside(wrist_of(grip), side, head, &VrConfig::default());
                    let read = meets(head, grip, side, &VrConfig::default(), false);
                    (first, read)
                };
                let (first, read) = of(&down, &grip);
                // On the back, on each side, on the belly, and anything between.
                for person in [
                    [90.0, 0.0, 0.0],
                    [0.0, 40.0, 90.0],
                    [0.0, 0.0, -90.0],
                    [-90.0, 0.0, 0.0],
                    [60.0, -130.0, 35.0],
                ] {
                    let bed = Pose {
                        at: V3(0.4, -0.9, 0.2),
                        ..Pose::turned(person)
                    };
                    let (lying, seen) = of(&bed.then(&down), &bed.then(&grip));
                    let same = bed.then(&first);
                    assert_eq!(seen, read, "{person:?}");
                    assert!(
                        near(lying.at, same.at) && near(lying.x, same.x) && near(lying.y, same.y),
                        "{person:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn it_comes_back_where_it_was_put_and_on_the_other_wrist_mirrored() {
        let down = head(-0.2, -0.6);
        let config = VrConfig {
            wrist_place: [80, 35, -60],
            wrist_turn: [20, -15, 30],
            ..Default::default()
        };
        for side in [0, 1] {
            let wrist = V3(-0.1, 1.2, -0.3);
            let first = beside(wrist, side, &down, &config);
            let (place, turn) = place_of(wrist, side, &down, &first);
            assert_eq!((place, turn), (config.wrist_place, config.wrist_turn));
            let right = down.x.dot(first.at - wrist);
            assert!((right - if side == 0 { 0.08 } else { -0.08 }).abs() < 1e-4);
        }
    }

    #[test]
    fn the_first_row_stays_where_it_is_when_others_come() {
        let first = beside(V3::default(), 0, &head(0.0, -0.5), &VrConfig::default());
        for high in [FIRST, 500] {
            let up = (high - FIRST) as f32 / 2.0 * METERS / WIDE as f32;
            let top = whole(&first, high).out(V3(0.0, up, 0.0));
            assert!((top - first.at).length() < 1e-5);
        }
    }
}
