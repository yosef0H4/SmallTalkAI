//! Changes how many samples a second sound has, without the harshness of tones it cannot hold.
//! Used for everything that is heard, saved or recognized.

/// Zero crossings of the filter on each side. Speech at 24 kHz stays whole up to 10.5 kHz.
const REACH: f64 = 48.0;
/// Half of the band in which the filter closes, as a part of the lower rate.
const EDGE: f64 = 0.03;
/// Kaiser window: what does not fit is 90 dB quieter.
const BETA: f64 = 8.96;
/// Rates that have no small common steps lie between two of these.
const MOST_PLACES: u64 = 1024;

/// Takes sound in pieces of any length, so there is nothing to hear where they meet.
#[derive(Debug, Clone)]
pub struct Resampler {
    from: u64,
    to: u64,
    /// The filter for each place between two samples, one row after the other.
    table: Vec<f32>,
    places: u64,
    width: usize,
    held: Vec<f32>,
    /// Where the next sample is, counted from the start of `held`, and its part of `to` after that.
    whole: usize,
    part: u64,
    taken: u64,
    made: u64,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        assert!(from > 0 && to > 0, "a sample rate of nothing");
        let common = divisor(u64::from(from), u64::from(to));
        let (from, to) = (u64::from(from) / common, u64::from(to) / common);
        let places = to.min(MOST_PLACES);
        let narrow = (to as f64 / from as f64).min(1.0);
        let half = (REACH / narrow).ceil() as usize;
        let width = if from == to { 0 } else { half * 2 };
        let mut table = Vec::with_capacity(width * (places as usize + 1));
        for place in 0..=places {
            let row = table.len();
            let place = place as f64 / places as f64;
            for tap in 0..width {
                let time = tap as f64 - (half - 1) as f64 - place;
                table.push(filter(time, half as f64, (0.5 - EDGE) * narrow) as f32);
            }
            let sum: f32 = table[row..].iter().sum();
            table[row..].iter_mut().for_each(|tap| *tap /= sum);
        }
        Self {
            from,
            to,
            table,
            places,
            width,
            held: vec![0.0; half - 1],
            whole: 0,
            part: 0,
            taken: 0,
            made: 0,
        }
    }

    /// What is finished. The last millisecond or two wait for what comes next.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.from == self.to {
            return input.to_vec();
        }
        self.taken += input.len() as u64;
        self.held.extend_from_slice(input);
        self.make(u64::MAX)
    }

    /// The rest, when nothing more comes.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.from == self.to {
            return Vec::new();
        }
        let all = (self.taken * self.to).div_ceil(self.from);
        self.held.resize(self.held.len() + self.width, 0.0);
        self.make(all)
    }

    pub fn process_i16(&mut self, input: &[i16]) -> Vec<i16> {
        if self.from == self.to {
            return input.to_vec();
        }
        let input: Vec<f32> = input.iter().map(|&one| f32::from(one)).collect();
        whole(self.process(&input))
    }

    pub fn finish_i16(&mut self) -> Vec<i16> {
        whole(self.finish())
    }

    fn make(&mut self, until: u64) -> Vec<f32> {
        let room = self.held.len().saturating_sub(self.whole) as u64 * self.to / self.from;
        let mut output = Vec::with_capacity(room as usize + 1);
        while self.made < until && self.whole + self.width <= self.held.len() {
            let sound = &self.held[self.whole..][..self.width];
            let place = self.part * self.places;
            let (row, between) = ((place / self.to) as usize, place % self.to);
            let mut sample = dot(sound, &self.table[row * self.width..][..self.width]);
            if between > 0 {
                let next = dot(sound, &self.table[(row + 1) * self.width..][..self.width]);
                sample += (next - sample) * (between as f32 / self.to as f32);
            }
            output.push(sample);
            self.made += 1;
            self.part += self.from;
            self.whole += (self.part / self.to) as usize;
            self.part %= self.to;
        }
        let done = self.whole.min(self.held.len());
        self.held.drain(..done);
        self.whole -= done;
        output
    }
}

/// All of a sound at once.
pub fn resample(input: &[i16], from: u32, to: u32) -> Vec<i16> {
    let mut resampler = Resampler::new(from, to);
    let mut output = resampler.process_i16(input);
    output.extend(resampler.finish_i16());
    output
}

fn whole(samples: Vec<f32>) -> Vec<i16> {
    // A cast keeps to the limits of the type.
    samples.iter().map(|one| one.round() as i16).collect()
}

/// In eights, which the compiler turns into one instruction each.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0; 8];
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (a, b) in a.iter().zip(b) {
        for at in 0..8 {
            sums[at] += a[at] * b[at];
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + rest
}

fn filter(time: f64, half: f64, cutoff: f64) -> f64 {
    let turn = std::f64::consts::TAU * cutoff * time;
    let sinc = if turn == 0.0 { 1.0 } else { turn.sin() / turn };
    let inside = (1.0 - (time / half).powi(2)).max(0.0).sqrt();
    sinc * bessel(BETA * inside)
}

/// The modified Bessel function of the first kind, order zero.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for step in 1..40 {
        term *= (x / 2.0 / f64::from(step)).powi(2);
        sum += term;
    }
    sum
}

fn divisor(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        divisor(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hertz: f64) -> Vec<f32> {
        (0..rate)
            .map(|at| {
                (f64::from(at) / f64::from(rate) * hertz * std::f64::consts::TAU).sin() as f32
            })
            .collect()
    }
    fn all(input: &[f32], from: u32, to: u32) -> Vec<f32> {
        let mut resampler = Resampler::new(from, to);
        let mut output = resampler.process(input);
        output.extend(resampler.finish());
        output
    }
    /// How far the middle of two sounds is apart, in decibels of a full tone.
    fn apart(a: &[f32], b: &[f32]) -> f64 {
        let middle = a.len() / 10..a.len() * 9 / 10;
        let count = middle.len() as f64;
        let power: f64 = middle.map(|at| f64::from(a[at] - b[at]).powi(2)).sum();
        10.0 * (power / count * 2.0).max(1e-20).log10()
    }

    #[test]
    fn a_tone_stays_the_same_tone_at_any_rate() {
        for (from, to) in [
            (44_100, 48_000),
            (24_000, 48_000),
            (48_000, 16_000),
            (44_100, 24_000),
            (44_100, 16_000),
            (22_050, 44_100),
            (8_000, 16_000),
            (44_099, 48_000),
        ] {
            let high = f64::from(from.min(to)) * 0.42;
            for hertz in [100.0, 1_000.0, high] {
                let made = all(&tone(from, hertz), from, to);
                let wanted = tone(to, hertz);
                assert_eq!(made.len(), wanted.len(), "{from} to {to}");
                let error = apart(&made, &wanted);
                assert!(error < -80.0, "{from} to {to}, {hertz} Hz: {error:.0} dB");
            }
        }
    }

    #[test]
    fn what_does_not_fit_is_left_out_and_not_folded_back() {
        for (from, to, hertz) in [
            (44_100, 24_000, 15_000.0),
            (48_000, 16_000, 9_000.0),
            (48_000, 16_000, 15_000.0),
        ] {
            let made = all(&tone(from, hertz), from, to);
            let error = apart(&made, &vec![0.0; made.len()]);
            assert!(error < -80.0, "{from} to {to}, {hertz} Hz: {error:.0} dB");
        }
    }

    #[test]
    fn pieces_give_the_same_as_the_whole() {
        for (from, to) in [(44_100, 48_000), (48_000, 16_000), (24_000, 24_000)] {
            let sound: Vec<i16> = tone(from, 440.0)
                .iter()
                .map(|sample| (sample * 20_000.0) as i16)
                .collect();
            let mut resampler = Resampler::new(from, to);
            let mut made = Vec::new();
            for piece in sound.chunks(777) {
                made.extend(resampler.process_i16(piece));
            }
            made.extend(resampler.finish_i16());
            assert!(made == resample(&sound, from, to), "{from} to {to}");
        }
        assert!(resample(&[], 44_100, 48_000).is_empty());
        // A short sound, and one that is as loud as it can be.
        assert_eq!(resample(&[5], 24_000, 48_000).len(), 2);
        let loud = resample(&[i16::MAX; 4_000], 44_100, 48_000);
        assert!(loud.iter().all(|&sample| sample > -8_000));
    }
}
