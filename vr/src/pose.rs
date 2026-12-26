//! Places and directions in the room, in meters. Up is +Y, and things look toward their -Z.

/// Three rows of four, as SteamVR has them.
pub type Matrix = [[f32; 4]; 3];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct V3(pub f32, pub f32, pub f32);
impl std::ops::Add for V3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}
impl std::ops::Sub for V3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}
impl std::ops::Mul<f32> for V3 {
    type Output = Self;
    fn mul(self, by: f32) -> Self {
        Self(self.0 * by, self.1 * by, self.2 * by)
    }
}
impl V3 {
    pub const UP: Self = Self(0.0, 1.0, 0.0);
    pub fn dot(self, o: Self) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    pub fn cross(self, o: Self) -> Self {
        Self(
            self.1 * o.2 - self.2 * o.1,
            self.2 * o.0 - self.0 * o.2,
            self.0 * o.1 - self.1 * o.0,
        )
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    /// The same direction, one meter long; `or` when there is no direction.
    pub fn unit(self, or: Self) -> Self {
        let length = self.length();
        if length < 1e-5 {
            or
        } else {
            self * (1.0 / length)
        }
    }
}

/// A place and the directions of its three axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: V3,
    pub y: V3,
    pub z: V3,
    pub at: V3,
}
impl From<&Matrix> for Pose {
    fn from(m: &Matrix) -> Self {
        let column = |c: usize| V3(m[0][c], m[1][c], m[2][c]);
        Self {
            x: column(0),
            y: column(1),
            z: column(2),
            at: column(3),
        }
    }
}
impl Pose {
    pub fn matrix(&self) -> Matrix {
        let Self { x, y, z, at } = *self;
        [
            [x.0, y.0, z.0, at.0],
            [x.1, y.1, z.1, at.1],
            [x.2, y.2, z.2, at.2],
        ]
    }
    pub fn turn(&self, v: V3) -> V3 {
        self.x * v.0 + self.y * v.1 + self.z * v.2
    }
    /// From this place's own coordinates to the room's.
    pub fn out(&self, v: V3) -> V3 {
        self.at + self.turn(v)
    }
    /// From the room's coordinates to this place's own.
    pub fn inside(&self, v: V3) -> V3 {
        let v = v - self.at;
        V3(v.dot(self.x), v.dot(self.y), v.dot(self.z))
    }
    pub fn then(&self, inner: &Self) -> Self {
        Self {
            x: self.turn(inner.x),
            y: self.turn(inner.y),
            z: self.turn(inner.z),
            at: self.out(inner.at),
        }
    }
    /// The other place, seen from this one: `self.then(&self.of(other))` is `other`.
    pub fn of(&self, other: &Self) -> Self {
        let back = |v: V3| V3(v.dot(self.x), v.dot(self.y), v.dot(self.z));
        Self {
            x: back(other.x),
            y: back(other.y),
            z: back(other.z),
            at: self.inside(other.at),
        }
    }
    /// Turned on its spot by degrees: up, to the left, and leaning to the left.
    pub fn turned([up, left, lean]: [f32; 3]) -> Self {
        let around = |degrees: f32| degrees.to_radians().sin_cos();
        let ((sp, cp), (sy, cy), (sr, cr)) = (around(-up), around(left), around(lean));
        Self {
            x: V3(cy * cr + sy * sp * sr, cp * sr, cy * sp * sr - sy * cr),
            y: V3(sy * sp * cr - cy * sr, cp * cr, sy * sr + cy * sp * cr),
            z: V3(sy * cp, -sp, cy * cp),
            at: V3::default(),
        }
    }
    /// The degrees between two ways to be turned.
    pub fn apart(&self, other: &Self) -> f32 {
        let same = self.x.dot(other.x) + self.y.dot(other.y) + self.z.dot(other.z);
        ((same - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees()
    }
    /// The degrees of `turned`.
    pub fn turns(&self) -> [f32; 3] {
        let up = self.z.1.clamp(-1.0, 1.0).asin();
        let left = self.z.0.atan2(self.z.2);
        let lean = self.x.1.atan2(self.y.1);
        [up, left, lean].map(f32::to_degrees)
    }
    /// A panel turned to the eyes of this head: centimeters right, up and forward, and degrees that it
    /// is turned away from the eyes.
    pub fn ahead(&self, place: [i32; 3], turn: [i32; 3]) -> Self {
        let [right, up, forward] = place.map(|cm| cm as f32 / 100.0);
        let at = self.level().out(V3(right, up, -forward));
        Self::facing(at, self.at).then(&Self::turned(turn.map(|by| by as f32)))
    }
    /// The other way: what to save after a panel was moved. No number is larger than `most`.
    pub fn place_ahead(&self, panel: &Self, most: i32) -> ([i32; 3], [i32; 3]) {
        let at = self.level().inside(panel.at);
        let place = [at.0, at.1, -at.2].map(|m| ((m * 100.0).round() as i32).clamp(-most, most));
        let turn = Self::facing(panel.at, self.at).of(panel).turns();
        (place, turn.map(|by| by.round() as i32))
    }
    pub fn forward(&self) -> V3 {
        self.z * -1.0
    }
    /// A panel at a place, turned to `eyes` and never tilted sideways.
    pub fn facing(at: V3, eyes: V3) -> Self {
        Self::facing_with(at, eyes, V3::UP)
    }
    /// A panel at a place, turned to this head and straight for its eyes, also for someone who lies down.
    pub fn facing_head(at: V3, head: &Self) -> Self {
        Self::facing_with(at, head.at, head.y)
    }
    fn facing_with(at: V3, eyes: V3, up: V3) -> Self {
        let z = (eyes - at).unit(V3(0.0, 0.0, 1.0));
        let x = up.cross(z).unit(V3(1.0, 0.0, 0.0));
        Self {
            x,
            y: z.cross(x),
            z,
            at,
        }
    }
    /// The head, upright and looking level, so a nod does not move what is placed from it.
    pub fn level(&self) -> Self {
        // Looking straight down, the top of the head points where the face pointed.
        let forward = self.forward();
        let flat = V3(forward.0, 0.0, forward.2);
        let flat = if flat.length() < 0.2 {
            let top = self.y * if forward.1 < 0.0 { 1.0 } else { -1.0 };
            V3(top.0, 0.0, top.2)
        } else {
            flat
        };
        let z = flat.unit(V3(0.0, 0.0, -1.0)) * -1.0;
        Self {
            x: V3::UP.cross(z),
            y: V3::UP,
            z,
            at: self.at,
        }
    }
}

/// How a panel is bent: a part of an upright cylinder around the viewer, as one divided by its
/// radius in meters. 0 is flat. Places on it are measured along the bent surface.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bend(pub f32);
impl Bend {
    /// A place on the surface with its own directions, seen from the middle of the panel.
    pub fn out(self, x: f32, y: f32) -> Pose {
        let (sin, cos) = (x * self.0).sin_cos();
        let at = if self.0 == 0.0 {
            V3(x, y, 0.0)
        } else {
            V3(sin / self.0, y, (1.0 - cos) / self.0)
        };
        Pose {
            x: V3(cos, 0.0, sin),
            y: V3::UP,
            z: V3(-sin, 0.0, cos),
            at,
        }
    }
    /// The other way: meters right and up along the surface, and in front of it.
    pub fn inside(self, v: V3) -> V3 {
        if self.0 == 0.0 {
            return v;
        }
        let radius = 1.0 / self.0;
        let back = radius - v.2;
        V3(v.0.atan2(back) * radius, v.1, radius - v.0.hypot(back))
    }
    /// How far a ray goes until it meets the surface from the front.
    fn far(self, from: V3, way: V3) -> Option<f32> {
        // The surface is where x² + z² - 2·z·radius = 0.
        let a = way.0 * way.0 + way.2 * way.2;
        let b = from.0 * way.0 + from.2 * way.2 - if self.0 == 0.0 { 0.0 } else { way.2 / self.0 };
        let far = if self.0 == 0.0 {
            -from.2 / way.2
        } else {
            let c = from.0 * from.0 + from.2 * from.2 - 2.0 * from.2 / self.0;
            // The far wall, as the near one shows its back.
            (-b + (b * b - a * c).max(0.0).sqrt()) / a.max(1e-9)
        };
        (far.is_finite() && far >= 0.0).then_some(far)
    }
}

/// Where a ray meets a panel: meters right and up from its middle along its surface, and how far
/// away. Rays from behind go through.
pub fn hit(panel: &Pose, bend: Bend, from: V3, way: V3) -> Option<(f32, f32, f32)> {
    let start = panel.inside(from);
    let way = V3(way.dot(panel.x), way.dot(panel.y), way.dot(panel.z));
    let far = bend.far(start, way)?;
    let at = start + way * far;
    let flat = bend.inside(at);
    let seen = way.dot(bend.out(flat.0, flat.1).z) < -0.05;
    // A ray that misses the cylinder meets nothing, and no panel goes around behind the viewer.
    let ahead = (flat.0 * bend.0).abs() < std::f32::consts::FRAC_PI_2;
    (seen && ahead && flat.2.abs() < 1e-3).then_some((flat.0, flat.1, far))
}

/// Subtitles that stay still while they are easy to read, and come along when the head turns away.
#[derive(Debug, Default)]
pub struct Follow {
    at: Option<V3>,
    moving: bool,
}
impl Follow {
    /// The new place, turned to the eyes. `above` is radians over the middle of the view.
    pub fn step(&mut self, head: &Pose, far: f32, above: f32, seconds: f32) -> (Pose, bool) {
        let forward = head.forward();
        let level = head.level();
        // The view may tilt, but captions over the head or under the feet help nobody.
        let pitch = (forward.1.clamp(-1.0, 1.0).asin() + above).clamp(-1.2, 1.0);
        let wanted = head.at + (level.forward() * pitch.cos() + V3::UP * pitch.sin()) * far;
        let at = self.at.unwrap_or(wanted);
        let away = (wanted - at).length() / far;
        // About 9 degrees of freedom.
        self.moving = away > if self.moving { 0.012 } else { 0.16 };
        let at = if away > 1.2 {
            // Turned around or moved: appear there rather than fly through the room.
            wanted
        } else if self.moving {
            at + (wanted - at) * (1.0 - (-seconds * 6.0).exp())
        } else {
            at
        };
        let moved = self.at != Some(at);
        self.at = Some(at);
        (Pose::facing(at, head.at), moved)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A head at 1.6 m that looks by these radians to the left and up.
    pub fn head(left: f32, up: f32) -> Pose {
        let forward = V3(-left.sin() * up.cos(), up.sin(), -left.cos() * up.cos());
        let mut pose = Pose::facing(V3(0.0, 1.6, 0.0), V3(0.0, 1.6, 0.0) - forward);
        pose.at = V3(0.0, 1.6, 0.0);
        pose
    }
    fn near(a: V3, b: V3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn a_panel_faces_the_eyes_and_a_ray_finds_the_place_on_it() {
        let eyes = V3(0.3, 1.6, 0.2);
        let panel = Pose::facing(V3(0.0, 1.2, -0.4), eyes);
        assert!(near(panel.z, (eyes - panel.at).unit(V3::UP)));
        assert!(panel.x.1.abs() < 1e-6, "it is tilted");
        assert!(panel.y.1 > 0.0, "it is upside down");
        let place = panel.out(V3(0.1, -0.05, 0.0));
        let from = V3(0.2, 1.1, 0.3);
        let (x, y, far) = hit(&panel, Bend(0.0), from, (place - from).unit(V3::UP)).unwrap();
        assert!((x - 0.1).abs() < 1e-4 && (y + 0.05).abs() < 1e-4);
        assert!((far - (place - from).length()).abs() < 1e-4);
        // From behind, and away from it.
        assert!(hit(&panel, Bend(0.0), panel.out(V3(0.0, 0.0, -0.3)), panel.z).is_none());
        assert!(hit(&panel, Bend(0.0), from, (from - place).unit(V3::UP)).is_none());
        let back = Pose::from(&panel.matrix());
        assert!(near(back.inside(place), V3(0.1, -0.05, 0.0)));
    }

    #[test]
    fn a_ray_and_a_hand_find_the_same_place_on_a_bent_panel() {
        let panel = Pose::facing(V3(0.1, 1.2, -0.7), V3(0.3, 1.6, 0.2));
        let from = V3(0.2, 1.1, 0.1);
        for bend in [0.0, 0.5, 1.0, 1.9].map(Bend) {
            for (x, y) in [(0.0, 0.0), (0.38, 0.1), (-0.39, -0.15)] {
                let place = bend.out(x, y);
                assert!(near(place.x.cross(place.y), place.z));
                let room = panel.out(place.at);
                let way = (room - from).unit(V3::UP);
                let (right, up, far) = hit(&panel, bend, from, way).unwrap();
                assert!(
                    (right - x).abs() < 1e-3 && (up - y).abs() < 1e-3,
                    "{bend:?}"
                );
                assert!((far - (room - from).length()).abs() < 1e-3);
                // Three centimeters in front of it.
                let before = place.at + place.z * 0.03;
                assert!(near(bend.inside(before), V3(x, y, 0.03)), "{bend:?}");
                // From behind.
                let behind = panel.out(place.at - place.z * 0.2);
                assert!(hit(&panel, bend, behind, panel.turn(place.z)).is_none());
            }
        }
        // The sides come towards the eyes.
        assert!(Bend(1.0).out(0.4, 0.0).at.2 > 0.05);
        assert!(hit(&panel, Bend(1.0), from, V3(0.0, 0.0, 1.0)).is_none());
    }

    #[test]
    fn what_a_hand_holds_turns_with_it_in_every_direction() {
        for turn in [[0.0; 3], [30.0, -50.0, 20.0], [-70.0, 160.0, -95.0]] {
            let pose = Pose::turned(turn);
            assert!(near(pose.x.cross(pose.y), pose.z), "{turn:?} is no turn");
            for (a, b) in turn.iter().zip(pose.turns()) {
                assert!((a - b).abs() < 0.01, "{turn:?} {:?}", pose.turns());
            }
        }
        assert!(Pose::turned([20.0, 0.0, 0.0]).z.1 > 0.0, "it looks up");
        let hand = Pose {
            at: V3(0.2, 1.0, -0.1),
            ..Pose::turned([10.0, 25.0, -40.0])
        };
        let panel = Pose::facing(V3(0.0, 1.2, -0.5), V3(0.0, 1.6, 0.0));
        let held = hand.of(&panel);
        let same = hand.then(&held);
        assert!(near(same.at, panel.at) && near(same.x, panel.x) && near(same.z, panel.z));
        // The hand rolls by a quarter, and so does the panel.
        let rolled = hand.then(&Pose::turned([0.0, 0.0, 90.0])).then(&held);
        assert!(rolled.y.dot(panel.y) < 0.3);
    }

    #[test]
    fn a_panel_comes_back_where_it_was_put() {
        let (place, turn) = ([-28, -14, 45], [10, -25, 5]);
        let head = head(0.4, -0.3);
        assert_eq!(
            head.place_ahead(&head.ahead(place, turn), 300),
            (place, turn)
        );
    }

    #[test]
    fn looking_at_the_floor_does_not_turn_the_keyboard_around() {
        for up in [-1.55, -1.2, 0.0, 1.2, 1.55] {
            let level = head(0.5, up).level();
            assert!(near(level.forward(), head(0.5, 0.0).forward()), "{up}");
        }
    }

    #[test]
    fn subtitles_rest_for_small_movements_and_follow_large_ones() {
        let mut follow = Follow::default();
        let (first, _) = follow.step(&head(0.0, 0.0), 1.5, -0.24, 0.01);
        assert!(first.at.1 < 1.6 && first.at.2 < -1.4);
        let (same, moved) = follow.step(&head(0.08, 0.05), 1.5, -0.24, 0.01);
        assert!(!moved && near(same.at, first.at));
        for _ in 0..300 {
            follow.step(&head(0.6, 0.0), 1.5, -0.24, 0.011);
        }
        let (there, moved) = follow.step(&head(0.6, 0.0), 1.5, -0.24, 0.011);
        assert!(!moved, "it never comes to rest");
        let wanted = head(0.6, 0.0).at + head(0.6, -0.24).forward() * 1.5;
        assert!((there.at - wanted).length() < 0.03);
        // Never over the head.
        let (up, _) = Follow::default().step(&head(0.0, 1.5), 1.5, -0.24, 0.01);
        assert!(up.at.2 < -0.5);
    }
}
