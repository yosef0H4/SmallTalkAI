//! Pressing a panel with the hand: the tip of the controller goes through it like a finger.
use crate::pose::V3;

/// Near enough that this hand touches rather than points.
const NEAR: f32 = 0.10;
/// How far through the panel a hand still counts.
const THROUGH: f32 = 0.12;
/// Out again by this much. More than the hand shakes.
const OUT: f32 = 0.006;
/// Pulled back by this much from the deepest point, a tap ends early, before the hand is out.
const BACK: f32 = 0.014;
/// A tap stays about in its place. A swipe may change its depth freely.
const STILL: f32 = 0.018;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
    Away,
    /// Over the panel, not on it.
    Over,
    Press,
    On,
    Release,
}
#[derive(Debug, Default)]
pub struct Finger {
    /// It has been in front, so it did not come from behind or from the side.
    ready: bool,
    down: Option<(f32, V3)>,
}
impl Finger {
    /// `at` is the tip seen from the panel: meters right, up and in front. `half` is half its size.
    pub fn step(&mut self, at: V3, half: (f32, f32)) -> Touch {
        let rim = if self.down.is_some() { 0.04 } else { 0.0 };
        let inside = at.0.abs() < half.0 + rim && at.1.abs() < half.1 + rim;
        if !inside || at.2 > NEAR || at.2 < -THROUGH {
            self.ready = false;
            return match self.down.take() {
                Some(_) => Touch::Release,
                None => Touch::Away,
            };
        }
        if let Some((deepest, from)) = &mut self.down {
            *deepest = deepest.min(at.2);
            let still = (at.0 - from.0).hypot(at.1 - from.1) < STILL;
            if at.2 > OUT || (still && at.2 > *deepest + BACK) {
                self.down = None;
                self.ready = at.2 > OUT;
                return Touch::Release;
            }
            return Touch::On;
        }
        if at.2 > OUT {
            self.ready = true;
        } else if at.2 <= 0.0 && self.ready {
            self.ready = false;
            self.down = Some((at.2, at));
            return Touch::Press;
        }
        Touch::Over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(path: &[(f32, f32)]) -> Vec<Touch> {
        let mut finger = Finger::default();
        path.iter()
            .map(|&(x, z)| finger.step(V3(x, 0.0, z), (0.28, 0.2)))
            .collect()
    }
    fn count(steps: &[Touch], what: Touch) -> usize {
        steps.iter().filter(|step| **step == what).count()
    }

    #[test]
    fn one_tap_is_one_press_however_deep_it_goes_and_however_the_hand_shakes() {
        for deep in [0.001_f32, 0.01, 0.05, 0.1] {
            let steps: Vec<(f32, f32)> = (0..200)
                .map(|i| {
                    let way = (i as f32 / 199.0 * std::f32::consts::PI).sin();
                    let shake = 0.0015 * (i as f32 * 1.9).sin();
                    (0.1, 0.05 - way * (0.05 + deep + 0.002) + shake)
                })
                .collect();
            let steps = run(&steps);
            assert_eq!(count(&steps, Touch::Press), 1, "{deep}");
            assert_eq!(count(&steps, Touch::Release), 1, "{deep}");
        }
    }
    #[test]
    fn a_deep_tap_ends_before_the_hand_is_out_but_a_swipe_goes_on() {
        let steps = run(&[(0.0, 0.02), (0.0, -0.04), (0.0, -0.02), (0.0, -0.01)]);
        assert_eq!(steps[2], Touch::Release);
        assert_eq!(steps[3], Touch::Over);
        let steps = run(&[(0.0, 0.02), (0.0, -0.04), (0.05, -0.02), (0.1, -0.03)]);
        assert_eq!(steps[1..], [Touch::Press, Touch::On, Touch::On]);
    }
    #[test]
    fn coming_from_behind_or_from_the_side_presses_nothing() {
        assert_eq!(
            count(
                &run(&[(0.0, -0.2), (0.0, -0.05), (0.0, 0.05)]),
                Touch::Press
            ),
            0
        );
        assert_eq!(count(&run(&[(0.4, -0.01), (0.2, -0.01)]), Touch::Press), 0);
        // Leaving at the side lets go.
        let steps = run(&[(0.2, 0.02), (0.2, -0.01), (0.5, -0.01)]);
        assert_eq!(steps[2], Touch::Release);
    }
}
