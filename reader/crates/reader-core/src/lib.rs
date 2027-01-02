//! Dependency-light contracts shared by the controller and disposable workers.
//! Desktop binaries can opt into shared audio-device routing. The base
//! contracts have no audio, OCR, HTTP client, or model runtime dependencies.
#[cfg(target_os = "linux")]
pub mod clipboard_route;
pub mod config;
pub mod cuda;
pub mod generation;
pub mod kokoro;
pub mod language;
pub mod launch;
pub mod local_client;
pub mod local_ipc;
pub mod native_paths;
pub mod one_time;
pub mod own;
pub mod paddle;
#[cfg(target_os = "android")]
pub mod phone;
pub mod phonon;
pub mod phrases;
pub mod processing;
pub mod processor;
pub mod program_cache;
pub mod provider_prompts;
pub mod provider_url;
#[cfg(all(target_os = "linux", feature = "desktop-audio"))]
pub mod pulse;
pub mod recorded_action;
pub mod request_budget;
pub mod residency;
pub mod secrets;
pub mod speakers;
pub mod text;
pub mod text_prep;
pub mod trouble;
#[cfg(target_os = "linux")]
pub mod wait;
#[cfg(windows)]
pub mod windows_job;
pub mod wire;

pub use config::{
    AppConfig, ConfigStore, DevicePreference, OcrProvider, SelectionCopyOverride,
    SelectionCopyShortcut, SpeechProvider,
};
pub use generation::{GenerationGate, JobKey, WorkerIncarnation};

pub mod resample;
pub mod routing;

#[cfg(feature = "desktop-audio")]
pub mod audio_devices {
    //! Match device discovery and default routing for playback and recording.

    use cpal::traits::DeviceTrait;

    pub fn default_host() -> cpal::Host {
        // PipeWire's PulseAudio service exposes virtual microphones that the
        // native CPAL PipeWire backend currently skips.
        #[cfg(target_os = "linux")]
        if let Ok(host) = cpal::host_from_id(cpal::HostId::PulseAudio) {
            return host;
        }
        cpal::default_host()
    }

    pub fn picker_id(device: &cpal::Device) -> Option<String> {
        let id = device.id().ok()?;
        #[cfg(target_os = "linux")]
        match id.host() {
            // These inputs capture speaker output. The dictation picker lists
            // microphones and virtual microphone sources.
            cpal::HostId::PulseAudio if id.id().ends_with(".monitor") => return None,
            cpal::HostId::PipeWire
                if matches!(id.id(), "sink_default" | "input_default" | "output_default") =>
            {
                return None;
            }
            _ => {}
        }
        Some(id.to_string())
    }
}
pub mod provider_error;
