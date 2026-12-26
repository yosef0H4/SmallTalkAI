const GLYPHS: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
// One block of the drawing, in its own small pixels.
const BLOCK_WIDTH: i32 = 6;
const BLOCK_GAP: i32 = 1;
const BLOCK_STEP: i32 = 2;
pub(crate) const MAX_BAR_INDEX: usize = GLYPHS.len() - 1;

/// Meter height for one 20 ms capture frame. Peaks show immediately and
/// release over about 73 ms.
pub fn smoothed_level(dbfs: f32, previous: f32) -> f32 {
    let target = ((dbfs + 58.0) / 52.0).clamp(0.0, 1.0);
    target + (previous - target).max(0.0) * 0.76
}

pub fn rms_dbfs(rms: f32) -> f32 {
    if rms <= 0.000_001 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

pub fn centered_levels(levels: &mut [f32], level: f32) {
    let level = level.clamp(0.0, 1.0);
    let bar_count = levels.len();
    let half_width = (bar_count.saturating_sub(1) / 2).max(1) as f32;
    for (index, height) in levels.iter_mut().enumerate() {
        let from_edge = index.min(bar_count - 1 - index);
        let distance = 1.0 - from_edge as f32 / half_width;
        *height = (level.powf(1.0 + 1.2 * distance) * (1.35 - 0.35 * distance)).min(1.0);
    }
}

pub(crate) fn bar_index(level: f32) -> usize {
    let strength = (level + 0.04).clamp(0.0, 1.0);
    (strength * MAX_BAR_INDEX as f32).round() as usize
}

/// Which of the seven heights each block of a waveform text has, from 1. None for any other text.
pub fn heights(text: &str) -> Option<Vec<i32>> {
    let heights: Option<Vec<i32>> = text
        .chars()
        .map(|block| {
            GLYPHS
                .iter()
                .position(|glyph| *glyph == block)
                .map(|at| at as i32 + 1)
        })
        .collect();
    heights.filter(|heights| !heights.is_empty())
}

/// The size of the drawn blocks: `count` of them, each up to seven steps high. `scale` turns the
/// small numbers of the drawing into pixels, so every edge stays sharp.
pub fn drawing_size(count: usize, scale: impl Fn(i32) -> i32) -> (i32, i32) {
    let count = count as i32;
    (
        scale(BLOCK_WIDTH) * count + scale(BLOCK_GAP) * (count - 1).max(0),
        scale(BLOCK_STEP) * GLYPHS.len() as i32,
    )
}

/// The blocks as x, y, width and height, standing on the lower edge of the drawing.
pub fn drawing(
    heights: impl IntoIterator<Item = i32>,
    scale: impl Fn(i32) -> i32,
) -> impl Iterator<Item = [i32; 4]> {
    let (width, high) = drawing_size(1, &scale);
    let (step, across) = (scale(BLOCK_STEP), width + scale(BLOCK_GAP));
    heights.into_iter().enumerate().map(move |(index, height)| {
        let height = height * step;
        [index as i32 * across, high - height, width, height]
    })
}

pub fn glyphs(levels: &[f32]) -> String {
    levels
        .iter()
        .map(|&level| GLYPHS[bar_index(level)])
        .collect()
}
