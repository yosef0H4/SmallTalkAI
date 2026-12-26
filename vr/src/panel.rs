//! A flat picture in the room that hands and lasers can press.
use crate::controls::{Controls, Middle, Pressed};
use crate::openvr::{flag, Device, Event, OpenVr, Overlay};
use crate::pose::{hit, Bend, Matrix, Pose, V3};
use crate::texture::{Card, Texture};
use crate::touch::{Finger, Touch};
use anyhow::Result;

/// Lasers from farther away are not meant for this.
const FARTHEST: f32 = 3.0;
/// SteamVR's own laser is only used while its menu is open, or where it does not tell the buttons:
/// it takes the controllers away from the game. It ends soon after leaving the panel.
const LINGER: f64 = 250.0;

pub struct Panel {
    pub overlay: Overlay,
    pub pose: Pose,
    size: (u32, u32),
    meters: f32,
    /// Radians from one side to the other.
    arc: f32,
    alpha: f32,
    shown: bool,
    texture: Texture,
}
impl Panel {
    pub fn new(
        vr: &OpenVr,
        card: &Card,
        overlay: Overlay,
        size: (u32, u32),
        order: u32,
    ) -> Result<Self> {
        vr.set_order(overlay, order)?;
        Ok(Self {
            overlay,
            pose: Pose::facing(V3(0.0, 0.0, 0.0), V3(0.0, 0.0, 1.0)),
            size,
            meters: 0.0,
            arc: 0.0,
            alpha: 1.0,
            shown: false,
            texture: Texture::new(card, size.0, size.1)?,
        })
    }
    pub fn is_shown(&self) -> bool {
        self.shown
    }
    pub fn show(&mut self, vr: &OpenVr, shown: bool) -> Result<()> {
        if self.shown != shown {
            vr.show(self.overlay, shown)?;
            self.shown = shown;
        }
        Ok(())
    }
    pub fn resize(&mut self, vr: &OpenVr, card: &Card, size: (u32, u32)) -> Result<()> {
        if self.size != size {
            self.texture = Texture::new(card, size.0, size.1)?;
            self.size = size;
            vr.scale_lasers(self.overlay, size.0, size.1)?;
        }
        Ok(())
    }
    /// SteamVR showed or hid it by itself.
    pub fn appeared(&mut self, shown: bool) {
        self.shown = shown;
    }
    pub fn set_width(&mut self, vr: &OpenVr, meters: f32) -> Result<()> {
        if self.meters != meters {
            vr.set_width(self.overlay, meters)?;
            self.meters = meters;
        }
        Ok(())
    }
    /// 0 percent is flat, and 100 is a quarter of a circle.
    pub fn set_bend(&mut self, vr: &OpenVr, percent: u32) -> Result<()> {
        let arc = std::f32::consts::FRAC_PI_2 * percent.min(100) as f32 / 100.0;
        if self.arc != arc {
            vr.set_curve(self.overlay, arc / std::f32::consts::TAU)?;
            self.arc = arc;
        }
        Ok(())
    }
    fn bend(&self) -> Bend {
        Bend(self.arc / self.meters.max(0.001))
    }
    /// `percent` of what is behind shows through.
    pub fn set_transparency(&mut self, vr: &OpenVr, percent: u32) -> Result<()> {
        let alpha = 1.0 - percent.min(90) as f32 / 100.0;
        if self.alpha != alpha {
            vr.set_alpha(self.overlay, alpha)?;
            self.alpha = alpha;
        }
        Ok(())
    }
    pub fn place(&mut self, vr: &OpenVr, pose: Pose) -> Result<()> {
        self.pose = pose;
        vr.place(self.overlay, &pose.matrix())
    }
    pub fn draw(
        &mut self,
        vr: &OpenVr,
        card: &Card,
        pixels: &[u32],
        rows: (u32, u32),
    ) -> Result<()> {
        self.texture.show(vr, card, self.overlay, pixels, rows)
    }
    /// The pixel that a hand touches or points at, and how far away it is.
    pub fn met(&self, hand: &Hand) -> Option<((f32, f32), f32)> {
        let tip = hand.tip;
        let half = self.half();
        let is_on = |x: f32, y: f32| x.abs() < half.0 && y.abs() < half.1;
        let near = self.bend().inside(self.pose.inside(tip.at));
        if !self.shown {
            None
        } else if is_on(near.0, near.1) && near.2.abs() < 0.05 {
            Some((self.pixel(near.0, near.1), 0.0))
        } else {
            let (x, y, far) = hit(&self.pose, self.bend(), tip.at, tip.forward())?;
            (is_on(x, y) && far < FARTHEST).then(|| (self.pixel(x, y), far))
        }
    }
    /// Half the width and half the height, in meters.
    fn half(&self) -> (f32, f32) {
        let half = self.meters / 2.0;
        (half, half * self.size.1 as f32 / self.size.0 as f32)
    }
    /// From meters right and up of the middle to pixels.
    fn pixel(&self, x: f32, y: f32) -> (f32, f32) {
        let scale = self.size.0 as f32 / self.meters;
        (
            self.size.0 as f32 / 2.0 + x * scale,
            self.size.1 as f32 / 2.0 - y * scale,
        )
    }
}

/// A controller and where it points from.
#[derive(Debug, Clone, Copy)]
pub struct Hand {
    pub device: Device,
    /// Where the controller itself is.
    pub grip: Pose,
    pub tip: Pose,
    pub pressed: Pressed,
}
/// Something is held by a hand, like this seen from where that points. It moves and turns with it.
pub struct Grab {
    pub side: usize,
    held: Pose,
}
impl Grab {
    pub fn new(side: usize, hand: &Hand, what: &Pose) -> Self {
        Self {
            side,
            held: hand.tip.of(what),
        }
    }
    /// Where it is now. The stick brings it nearer or farther.
    pub fn carry(&mut self, hand: &Hand) -> Pose {
        if hand.pressed.stick.abs() > 0.3 {
            self.farther(1.0 + hand.pressed.stick * 0.012);
        }
        hand.tip.then(&self.held)
    }
    pub fn farther(&mut self, by: f32) {
        let far = self.held.at.length().max(0.01);
        self.held.at = self.held.at * ((far * by).clamp(0.05, 2.5) / far);
    }
}
/// Finds the point of each controller, which stays the same while it is in use.
pub struct Hands {
    controls: Option<Controls>,
    tips: [Option<(Device, Matrix)>; 2],
}
impl Hands {
    pub fn new(vr: &OpenVr) -> Self {
        let controls = Controls::new(vr).inspect_err(|error| {
            tracing::warn!(%error, "the game stops while a key is pointed at");
        });
        Self {
            controls: controls.ok(),
            tips: Default::default(),
        }
    }
    /// Lets a hand feel something: a key passed, or one pressed.
    pub fn feel(&self, vr: &OpenVr, side: usize, strong: bool) {
        if let Some(controls) = &self.controls {
            controls.buzz(vr, side, strong);
        }
    }
    /// `aimed` are the hands that point at a key.
    pub fn read(
        &mut self,
        vr: &OpenVr,
        poses: &[crate::openvr::DevicePose],
        aimed: [bool; 2],
    ) -> [Option<Hand>; 2] {
        let devices = vr.hands();
        let mut pressed = [Pressed::default(); 2];
        if let Some(controls) = self.controls.as_mut().filter(|_| !vr.menu_is_open()) {
            pressed = controls.read(vr, aimed);
        }
        std::array::from_fn(|side| {
            let device = devices[side]?;
            let pose = &poses[device as usize];
            if !pose.valid || !pose.connected {
                return None;
            }
            if self.tips[side].is_none_or(|(known, _)| known != device) {
                // Not known until SteamVR has loaded the controller's model.
                self.tips[side] = vr.tip(device).map(|tip| (device, tip));
            }
            let grip = Pose::from(&pose.matrix);
            let tip = match &self.tips[side] {
                Some((_, tip)) => grip.then(&Pose::from(tip)),
                None => grip,
            };
            Some(Hand {
                device,
                grip,
                tip,
                pressed: pressed[side],
            })
        })
    }
}

/// What a pointer does on a panel. Pointers 0 and 1 are the lasers, 2 and 3 the hands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Do {
    Point(usize, (f32, f32)),
    Press(usize, (f32, f32)),
    Release(usize),
    Leave(usize),
    /// Lines across and down.
    Scroll(usize, f32, f32),
}

#[derive(Default)]
pub struct Pointers {
    fingers: [Finger; 2],
    touching: [bool; 2],
    pressed: [bool; 2],
    middle: Middle,
    /// Its trigger was up since this panel appeared, so a new press is meant for it.
    ready: [bool; 2],
    /// Where each of our own lasers ends.
    spots: [Option<Pose>; 2],
    /// On the panel in any way, also between the keys.
    here: [bool; 2],
    aimed: Option<f64>,
    interactive: bool,
}
impl Pointers {
    /// Whether a hand or a laser is here, so everything should follow it closely.
    pub fn busy(&self) -> bool {
        self.interactive || self.touching != [false; 2] || self.aims() != [false; 2]
    }
    pub fn spots(&self) -> [Option<Pose>; 2] {
        self.spots
    }
    /// The hands that point at a key.
    pub fn aims(&self) -> [bool; 2] {
        self.spots.map(|spot| spot.is_some())
    }
    /// The hands that point at the panel or touch it.
    pub fn here(&self) -> [bool; 2] {
        self.here
    }
    /// Whether a hand holds a key down, by laser or by touch.
    pub fn presses(&self, side: usize) -> bool {
        self.pressed[side] || self.touching[side]
    }
    /// Whether a hand grips now, and whether it touches the panel or points at it.
    pub fn grips(&self, side: usize, hand: &Hand) -> (bool, bool) {
        let grips = hand.pressed.grip == Some(true) || self.middle.has(hand.device);
        (grips, self.here[side])
    }
    /// Everything since the last time. `own` is the arm that wears the panel. Lasers go through
    /// where it is not `solid`.
    pub fn read(
        &mut self,
        vr: &OpenVr,
        panel: &Panel,
        hands: &[Option<Hand>; 2],
        own: Option<usize>,
        solid: impl Fn((f32, f32)) -> bool,
        now: f64,
    ) -> Result<Vec<Do>> {
        let mut out = Vec::new();
        let mut aimed = false;
        for side in 0..2 {
            let hand = hands[side].filter(|_| panel.shown && own != Some(side));
            self.touch(side, hand.as_ref(), panel, &mut out);
            let points = |hand: &Hand| {
                let (half_x, half_y) = panel.half();
                let way = hit(&panel.pose, panel.bend(), hand.tip.at, hand.tip.forward())?;
                let inside = way.0.abs() < half_x && way.1.abs() < half_y && way.2 < FARTHEST;
                Some(((way.0, way.1), inside))
            };
            let ray = hand.as_ref().and_then(points);
            let point = ray.filter(|(_, inside)| *inside).map(|(at, _)| at);
            self.here[side] = self.touching[side] || point.is_some();
            let keys = point.is_some_and(|(x, y)| solid(panel.pixel(x, y)));
            let trigger = hand.and_then(|hand| hand.pressed.trigger);
            if self.touching[side] || trigger.is_none() {
                self.drop_laser(side, &mut out);
                aimed |= !self.touching[side] && keys;
            } else if let Some(down) = trigger {
                let at = ray.map(|(at, _)| at);
                self.own_laser(
                    side,
                    at.filter(|_| keys || self.pressed[side]),
                    down,
                    panel,
                    &mut out,
                );
            }
        }
        let held = (0..2).any(|side| self.pressed[side] && self.spots[side].is_none());
        if aimed || held {
            self.aimed = Some(now);
        }
        let interactive = panel.shown && self.aimed.is_some_and(|at| now - at < LINGER);
        if self.interactive != interactive {
            vr.set_flag(panel.overlay, flag::INTERACTIVE, interactive)?;
            self.interactive = interactive;
        }
        while let Some(event) = vr.overlay_event(panel.overlay) {
            self.laser(event, hands, panel, &mut out);
        }
        Ok(out)
    }
    /// `at` is where the laser meets a key, or goes on after a press.
    fn own_laser(
        &mut self,
        side: usize,
        at: Option<(f32, f32)>,
        down: bool,
        panel: &Panel,
        out: &mut Vec<Do>,
    ) {
        if let Some((x, y)) = at {
            let pixel = panel.pixel(x, y);
            out.push(Do::Point(side, pixel));
            if down && self.ready[side] {
                self.pressed[side] = true;
                out.push(Do::Press(side, pixel));
            }
            self.spots[side] = Some(panel.pose.then(&panel.bend().out(x, y)));
        }
        if !down && std::mem::take(&mut self.pressed[side]) {
            out.push(Do::Release(side));
        }
        if at.is_none() {
            self.drop_laser(side, out);
        }
        self.ready[side] = !down;
    }
    fn drop_laser(&mut self, side: usize, out: &mut Vec<Do>) {
        if self.spots[side].take().is_some() {
            if std::mem::take(&mut self.pressed[side]) {
                out.push(Do::Release(side));
            }
            out.push(Do::Leave(side));
        }
        self.ready[side] = false;
    }
    fn touch(&mut self, side: usize, hand: Option<&Hand>, panel: &Panel, out: &mut Vec<Do>) {
        let far = V3(9.0, 0.0, 0.0);
        let at = hand.map_or(far, |hand| {
            panel.bend().inside(panel.pose.inside(hand.tip.at))
        });
        let pixel = panel.pixel(at.0, at.1);
        let id = side + 2;
        let touch = self.fingers[side].step(at, panel.half());
        match touch {
            Touch::Over | Touch::On => out.push(Do::Point(id, pixel)),
            Touch::Press => out.push(Do::Press(id, pixel)),
            Touch::Release => out.push(Do::Release(id)),
            Touch::Away if self.touching[side] => out.push(Do::Leave(id)),
            Touch::Away => {}
        }
        let touching = touch != Touch::Away;
        if touching && !self.touching[side] {
            // This hand stops being a laser.
            if std::mem::take(&mut self.pressed[side]) {
                out.push(Do::Release(side));
            }
            out.push(Do::Leave(side));
        }
        self.touching[side] = touching;
    }
    fn laser(&mut self, event: Event, hands: &[Option<Hand>; 2], panel: &Panel, out: &mut Vec<Do>) {
        let high = panel.size.1 as f32;
        let side = |device: Device| {
            let of = |hand: &Option<Hand>| hand.is_some_and(|hand| hand.device == device);
            // SteamVR's own mouse, or a controller that nobody holds.
            hands.iter().position(of).unwrap_or(1)
        };
        match event {
            Event::Middle(device, down) => self.middle.set(device, down),
            Event::Move(device, x, y) if !self.touching[side(device)] => {
                out.push(Do::Point(side(device), (x, high - y)));
            }
            Event::Press(device, x, y) if !self.touching[side(device)] => {
                self.pressed[side(device)] = true;
                out.push(Do::Press(side(device), (x, high - y)));
            }
            Event::Release(device) => {
                if std::mem::take(&mut self.pressed[side(device)]) {
                    out.push(Do::Release(side(device)));
                }
            }
            Event::Leave(device) if !self.pressed[side(device)] => {
                out.push(Do::Leave(side(device)));
            }
            Event::Scroll(device, x, y, smooth) => {
                let step = if smooth { 0.6 } else { 1.0 };
                out.push(Do::Scroll(side(device), x * step, -y * step));
            }
            _ => {}
        }
    }
    /// The panel was closed: forgets everything about hands on it.
    pub fn reset(&mut self, vr: &OpenVr, panel: &Panel) -> Result<()> {
        if self.interactive {
            vr.set_flag(panel.overlay, flag::INTERACTIVE, false)?;
        }
        *self = Self::default();
        while vr.overlay_event(panel.overlay).is_some() {}
        Ok(())
    }
}

/// How the hand that points feels something.
pub fn feel(
    vr: &OpenVr,
    panel: &Panel,
    controls: &Hands,
    pointers: &Pointers,
    id: usize,
    strong: bool,
) {
    if pointers.interactive && id < 2 && pointers.spots[id].is_none() {
        let (seconds, strength) = if strong { (0.012, 0.7) } else { (0.004, 0.18) };
        vr.pulse_laser(panel.overlay, seconds, strength);
    } else {
        controls.feel(vr, id % 2, strong);
    }
}
