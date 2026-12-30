//! The sums that a small speech model spends its time on, for one core. The compiler turns them
//! into vector instructions, for the newer ones too where the processor has them.
//!
//! Nearly all weights have 4 bits, and stay packed two to a byte: reading them from memory takes
//! as long as the sums. The numbers that go through them get 8 bits, and the sums are done in
//! whole numbers. A processor, above all that of a phone, does many more of those at once.
//!
//! No closure may do sums here: it would be built without those instructions.

/// Builds a function twice, and picks the one for this processor.
macro_rules! quick {
    ($(#[$about:meta])* pub fn $name:ident($($arg:ident: $of:ty),*) $body:block) => {
        $(#[$about])*
        pub fn $name($($arg: $of),*) {
            #[inline(always)]
            fn plain<const NEW: bool>($($arg: $of),*) $body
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
            #[cfg(target_arch = "aarch64")]
            {
                #[target_feature(enable = "dotprod")]
                fn newer($($arg: $of),*) {
                    plain::<true>($($arg),*)
                }
                if std::arch::is_aarch64_feature_detected!("dotprod") {
                    // SAFETY: the processor has it.
                    return unsafe { newer($($arg),*) };
                }
            }
            plain::<false>($($arg),*)
        }
    };
}

/// `a * b + c`. Only fused where that is one instruction.
#[inline(always)]
fn times_add<const NEW: bool>(a: f32, b: f32, c: f32) -> f32 {
    match NEW || cfg!(target_arch = "aarch64") {
        true => a.mul_add(b, c),
        false => a * b + c,
    }
}

#[inline(always)]
fn dot<const NEW: bool>(a: &[f32], b: &[f32]) -> f32 {
    const FEW: usize = 8;
    const LANES: usize = 32;
    let mut sums = [0.0; LANES];
    let (a, b) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    for (a, b) in a.0.iter().zip(b.0) {
        for at in 0..LANES {
            sums[at] = times_add::<NEW>(a[at], b[at], sums[at]);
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
            few[at] = times_add::<NEW>(a[at], b[at], few[at]);
        }
    }
    let rest: f32 = a.1.iter().zip(b.1).map(|(a, b)| a * b).sum();
    few.iter().sum::<f32>() + rest
}

/// Several rows at once keep the processor busier.
const TOGETHER: usize = 4;
#[inline(always)]
fn dots<const NEW: bool>(rows: &[f32], b: &[f32]) -> [f32; TOGETHER] {
    #[cfg(target_arch = "x86_64")]
    if NEW && b.len().is_multiple_of(16) {
        // SAFETY: only a processor that has these instructions gets here with NEW.
        return unsafe { newer_dots(rows, b) };
    }
    let mut sums = [0.0; TOGETHER];
    for (sum, row) in sums.iter_mut().zip(rows.chunks_exact(b.len())) {
        *sum = dot::<NEW>(row, b);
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

/// This many numbers are packed together: first the even ones, then the odd ones. So the lower
/// halves of 32 bytes of weights belong to the first 32, and the upper halves to the rest.
pub const BLOCK: usize = 64;
type Codes = [u8; BLOCK / 2];
type Numbers = [i8; BLOCK];
/// Sums that still have to be added up.
type Lanes<T> = [T; 8];

/// Multiplies up to a group of weights with several rows. Several at once keep the processor
/// busier.
#[inline(always)]
fn sums<const NEW: bool, const ROWS: usize>(
    rows: [&[Numbers]; ROWS],
    codes: &[Codes],
) -> [Lanes<i32>; ROWS] {
    #[cfg(target_arch = "aarch64")]
    return arm_sums::<NEW, ROWS>(rows, codes);
    #[cfg(target_arch = "x86_64")]
    if NEW {
        // SAFETY: only a processor that has these instructions gets here with NEW.
        return unsafe { newer_sums(rows, codes) };
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let mut sums = [[0; 8]; ROWS];
        for (sums, row) in sums.iter_mut().zip(rows) {
            for (codes, row) in codes.iter().zip(row) {
                let (even, odd) = row.split_at(BLOCK / 2);
                for (at, code) in codes.iter().enumerate() {
                    sums[at % 8] += i32::from(code & 15) * i32::from(even[at])
                        + i32::from(code >> 4) * i32::from(odd[at]);
                }
            }
        }
        sums
    }
}
/// Older phones need three instructions for what the newer ones do in one.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn arm_sums<const NEW: bool, const ROWS: usize>(
    rows: [&[Numbers]; ROWS],
    codes: &[Codes],
) -> [Lanes<i32>; ROWS] {
    use std::arch::aarch64::*;
    #[inline(always)]
    fn add<const NEW: bool>(sum: int32x4_t, codes: int8x16_t, numbers: int8x16_t) -> int32x4_t {
        // SAFETY: only a processor that has the first of these gets here with NEW, and all have
        // the others.
        unsafe {
            if NEW {
                return vdotq_s32(sum, codes, numbers);
            }
            let products = vmull_s8(vget_low_s8(codes), vget_low_s8(numbers));
            vpadalq_s16(sum, vmlal_high_s8(products, codes, numbers))
        }
    }
    // SAFETY: all these processors have the instructions.
    let (nothing, low) = unsafe { (vdupq_n_s32(0), vdupq_n_u8(15)) };
    let mut sums = [[nothing; 2]; ROWS];
    for (block, codes) in codes.iter().enumerate() {
        for half in 0..2 {
            // SAFETY: there are 32 bytes.
            let (lower, upper) = unsafe {
                let both = vld1q_u8(codes.as_ptr().add(half * 16));
                (
                    vreinterpretq_s8_u8(vandq_u8(both, low)),
                    vreinterpretq_s8_u8(vshrq_n_u8::<4>(both)),
                )
            };
            for row in 0..ROWS {
                let numbers = &rows[row][block];
                // SAFETY: there are 64 numbers.
                let (even, odd) = unsafe {
                    let even = numbers.as_ptr().add(half * 16);
                    (vld1q_s8(even), vld1q_s8(even.add(BLOCK / 2)))
                };
                sums[row][0] = add::<NEW>(sums[row][0], lower, even);
                sums[row][1] = add::<NEW>(sums[row][1], upper, odd);
            }
        }
    }
    // SAFETY: both are 8 numbers of 32 bits.
    sums.map(|sums| unsafe { std::mem::transmute(sums) })
}
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2,fma")]
fn newer_sums<const ROWS: usize>(rows: [&[Numbers]; ROWS], codes: &[Codes]) -> [Lanes<i32>; ROWS] {
    use std::arch::x86_64::*;
    // In 16 bits is room for 8 products of 15 and 127, which is a whole group.
    const { assert!(GROUP / BLOCK * 4 * 15 * 127 <= i16::MAX as usize) };
    assert!(codes.len() <= GROUP / BLOCK);
    let mut sums = [_mm256_setzero_si256(); ROWS];
    let low = _mm256_set1_epi8(15);
    for (block, codes) in codes.iter().enumerate() {
        // SAFETY: there are 32 bytes.
        let both = unsafe { _mm256_loadu_si256(codes.as_ptr().cast()) };
        let lower = _mm256_and_si256(both, low);
        let upper = _mm256_and_si256(_mm256_srli_epi16::<4>(both), low);
        for row in 0..ROWS {
            let numbers = &rows[row][block];
            // SAFETY: there are 64 numbers.
            let (even, odd) = unsafe {
                let even = numbers.as_ptr();
                (
                    _mm256_loadu_si256(even.cast()),
                    _mm256_loadu_si256(even.add(BLOCK / 2).cast()),
                )
            };
            let products = _mm256_add_epi16(
                _mm256_maddubs_epi16(lower, even),
                _mm256_maddubs_epi16(upper, odd),
            );
            sums[row] = _mm256_add_epi16(sums[row], products);
        }
    }
    let one = _mm256_set1_epi16(1);
    let mut out = [[0; 8]; ROWS];
    for row in 0..ROWS {
        // SAFETY: there is room for 8 numbers of 32 bits.
        unsafe {
            _mm256_storeu_si256(
                out[row].as_mut_ptr().cast(),
                _mm256_madd_epi16(sums[row], one),
            );
        }
    }
    out
}

/// Adds `b` to `sum`, `times` over.
#[inline(always)]
fn add<const NEW: bool>(sum: &mut [f32], b: &[f32], times: f32) {
    for (sum, b) in sum.iter_mut().zip(b) {
        *sum = times_add::<NEW>(*b, times, *sum);
    }
}

/// Within two units of the last digit, for numbers up to 88. Below -40 it is nothing next to
/// one, and a real nothing: processors are very slow with numbers just above it.
#[inline(always)]
fn exp<const NEW: bool>(all: f32) -> f32 {
    let x = all.clamp(-40.0, 88.0);
    // e^x is 2^whole * e^rest, with a small rest.
    const SHIFT: f32 = 12_582_912.0;
    let whole = x * std::f32::consts::LOG2_E + SHIFT;
    let bits = whole.to_bits() << 23;
    let whole = whole - SHIFT;
    let rest = times_add::<NEW>(whole, -0.693_145_75, x);
    let rest = times_add::<NEW>(whole, -1.428_606_8e-6, rest);
    let mut sum = 1.0 / 720.0;
    for one in [1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0] {
        sum = times_add::<NEW>(sum, rest, one);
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
/// The weights of a layer: each is `code * scale + zero`.
pub struct Weights {
    pub codes: Vec<u8>,
    /// There are two codes of 4 bits in a byte, the lower first. Otherwise a byte is a code.
    pub packed: bool,
    /// Scale and zero of every group.
    pub groups: Vec<(f32, f32)>,
    /// How many numbers go in.
    pub width: usize,
}
impl Weights {
    /// How many numbers come out.
    pub fn height(&self) -> usize {
        self.groups.len() / self.width.div_ceil(GROUP)
    }
    /// The numbers of one row, of packed weights.
    pub fn row(&self, at: usize) -> Vec<f32> {
        debug_assert!(self.packed);
        let groups = &self.groups[at * self.width.div_ceil(GROUP)..];
        let codes = self.codes[at * self.width / 2..][..self.width / 2].chunks(GROUP / 2);
        let parts = codes.zip(groups);
        parts
            .flat_map(|(codes, (scale, zero))| {
                let codes = codes.iter().flat_map(|two| [two & 15, two >> 4]);
                codes.map(move |code| f32::from(code) * scale + zero)
            })
            .collect()
    }
    /// Puts rows of numbers through the layer. The few weights with 8 bits are for the sound
    /// itself. With less than exact numbers there, words go missing.
    pub fn multiply(&self, rows: &[f32], out: &mut [f32]) {
        match self.packed {
            true => multiply_packed(self, rows, out),
            false => multiply_exactly(self, rows, out),
        }
    }
}

/// Rows in 8 bits, in the groups of the weights: each number is about `code * scale`.
struct Packed {
    blocks: Vec<Numbers>,
    /// Scale and sum of every group.
    groups: Vec<(f32, f32)>,
}
#[inline(always)]
fn pack(rows: &[f32], width: usize) -> Packed {
    let mut blocks = Vec::with_capacity(rows.len() / BLOCK);
    let mut groups = Vec::with_capacity(rows.len() / width * width.div_ceil(GROUP));
    for group in rows.chunks_exact(width).flat_map(|row| row.chunks(GROUP)) {
        let group = group.as_chunks::<BLOCK>().0;
        let most = largest_size(group.as_flattened());
        let scale = most / 127.0;
        let less = if most > 0.0 { 127.0 / most } else { 0.0 };
        let mut all = 0_i32;
        for block in group {
            let mut codes = [0; BLOCK];
            for (code, x) in codes.iter_mut().zip(block) {
                // The last bits of the sum are the nearest whole number.
                *code = (x * less + 12_582_912.0).to_bits() as i8;
            }
            for code in codes {
                all += i32::from(code);
            }
            let mut sorted = [0; BLOCK];
            for at in 0..BLOCK / 2 {
                sorted[at] = codes[2 * at];
                sorted[BLOCK / 2 + at] = codes[2 * at + 1];
            }
            blocks.push(sorted);
        }
        groups.push((scale, all as f32 * scale));
    }
    Packed { blocks, groups }
}
/// How far from zero the numbers go.
#[inline(always)]
fn largest_size(numbers: &[f32]) -> f32 {
    let mut most: Lanes<f32> = [0.0; 8];
    for part in numbers.as_chunks::<8>().0 {
        for at in 0..8 {
            let size = part[at].abs();
            most[at] = if size > most[at] { size } else { most[at] };
        }
    }
    most.into_iter().fold(0.0, f32::max)
}

quick! {
    /// Puts rows of numbers through weights of 8 bits. Takes much longer.
    pub fn multiply_exactly(weights: &Weights, rows: &[f32], out: &mut [f32]) {
        let width = weights.width;
        let height = weights.height();
        let layers = weights.codes.chunks_exact(width);
        let mut unpacked = vec![0.0; width];
        for (at, (codes, groups)) in layers
            .zip(weights.groups.chunks_exact(width.div_ceil(GROUP)))
            .enumerate()
        {
            let parts = codes.chunks(GROUP).zip(unpacked.chunks_mut(GROUP));
            for ((codes, unpacked), &(scale, zero)) in parts.zip(groups) {
                for (code, value) in codes.iter().zip(unpacked) {
                    *value = times_add::<NEW>(f32::from(*code), scale, zero);
                }
            }
            let mut count = 0;
            for rows in rows.chunks_exact(TOGETHER * width) {
                for sum in dots::<NEW>(rows, &unpacked) {
                    out[count * height + at] = sum;
                    count += 1;
                }
            }
            for row in rows[count * width..].chunks_exact(width) {
                out[count * height + at] = dot::<NEW>(row, &unpacked);
                count += 1;
            }
        }
    }
}

quick! {
    /// Puts rows of numbers through weights of 4 bits.
    pub fn multiply_packed(weights: &Weights, rows: &[f32], out: &mut [f32]) {
        let width = weights.width;
        assert!(width.is_multiple_of(BLOCK));
        let height = weights.height();
        let count = rows.len() / width;
        let rows = pack(rows, width);
        let layers = weights.codes.as_chunks().0.chunks_exact(width / BLOCK);
        let groups = weights.groups.chunks_exact(width.div_ceil(GROUP));
        for (at, weights) in layers.zip(groups).enumerate() {
            let mut row = 0;
            while row + TOGETHER <= count {
                for sum in through::<NEW, TOGETHER>(&rows, row, weights) {
                    out[row * height + at] = sum;
                    row += 1;
                }
            }
            while row < count {
                [out[row * height + at]] = through::<NEW, 1>(&rows, row, weights);
                row += 1;
            }
        }
    }
}
/// What some rows, from `first`, give with the weights of one place.
#[inline(always)]
fn through<const NEW: bool, const ROWS: usize>(
    rows: &Packed,
    first: usize,
    (codes, groups): (&[Codes], &[(f32, f32)]),
) -> [f32; ROWS] {
    const BLOCKS: usize = GROUP / BLOCK;
    let mut lanes = [[0.0; 8]; ROWS];
    let mut rest = [0.0; ROWS];
    for (group, (part, &(scale, zero))) in codes.chunks(BLOCKS).zip(groups).enumerate() {
        let mut own: [&[Numbers]; ROWS] = [&[]; ROWS];
        for (at, own) in own.iter_mut().enumerate() {
            *own = &rows.blocks[(first + at) * codes.len() + group * BLOCKS..][..part.len()];
        }
        let sums = sums::<NEW, ROWS>(own, part);
        for at in 0..ROWS {
            let (row_scale, all) = rows.groups[(first + at) * groups.len() + group];
            for lane in 0..8 {
                lanes[at][lane] =
                    times_add::<NEW>(sums[at][lane] as f32, row_scale * scale, lanes[at][lane]);
            }
            rest[at] += all * zero;
        }
    }
    for at in 0..ROWS {
        let [a, b, c, d, e, f, g, h] = lanes[at];
        rest[at] += ((a + e) + (b + f)) + ((c + g) + (d + h));
    }
    rest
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
                found.push(dot::<NEW>(question, key) * less);
            }
            let most = largest(&found);
            for one in &mut found {
                *one = exp::<NEW>(*one - most);
            }
            let all: f32 = found.iter().sum();
            let out = &mut out[at * width..][..width];
            for (value, part) in values[range].chunks_exact(width).zip(&found) {
                add::<NEW>(out, value, part / all);
            }
        }
    }
}

quick! {
    /// x / (1 + e^-x)
    pub fn silu(row: &mut [f32]) {
        for x in row {
            *x /= 1.0 + exp::<NEW>(-*x);
        }
    }
}

quick! {
    /// x times the share of a normal distribution below x, by Abramowitz and Stegun 7.1.26.
    pub fn gelu(row: &mut [f32]) {
        for x in row {
            let size = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
            let t = 1.0 / times_add::<NEW>(size, 0.327_591_1, 1.0);
            let mut sum = 1.061_405_4;
            for one in [-1.453_152, 1.421_413_7, -0.284_496_74, 0.254_829_6] {
                sum = times_add::<NEW>(sum, t, one);
            }
            let outside = sum * t * exp::<NEW>(-size * size) * 0.5;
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
            let spread = dot::<NEW>(row, row) * part;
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
                sums[at] += exp::<NEW>(part[at] - most);
            }
        }
        *sum = sums.iter().sum();
        for score in rest {
            *sum += exp::<NEW>(score - most);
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
        const HEIGHT: usize = 3;
        for (width, count, packed) in [
            (80_usize, 1, false),
            (200, 6, false),
            (64, 1, true),
            (320, 9, true),
        ] {
            let groups = HEIGHT * width.div_ceil(GROUP);
            let codes: Vec<u8> = (0..HEIGHT * width).map(|at| (at * 7 % 16) as u8).collect();
            let two = |two: &[u8; 2]| two[0] | two[1] << 4;
            let weights = Weights {
                codes: match packed {
                    true => codes.as_chunks().0.iter().map(two).collect(),
                    false => codes.clone(),
                },
                packed,
                groups: (0..groups).map(|at| (0.1 + at as f32, -0.5)).collect(),
                width,
            };
            assert_eq!(weights.height(), HEIGHT);
            // Also the largest numbers, of both signs.
            let rows: Vec<f32> = (0..count * width)
                .map(|at| (at % 11) as f32 - 5.0)
                .collect();
            let mut out = vec![0.0; count * HEIGHT];
            weights.multiply(&rows, &mut out);
            for (at, out) in out.iter().enumerate() {
                let row = &rows[at / HEIGHT * width..][..width];
                let place = at % HEIGHT;
                let one = |at: usize| {
                    let (scale, zero) = weights.groups[place * width.div_ceil(GROUP) + at / GROUP];
                    f32::from(codes[place * width + at]) * scale + zero
                };
                let own: Vec<f32> = (0..width).map(one).collect();
                if packed {
                    assert_eq!(weights.row(place), own);
                }
                let sum: f32 = row.iter().zip(&own).map(|(a, b)| a * b).sum();
                // Every number may be off by half a step of 8 bits.
                let size: f32 = own.iter().map(|weight| weight.abs()).sum();
                let off = if packed {
                    size * 5.0 / 127.0 / 2.0
                } else {
                    0.0
                };
                assert!(
                    (sum - out).abs() <= off * 1.01 + sum.abs() * 1e-4 + 0.05,
                    "{sum} {out}"
                );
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
