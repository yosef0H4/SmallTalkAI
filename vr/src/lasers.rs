//! The line from each hand to what it points at. SteamVR has one too, but takes the whole
//! controller away from the game for it.
use crate::openvr::{OpenVr, Overlay};
use crate::panel::Hand;
use crate::pose::{Pose, V3};
use crate::texture::bytes;
use anyhow::Result;
use smalltalkai::common::colors::DARK;

/// Meters.
const THICK: f32 = 0.0025;
const DOT: f32 = 0.011;
const SIDE: u32 = 32;

/// Where a hand points: the place, and the panel's own directions there.
pub type Spot = Pose;

pub struct Lasers {
    lines: [Overlay; 2],
    dots: [Overlay; 2],
    shown: [bool; 2],
}
/// A round dot with a dark rim, seen on every colour.
fn dot() -> Vec<u32> {
    let middle = (SIDE as f32 - 1.0) / 2.0;
    let pixel = |at: u32| {
        let (x, y) = ((at % SIDE) as f32 - middle, (at / SIDE) as f32 - middle);
        let far = x.hypot(y) / (SIDE as f32 / 2.0);
        let alpha = ((1.0 - far) * 16.0).clamp(0.0, 1.0) * 255.0;
        let color = if far > 0.68 { DARK.dk } else { DARK.thumb };
        (alpha as u32) << 24 | (color & 0xff_ffff)
    };
    (0..SIDE * SIDE).map(pixel).collect()
}
/// The line lies between two places and shows its flat side to the eyes.
fn between(from: V3, to: V3, eyes: V3) -> (Pose, f32) {
    let long = (to - from).length();
    let y = (to - from).unit(V3::UP);
    let at = from + (to - from) * 0.5;
    let x = y.cross(eyes - at).unit(V3(1.0, 0.0, 0.0));
    let z = x.cross(y);
    (Pose { x, y, z, at }, long)
}

impl Lasers {
    pub fn new(vr: &OpenVr) -> Result<Self> {
        let make = |name: &str, meters: f32, pixels: &[u32], side: u32, alpha: f32| {
            let overlay = vr.create(&format!("smalltalkai.{name}"), "SmallTalkAI")?;
            vr.set_order(overlay, 40)?;
            vr.set_width(overlay, meters)?;
            vr.set_alpha(overlay, alpha)?;
            vr.set_pixels(overlay, &bytes(pixels), side, side)?;
            anyhow::Ok(overlay)
        };
        let line = [DARK.thumb | 0xff00_0000; 16];
        let line = |name| make(name, THICK, &line, 4, 0.55);
        let dot = |name| make(name, DOT, &dot(), SIDE, 1.0);
        Ok(Self {
            lines: [line("laser.left")?, line("laser.right")?],
            dots: [dot("dot.left")?, dot("dot.right")?],
            shown: [false; 2],
        })
    }
    pub fn draw(
        &mut self,
        vr: &OpenVr,
        hands: &[Option<Hand>; 2],
        spots: [Option<Spot>; 2],
        eyes: V3,
    ) -> Result<()> {
        for side in 0..2 {
            let both = hands[side].as_ref().zip(spots[side]);
            if let Some((hand, spot)) = both {
                let (line, long) = between(hand.tip.at, spot.at, eyes);
                vr.set_aspect(self.lines[side], THICK / long.max(0.001))?;
                vr.place(self.lines[side], &line.matrix())?;
                // In front of the keys, or they would shine through each other.
                let front = Pose {
                    at: spot.at + spot.z * 0.002,
                    ..spot
                };
                vr.place(self.dots[side], &front.matrix())?;
            }
            if self.shown[side] != both.is_some() {
                self.shown[side] = both.is_some();
                vr.show(self.lines[side], both.is_some())?;
                vr.show(self.dots[side], both.is_some())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_goes_from_the_hand_to_the_key_and_can_be_seen() {
        let (from, to, eyes) = (V3(0.2, 1.0, 0.0), V3(0.0, 1.2, -0.6), V3(0.0, 1.6, 0.1));
        let (line, long) = between(from, to, eyes);
        assert!((line.out(V3(0.0, long / 2.0, 0.0)) - to).length() < 1e-4);
        assert!((line.out(V3(0.0, -long / 2.0, 0.0)) - from).length() < 1e-4);
        assert!(line.z.dot(eyes - line.at) > 0.0, "it shows its back");
        assert!((line.x.cross(line.y) - line.z).length() < 1e-4);
    }
}
