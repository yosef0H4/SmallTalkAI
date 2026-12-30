//! The sums that a small speech model spends its time on, for one core. The compiler turns them
//! into vector instructions, on Intel and AMD for the newer ones too where the processor has
//! them.
//!
//! No closure may do sums here: it would be built without those instructions.

/// Builds a function twice for Intel and AMD, and picks the one for this processor.
macro_rules! quick {
    ($(#[$about:meta])* pub fn $name:ident($($arg:ident: $of:ty),*) $body:block) => {
        $(#[$about])*
        pub fn $name($($arg: $of),*) {
            #[inline(always)]
            fn plain<const FUSED: bool>($($arg: $of),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2,fma")]
                fn newer($($arg: $of),*) {
                    plain::<true>($($arg),*)
                }
                if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
                    // SAFETY: the processor has both.
                    return unsafe { newer($($arg),*) };
                }
            }
            plain::<{ cfg!(target_arch = "aarch64") }>($($arg),*)
        }
    };
}

/// `a * b + c`. Only fused where that is one instruction.
#[inline(always)]
fn times_add<const FUSED: bool>(a: f32, b: f32, c: f32) -> f32 {
    match FUSED {
        true => a.mul_add(b, c),
        false => a * b + c,
    }
}

#[inline(always)]
fn dot<const FUSED: bool>(a: &[f32], b: &[f32]) -> f32 {
    const FEW: usize = 8;
    const LANES: usize = 32;
    let mut sums = [0.0; LANES];
    let (a, b) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    for (a, b) in a.0.iter().zip(b.0) {
        for at in 0..LANES {
            sums[at] = times_add::<FUSED>(a[at], b[at], sums[at]);
        }
    }
    let mut few = [0.0; FEW];
    for part in sums.as_chunks::<FEW>().0 {
        for at in 0..FEW {
            few[at] += part[at];
        }
    }
    let (a, b) = (a.1.as_chunks::<FEW>(), b.1.as_chunks::<FEW>());
    for (a, b) in a.0.iter().zip(b.0) {
        for at in 0..FEW {
            few[at] = times_add::<FUSED>(a[at], b[at], few[at]);
        }
    }
    let rest: f32 = a.1.iter().zip(b.1).map(|(a, b)| a * b).sum();
    few.iter().sum::<f32>() + rest
}

/// Several rows at once keep the processor busier.
const TOGETHER: usize = 4;
#[inline(always)]
fn dots<const FUSED: bool>(rows: &[f32], b: &[f32]) -> [f32; TOGETHER] {
    #[cfg(target_arch = "x86_64")]
    if FUSED && b.len().is_multiple_of(16) {
        // SAFETY: only a processor that has these instructions gets here with FUSED.
        return unsafe { newer_dots(rows, b) };
    }
    let mut sums = [0.0; TOGETHER];
    for (sum, row) in sums.iter_mut().zip(rows.chunks_exact(b.len())) {
        *sum = dot::<FUSED>(row, b);
    }
    sums
}
/// The compiler does not find this one by itself.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2,fma")]
fn newer_dots(rows: &[f32], b: &[f32]) -> [f32; TOGETHER] {
    use std::arch::x86_64::*;
    let width = b.len();
    assert!(rows.len() == TOGETHER * width && width.is_multiple_of(16));
    let mut sums = [[_mm256_setzero_ps(); 2]; TOGETHER];
    for place in (0..width).step_by(16) {
        // SAFETY: 16 numbers from `place` are inside every row, as checked above.
        unsafe {
            let first = _mm256_loadu_ps(b.as_ptr().add(place));
            let second = _mm256_loadu_ps(b.as_ptr().add(place + 8));
            for (row, sums) in sums.iter_mut().enumerate() {
                let a = rows.as_ptr().add(row * width + place);
                sums[0] = _mm256_fmadd_ps(_mm256_loadu_ps(a), first, sums[0]);
                sums[1] = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(8)), second, sums[1]);
            }
        }
    }
    let mut all = [0.0; TOGETHER];
    for (all, [first, second]) in all.iter_mut().zip(sums) {
        let mut parts = [0.0; 8];
        // SAFETY: there is room for 8 numbers.
        unsafe { _mm256_storeu_ps(parts.as_mut_ptr(), _mm256_add_ps(first, second)) };
        *all = parts.iter().sum();
    }
    all
}

/// Adds `b` to `sum`, `times` over.
#[inline(always)]
fn add<const FUSED: bool>(sum: &mut [f32], b: &[f32], times: f32) {
    for (sum, b) in sum.iter_mut().zip(b) {
        *sum = times_add::<FUSED>(*b, times, *sum);
    }
}

/// Within two units of the last digit, for numbers up to 88. Below -40 it is nothing next to
/// one, and a real nothing: processors are very slow with numbers just above it.
#[inline(always)]
fn exp<const FUSED: bool>(all: f32) -> f32 {
    let x = all.clamp(-40.0, 88.0);
    // e^x is 2^whole * e^rest, with a small rest.
    const SHIFT: f32 = 12_582_912.0;
    let whole = x * std::f32::consts::LOG2_E + SHIFT;
    let bits = whole.to_bits() << 23;
    let whole = whole - SHIFT;
    let rest = times_add::<FUSED>(whole, -0.693_145_75, x);
    let rest = times_add::<FUSED>(whole, -1.428_606_8e-6, rest);
    let mut sum = 1.0 / 720.0;
    for one in [1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0] {
        sum = times_add::<FUSED>(sum, rest, one);
    }
    let result = f32::from_bits(sum.to_bits().wrapping_add(bits));
    if all < -40.0 {
        0.0
    } else {
        result
    }
}

/// How many weights share a scale.
pub const GROUP: usize = 128;
/// The weights of a layer, in 4 or 8 bits: each is `code * scale + zero`.
pub struct Weights {
    pub codes: Vec<u8>,
    /// Scale and zero of every group.
    pub groups: Vec<(f32, f32)>,
    /// How many numbers go in.
    pub width: usize,
}
impl Weights {
    /// The numbers of one row.
    pub fn row(&self, at: usize) -> Vec<f32> {
        let groups = &self.groups[at * self.width.div_ceil(GROUP)..];
        let codes = self.codes[at * self.width..][..self.width].chunks(GROUP);
        let parts = codes.zip(groups);
        parts
            .flat_map(|(codes, (scale, zero))| {
                codes
                    .iter()
                    .map(move |code| f32::from(*code) * scale + zero)
            })
            .collect()
    }
}

quick! {
    /// Puts rows of numbers through a layer.
    pub fn multiply(weights: &Weights, rows: &[f32], out: &mut [f32]) {
        let width = weights.width;
        let height = weights.codes.len() / width;
        let layers = weights.codes.chunks_exact(width);
        let mut unpacked = vec![0.0; width];
        for (at, (codes, groups)) in layers
            .zip(weights.groups.chunks_exact(width.div_ceil(GROUP)))
            .enumerate()
        {
            let parts = codes.chunks(GROUP).zip(unpacked.chunks_mut(GROUP));
            for ((codes, unpacked), &(scale, zero)) in parts.zip(groups) {
                for (code, value) in codes.iter().zip(unpacked) {
                    *value = times_add::<FUSED>(f32::from(*code), scale, zero);
                }
            }
            let mut count = 0;
            for rows in rows.chunks_exact(TOGETHER * width) {
                for sum in dots::<FUSED>(rows, &unpacked) {
                    out[count * height + at] = sum;
                    count += 1;
                }
            }
            for row in rows[count * width..].chunks_exact(width) {
                out[count * height + at] = dot::<FUSED>(row, &unpacked);
                count += 1;
            }
        }
    }
}

quick! {
    /// Adds to every row of `out` the values that its question finds. `seen` gives the range of
    /// keys that a question may look at.
    pub fn attend(
        questions: &[f32],
        keys: &[f32],
        values: &[f32],
        width: usize,
        seen: &dyn Fn(usize) -> std::ops::Range<usize>,
        out: &mut [f32]
    ) {
        let less = 1.0 / (width as f32).sqrt();
        let mut found = Vec::new();
        for (at, question) in questions.chunks_exact(width).enumerate() {
            let seen = seen(at);
            let range = seen.start * width..seen.end * width;
            let keys = keys[range.clone()].chunks_exact(width);
            found.clear();
            for key in keys {
                found.push(dot::<FUSED>(question, key) * less);
            }
            let most = largest(&found);
            for one in &mut found {
                *one = exp::<FUSED>(*one - most);
            }
            let all: f32 = found.iter().sum();
            let out = &mut out[at * width..][..width];
            for (value, part) in values[range].chunks_exact(width).zip(&found) {
                add::<FUSED>(out, value, part / all);
            }
        }
    }
}

quick! {
    /// x / (1 + e^-x)
    pub fn silu(row: &mut [f32]) {
        for x in row {
            *x /= 1.0 + exp::<FUSED>(-*x);
        }
    }
}

quick! {
    /// x times the share of a normal distribution below x, by Abramowitz and Stegun 7.1.26.
    pub fn gelu(row: &mut [f32]) {
        for x in row {
            let size = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
            let t = 1.0 / times_add::<FUSED>(size, 0.327_591_1, 1.0);
            let mut sum = 1.061_405_4;
            for one in [-1.453_152, 1.421_413_7, -0.284_496_74, 0.254_829_6] {
                sum = times_add::<FUSED>(sum, t, one);
            }
            let outside = sum * t * exp::<FUSED>(-size * size) * 0.5;
            *x *= if *x < 0.0 { outside } else { 1.0 - outside };
        }
    }
}

quick! {
    /// Evens out each row and scales every place of it.
    pub fn even_out(rows: &mut [f32], scales: &[f32]) {
        for row in rows.chunks_exact_mut(scales.len()) {
            let part = 1.0 / row.len() as f32;
            let mean = row.iter().sum::<f32>() * part;
            row.iter_mut().for_each(|x| *x -= mean);
            let spread = dot::<FUSED>(row, row) * part;
            let less = 1.0 / (spread + 1e-5).sqrt();
            row.iter_mut().zip(scales).for_each(|(x, scale)| *x *= scale * less);
        }
    }
}

quick! {
    /// The sum of e^(score - most), into `sum`.
    pub fn add_chances(scores: &[f32], most: f32, sum: &mut f32) {
        const LANES: usize = 8;
        let (parts, rest) = scores.as_chunks::<LANES>();
        let mut sums = [0.0; LANES];
        for part in parts {
            for at in 0..LANES {
                sums[at] += exp::<FUSED>(part[at] - most);
            }
        }
        *sum = sums.iter().sum();
        for score in rest {
            *sum += exp::<FUSED>(score - most);
        }
    }
}

#[inline(always)]
pub fn largest(numbers: &[f32]) -> f32 {
    const LANES: usize = 32;
    let (parts, rest) = numbers.as_chunks::<LANES>();
    let mut most = [f32::NEG_INFINITY; LANES];
    for part in parts {
        for at in 0..LANES {
            most[at] = if part[at] > most[at] {
                part[at]
            } else {
                most[at]
            };
        }
    }
    most.iter()
        .chain(rest)
        .copied()
        .fold(f32::NEG_INFINITY, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_go_through_a_layer_like_on_paper() {
        for (width, count) in [(80_usize, 1), (200, 3), (320, 9)] {
            const HEIGHT: usize = 3;
            let groups = HEIGHT * width.div_ceil(GROUP);
            let weights = Weights {
                codes: (0..HEIGHT * width).map(|at| (at * 7 % 16) as u8).collect(),
                groups: (0..groups).map(|at| (0.1 + at as f32, -0.5)).collect(),
                width,
            };
            let rows: Vec<f32> = (0..count * width)
                .map(|at| (at % 11) as f32 - 5.0)
                .collect();
            let mut out = vec![0.0; count * HEIGHT];
            multiply(&weights, &rows, &mut out);
            for (at, out) in out.iter().enumerate() {
                let row = &rows[at / HEIGHT * width..][..width];
                let weights = weights.row(at % HEIGHT);
                let sum: f32 = row.iter().zip(&weights).map(|(a, b)| a * b).sum();
                assert!((sum - out).abs() <= sum.abs() * 1e-4 + 0.05, "{sum} {out}");
            }
        }
    }

    #[test]
    fn curves_are_right_at_both_ends() {
        let mut row = [-90.0, -1.0, 0.0, 1.0, 90.0];
        gelu(&mut row);
        let mut other = [-90.0, -1.0, 0.0, 1.0, 90.0];
        silu(&mut other);
        let near = |all: [f32; 5], right: [f32; 5]| {
            all.iter().zip(right).all(|(a, b)| (a - b).abs() < 1e-5)
        };
        assert!(
            near(row, [0.0, -0.158_655, 0.0, 0.841_345, 90.0]),
            "{row:?}"
        );
        assert!(
            near(other, [0.0, -0.268_941, 0.0, 0.731_059, 90.0]),
            "{other:?}"
        );
        let mut sum = 0.0;
        add_chances(&[1.0; 11], 1.0, &mut sum);
        assert!((sum - 11.0).abs() < 1e-4);
        assert_eq!(largest(&[-3.0, -1.0, -2.0]), -1.0);
    }
}
