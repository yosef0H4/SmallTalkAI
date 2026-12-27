//! Makes speech faster or slower without changing how high it sounds, for engines that cannot
//! do it themselves. Short overlapping pieces are moved closer together or further apart, each
//! where it continues the one before it best (known as WSOLA).

pub struct Stretch {
    speed: f64,
    /// Half a piece: what is written for each one.
    step: usize,
    /// How far a piece may move to fit.
    reach: usize,
    window: Vec<f32>,
    input: Vec<f32>,
    /// Samples that were already dropped from the start of `input`.
    dropped: usize,
    pieces: usize,
    /// Where the piece before would go on, in the whole input.
    next: usize,
    /// The fading half of the piece before.
    tail: Vec<f32>,
    taken: usize,
}

impl Stretch {
    pub fn new(speed: f32, rate: u32) -> Self {
        // 20 ms, longer than one swing of a deep voice.
        let step = rate as usize / 50;
        let window = (0..step * 2)
            .map(|at| {
                let turn = std::f32::consts::PI * (at as f32 + 0.5) / step as f32;
                0.5 - 0.5 * turn.cos()
            })
            .collect();
        Self {
            speed: f64::from(speed.clamp(0.25, 4.0)),
            step,
            reach: rate as usize / 80,
            window,
            input: Vec::new(),
            dropped: 0,
            pieces: 0,
            next: 0,
            tail: vec![0.0; step],
            taken: 0,
        }
    }

    fn off(&self) -> bool {
        (self.speed - 1.0).abs() < 0.005
    }

    /// Takes more sound and returns what is finished.
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.off() {
            return samples.to_vec();
        }
        self.input.extend(samples);
        self.taken += samples.len();
        let mut done = Vec::new();
        while self.piece(&mut done) {}
        done
    }

    pub fn finish(&mut self) -> Vec<f32> {
        if self.off() || self.taken == 0 {
            return Vec::new();
        }
        let length = (self.taken as f64 / self.speed) as usize;
        let mut done = Vec::new();
        while self.pieces * self.step < length {
            if !self.piece(&mut done) {
                self.input.extend(vec![0.0; self.step]);
            }
        }
        done
    }

    /// Writes one piece, when everything it may need is there.
    fn piece(&mut self, done: &mut Vec<f32>) -> bool {
        let middle = (self.pieces as f64 * self.step as f64 * self.speed) as usize;
        let from = middle.saturating_sub(self.reach).max(self.dropped);
        let to = middle + self.reach;
        let end = to.max(self.next) + self.step * 2;
        if end > self.dropped + self.input.len() {
            return false;
        }
        let at = if self.pieces == 0 {
            0
        } else {
            self.fit(from, to)
        };
        let piece = &self.input[at - self.dropped..][..self.step * 2];
        for (index, sample) in piece[..self.step].iter().enumerate() {
            // The very first piece has nothing to fade from.
            let share = if self.pieces == 0 {
                1.0
            } else {
                self.window[index]
            };
            done.push(self.tail[index] + sample * share);
        }
        for (index, sample) in piece[self.step..].iter().enumerate() {
            self.tail[index] = sample * self.window[self.step + index];
        }
        self.next = at + self.step;
        self.pieces += 1;
        // What the next piece can still reach stays.
        let middle = (self.pieces as f64 * self.step as f64 * self.speed) as usize;
        let keep = middle.saturating_sub(self.reach).min(self.next);
        if keep > self.dropped {
            self.input.drain(..keep - self.dropped);
            self.dropped = keep;
        }
        true
    }

    /// The place between `from` and `to` that sounds most like the piece before going on.
    fn fit(&self, from: usize, to: usize) -> usize {
        let wanted = &self.input[self.next - self.dropped..][..self.step];
        let mut best = (f32::MIN, from);
        for at in from..=to {
            let here = &self.input[at - self.dropped..][..self.step];
            let (mut alike, mut power) = (0.0, 1e-6);
            for (a, b) in wanted.iter().zip(here) {
                alike += a * b;
                power += b * b;
            }
            let score = alike / power.sqrt();
            if score > best.0 {
                best = (score, at);
            }
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 24_000;

    fn tone(seconds: f32) -> Vec<f32> {
        (0..(RATE as f32 * seconds) as usize)
            .map(|at| (at as f32 * 150.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5)
            .collect()
    }
    fn run(speed: f32, sound: &[f32], pieces: usize) -> Vec<f32> {
        let mut stretch = Stretch::new(speed, RATE);
        let mut result = Vec::new();
        for piece in sound.chunks(pieces) {
            result.extend(stretch.push(piece));
        }
        result.extend(stretch.finish());
        result
    }

    #[test]
    fn the_length_changes_and_the_height_and_loudness_stay() {
        let sound = tone(2.0);
        for speed in [0.5, 0.8, 1.3, 2.0] {
            let result = run(speed, &sound, 1920);
            let seconds = result.len() as f32 / RATE as f32;
            assert!((seconds - 2.0 / speed).abs() < 0.05, "{speed}: {seconds}");
            let middle = &result[result.len() / 4..result.len() * 3 / 4];
            let rises = middle
                .windows(2)
                .filter(|two| two[0] < 0.0 && two[1] >= 0.0);
            let height = rises.count() as f32 * RATE as f32 / middle.len() as f32;
            assert!((height - 150.0).abs() < 4.0, "{speed}: {height} Hz");
            let power = middle.iter().map(|x| x * x).sum::<f32>() / middle.len() as f32;
            assert!((power.sqrt() - 0.354).abs() < 0.03, "{speed}: {power}");
        }
    }

    #[test]
    fn the_pieces_it_arrives_in_make_no_difference() {
        let sound = tone(0.7);
        assert_eq!(run(1.5, &sound, 100), run(1.5, &sound, sound.len()));
        assert_eq!(run(1.0, &sound, 100), sound);
        assert!(run(1.5, &[], 1).is_empty());
    }
}
