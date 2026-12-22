const GLYPHS: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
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

pub fn glyphs(levels: &[f32]) -> String {
    levels
        .iter()
        .map(|&level| GLYPHS[bar_index(level)])
        .collect()
}
