#[path = "overlay_model.rs"]
pub mod overlay_model;

#[cfg(target_os = "linux")]
#[path = "overlay_font.rs"]
pub mod overlay_font;

#[cfg(target_os = "linux")]
#[path = "overlay_render.rs"]
pub mod overlay_render;

#[cfg(any(windows, target_os = "linux"))]
#[path = "overlay_panel.rs"]
pub mod overlay_panel;

#[cfg(windows)]
#[path = "overlay_win32.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "overlay_linux.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::overlay_model::{OverlayPrimary, Reading, RecordingIndicators};
    use anyhow::Result;
    use std::sync::{atomic::AtomicU32, Arc};
    use std::time::Duration;
    #[derive(Debug, Clone)]
    pub struct OverlayHandle {
        waveform: Arc<AtomicU32>,
    }
    impl OverlayHandle {
        pub fn spawn() -> Result<Self> {
            Ok(Self {
                waveform: Arc::new(AtomicU32::new(0)),
            })
        }
        pub fn set_theme(&self, _: crate::config::UiTheme) {}
        pub fn start_recording(&self, _: isize, _: RecordingIndicators) {}
        pub fn set_recording_transcript(&self, _: usize, _: &str) {}
        pub fn set_primary(&self, _: OverlayPrimary) {}
        pub fn set_reading(&self, _: Option<Reading>) {}
        pub fn set_locale(&self, _: crate::localization::Locale) {}
        pub fn set_shortcuts(&self, _: String, _: bool) {}
        pub fn notify_info(&self, _: impl Into<String>, _: Option<Duration>) {}
        pub fn notify_warning(&self, _: impl Into<String>, _: Duration) {}
        pub fn notify_error(&self, _: impl Into<String>, _: Duration) {}
        pub fn clear_notice(&self) {}
        pub fn clear_progress(&self) {}
        pub fn set_model_loaded(&self, _: bool) {}
        pub fn waveform_cell(&self) -> Arc<AtomicU32> {
            Arc::clone(&self.waveform)
        }
        pub fn hide(&self) {}
    }
}
pub use overlay_model::{
    ascii_visualizer, empty_visualizer_levels, pack_waveform, render_overlay_text,
    set_visualizer_level, waveform_for_level, waveform_text, NoticeLevel, OverlayPrimary,
    OverlayView, Reading, RecordingIndicators, Voice,
};
pub use platform::OverlayHandle;
#[cfg(windows)]
pub(crate) use platform::{Bitmap, Event};

/// Opaque `0xAARRGGBB` pixels of one tooltip.
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

#[cfg(any(windows, target_os = "linux"))]
impl PreviewImage {
    /// Draws a state with the production layout and fonts, without a window.
    pub fn render(view: &OverlayView, dpi: u32, waveform: u32) -> Option<Self> {
        platform::render_preview(view, dpi, waveform)
    }

    pub fn save_png(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let rgb = self
            .pixels
            .iter()
            .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])
            .collect();
        image::RgbImage::from_raw(self.width, self.height, rgb)
            .ok_or_else(|| anyhow::anyhow!("tooltip image has the wrong size"))?
            .save(path)?;
        Ok(())
    }
}

impl OverlayHandle {
    pub fn set_level(&self, level: f32) {
        self.waveform_cell().store(
            overlay_model::pack_waveform(level),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl OverlayHandle {
    pub fn start_recording(&self, _target_window: isize, indicators: RecordingIndicators) {
        self.send(overlay_model::OverlayCommand::StartRecording(indicators));
    }

    pub fn set_recording_transcript(&self, number: usize, text: &str) {
        self.send(overlay_model::OverlayCommand::RecordingTranscript(
            number,
            crate::infer::chunks::recording_excerpt(text),
        ));
    }

    pub fn set_shortcuts(&self, text: String, enabled: bool) {
        self.send(overlay_model::OverlayCommand::SetShortcuts(text, enabled));
    }

    pub fn set_locale(&self, locale: crate::localization::Locale) {
        self.send(overlay_model::OverlayCommand::SetLocale(locale));
    }

    pub fn set_primary(&self, primary: OverlayPrimary) {
        self.send(overlay_model::OverlayCommand::SetPrimary(primary));
    }

    /// What is read aloud, or `None` when nothing is.
    pub fn set_reading(&self, reading: Option<overlay_model::Reading>) {
        self.send(overlay_model::OverlayCommand::Reading(reading));
    }

    pub fn notify_info(&self, text: impl Into<String>, duration: Option<std::time::Duration>) {
        self.notify(NoticeLevel::Info, text, duration);
    }

    pub fn notify_warning(&self, text: impl Into<String>, duration: std::time::Duration) {
        self.notify(NoticeLevel::Warning, text, Some(duration));
    }

    pub fn notify_error(&self, text: impl Into<String>, duration: std::time::Duration) {
        self.notify(NoticeLevel::Error, text, Some(duration));
    }

    pub fn clear_notice(&self) {
        self.send(overlay_model::OverlayCommand::ClearNotice);
    }

    /// Takes away what goes on. What went wrong stays until it was read.
    pub fn clear_progress(&self) {
        self.send(overlay_model::OverlayCommand::ClearProgress);
    }

    /// Lights the dot on the app's icon in the tooltip.
    pub fn set_model_loaded(&self, loaded: bool) {
        self.send(overlay_model::OverlayCommand::ModelLoaded(loaded));
    }

    pub fn hide(&self) {
        self.send(overlay_model::OverlayCommand::Hide);
    }

    fn notify(
        &self,
        level: NoticeLevel,
        text: impl Into<String>,
        duration: Option<std::time::Duration>,
    ) {
        self.send(overlay_model::OverlayCommand::Notify {
            level,
            text: text.into(),
            duration,
        });
    }
}
