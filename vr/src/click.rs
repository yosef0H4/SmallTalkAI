//! A short, soft click, so a key is also heard.

/// One click as a WAV file: 12 ms that fade away.
#[cfg(any(windows, test))]
fn wave() -> Vec<u8> {
    const RATE: u32 = 44_100;
    let samples: Vec<i16> = (0..RATE * 12 / 1000)
        .map(|at| {
            let time = at as f32 / RATE as f32;
            let tone = (time * 1900.0 * std::f32::consts::TAU).sin()
                + 0.5 * (time * 760.0 * std::f32::consts::TAU).sin();
            (tone * (-time * 420.0).exp() * 2600.0) as i16
        })
        .collect();
    let size = samples.len() as u32 * 2;
    let mut file = smalltalkai::common::wav::header(RATE, size).to_vec();
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    file
}

#[cfg(windows)]
pub fn click() {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    static WAVE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let wave = WAVE.get_or_init(wave);
    // SAFETY: the sound stays in memory until the program ends, so it may play later.
    unsafe {
        PlaySoundW(
            wave.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}
#[cfg(not(windows))]
pub fn click() {}

#[cfg(test)]
mod tests {
    #[test]
    fn the_click_is_soft_and_ends_quietly() {
        let file = super::wave();
        let samples: Vec<i32> = file[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| i32::from(i16::from_le_bytes(*two)))
            .collect();
        assert!(samples.iter().all(|sample| sample.abs() < 5000));
        assert!(samples[samples.len() - 20..].iter().all(|s| s.abs() < 60));
    }
}
