//! Live subtitles for whatever is playing.
//!
//! They run on their own thread with their own speech worker, so dictation keeps its model and
//! its speed, and nothing of this exists while they are off.
pub mod board;
pub mod live;
#[cfg(any(windows, target_os = "linux"))]
pub mod panel;
#[cfg(any(windows, target_os = "linux"))]
mod service;
#[cfg(windows)]
#[path = "window_win32.rs"]
pub mod window;
#[cfg(target_os = "linux")]
#[path = "window_linux.rs"]
pub mod window;

#[cfg(any(windows, target_os = "linux"))]
pub use service::{News, Subtitles};

use crate::config::{AppConfig, InferenceDevice};
use anyhow::{Context, Result};
use std::path::PathBuf;

/// A small English model that writes each word as it is spoken, sooner than any other here.
pub const RECOMMENDED: &str = "realtime_eou_120m-v1-q4_k.gguf";
/// Also word by word, with many languages, and four times larger.
pub const LARGER: &str = "nemotron-3.5-asr-streaming-0.6b-q4_k.gguf";
/// Models up to this size keep up on two threads.
const SMALL_MODEL: u64 = 400 * 1024 * 1024;

pub fn model(config: &AppConfig) -> &str {
    config.subtitles.model.as_deref().unwrap_or(RECOMMENDED)
}

/// The model's file, the device to run it on, and the threads for it. A small model is hardly
/// faster on more than two, and leaves the rest of the processor to whatever is being watched.
pub fn choice(config: &AppConfig) -> Result<(PathBuf, InferenceDevice, Option<usize>)> {
    let path = config.model_dir_path().join(model(config));
    let size = std::fs::metadata(&path)
        .with_context(|| crate::localization::tr("subtitles.missing"))?
        .len();
    let device = config.subtitles.device;
    let threads = if cfg!(target_os = "android") {
        // Its cores are slower, and live text cannot wait.
        Some(crate::infer::processor::fast_cores().min(4))
    } else {
        (size <= SMALL_MODEL && device == InferenceDevice::Cpu).then_some(2)
    };
    Ok((path, device, threads))
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::{live::Caption, panel::Look, window};
    use crate::config::SubtitleEdge as Edge;

    /// Set SUBTITLES_PICTURES to a folder to look at the result.
    #[test]
    fn the_window_draws_every_state() {
        let caption = |settled: &str, unsure: &str| Caption {
            settled: settled.into(),
            unsure: unsure.into(),
        };
        let mut look = Look::new(
            &Default::default(),
            "Drag to move. Pull a side to change the width.",
        );
        let english = caption(
            "Please open the project settings and save the new model.\nWell, I don't wish to see it any more, observed",
            " Phoebe, turning away",
        );
        let arabic = caption(
            "مرحبًا بكم في هذا البرنامج، واليوم سنتحدث عن",
            " الترجمة المباشرة",
        );
        for (name, caption, edge, box_opacity, unlocked) in [
            ("outline", &english, Edge::Outline, 0, false),
            ("shadow", &english, Edge::Shadow, 0, false),
            ("plain", &english, Edge::None, 0, false),
            ("box", &english, Edge::None, 70, false),
            ("arabic", &arabic, Edge::Outline, 0, false),
            ("move", &caption("", ""), Edge::None, 70, true),
        ] {
            look.edge = edge;
            look.box_opacity = box_opacity;
            let (width, height, pixels) = window::render(caption, &look, 760, unlocked).unwrap();
            assert_eq!(pixels.len(), (width * height) as usize);
            assert!(
                pixels.iter().any(|pixel| pixel >> 24 == 255),
                "{name} has no text"
            );
            assert_eq!(
                pixels[(width * height / 2 + 1) as usize] >> 24 == 0,
                box_opacity == 0,
                "{name}"
            );
            let Some(folder) = std::env::var_os("SUBTITLES_PICTURES") else {
                continue;
            };
            let bytes = pixels.iter().flat_map(|pixel| {
                let alpha = (pixel >> 24).max(1);
                let channel = |shift: u32| (((pixel >> shift) & 255) * 255 / alpha).min(255) as u8;
                [channel(16), channel(8), channel(0), (pixel >> 24) as u8]
            });
            let picture = image::RgbaImage::from_raw(width, height, bytes.collect()).unwrap();
            picture
                .save(std::path::Path::new(&folder).join(format!("{name}.png")))
                .unwrap();
        }
        assert!(window::render(&caption("", ""), &look, 760, false).is_none());
    }
}
