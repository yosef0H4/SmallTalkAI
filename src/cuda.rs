//! CUDA, NVIDIA's own way to use a graphics card: one large download that all models share.
//! Everything that runs on the card uses it while it is here, and goes back when it is deleted.
use crate::config::{AppConfig, InferenceDevice};
use reader_core::routing::{self, Device, Runtime};

/// The graphics built into a processor, as Vulkan and Dawn name them. CUDA cannot use these.
#[derive(Default)]
pub struct BuiltIn {
    vulkan: Vec<String>,
    dawn: Vec<u64>,
}
impl BuiltIn {
    const KIND: i32 = 2;
    pub fn here() -> Self {
        Self {
            vulkan: crate::infer::parakeet_native::vulkan_adapters()
                .iter()
                .filter(|card| card.kind == Self::KIND)
                .map(|card| card.id.clone())
                .collect(),
            dawn: crate::modules::scan_webgpu_adapters()
                .iter()
                .filter(|card| card["kind"] == Self::KIND)
                .filter_map(|card| card["index"].as_u64())
                .collect(),
        }
    }
    fn vulkan(&self, chosen: Option<&String>) -> bool {
        chosen.is_some_and(|id| self.vulkan.contains(id))
    }
}

/// Moves what runs on the graphics card to CUDA, or without `own` from CUDA to what comes with
/// the app. What was put on the processor or on its built-in graphics stays there. Returns
/// whether voice typing and reading changed.
pub fn use_everywhere(
    config: &mut AppConfig,
    own: Option<&BuiltIn>,
) -> crate::modules::AutoChanges {
    let on = own.is_some();
    let registry = routing::registry();
    let other = |from: &Runtime| {
        let ends = |one: &Runtime| (one.backend == "cuda", one.backend != "cpu");
        (ends(from) == (!on, true)).then_some(())?;
        registry.runtimes.iter().find(|to| {
            to.feature == from.feature && to.engine == from.engine && ends(to) == (on, true)
        })
    };
    let named = |id: &str| {
        let from = registry.runtimes.iter().find(|one| one.id == id)?;
        other(from).map(|to| to.id.clone())
    };
    let before = config.clone();

    let built_in = own.is_some_and(|own| own.vulkan(config.speech.vulkan_adapter.as_ref()));
    let speech = &mut config.speech;
    for (language, runtime) in &mut speech.language_runtimes {
        let device = speech.language_devices.get(language);
        let device = *device.unwrap_or(&speech.inference_device);
        if on && (built_in || device != InferenceDevice::Gpu) {
            continue;
        }
        if let Some(to) = runtime.as_deref().and_then(named) {
            *runtime = Some(to);
        }
    }
    if !on || (!built_in && config.speech.inference_device == InferenceDevice::Gpu) {
        let folder = config.parakeet_runtime_dir_path();
        let to = crate::modules::stt_runtime_at(&registry, &folder)
            .and_then(other)
            .and_then(crate::modules::stt_runtime_path);
        if let Some(to) = to {
            config.speech.runtime_dir = to.to_string_lossy().into_owned();
        }
    }
    for listener in config.listeners_mut() {
        let built_in = own.is_some_and(|own| own.vulkan(listener.graphics_card.as_ref()));
        if !on || (!built_in && listener.device == InferenceDevice::Gpu) {
            if let Some(to) = listener.runtime.as_deref().and_then(named) {
                listener.runtime = Some(to);
            }
        }
    }
    for (_, selection) in config.reading.selections_mut() {
        for one in std::iter::once(&mut selection.single).chain(selection.languages.values_mut()) {
            let built_in = own
                .zip(one.webgpu_adapter)
                .is_some_and(|(own, index)| own.dawn.contains(&u64::from(index)));
            if on && (built_in || one.device != Device::Gpu) {
                continue;
            }
            if let Some(to) = one.runtime.as_deref().and_then(named) {
                one.runtime = Some(to);
                one.webgpu_adapter = None;
            }
        }
    }
    crate::modules::AutoChanges {
        stt: before.speech != config.speech || before.listeners() != config.listeners(),
        reader: before.reading != config.reading,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuda_takes_over_the_card_and_gives_it_back() {
        let mut config = AppConfig::default();
        let folder = |id: &str| {
            let registry = routing::registry();
            let runtime = registry.runtimes.iter().find(|one| one.id == id).unwrap();
            let path = crate::modules::stt_runtime_path(runtime).unwrap();
            path.to_string_lossy().into_owned()
        };
        config.speech.inference_device = InferenceDevice::Gpu;
        config.speech.runtime_dir = folder("parakeet-vulkan");
        for (language, runtime, device) in [
            ("en", "crispasr-vulkan", InferenceDevice::Gpu),
            ("ar", "crispasr-cpu", InferenceDevice::Cpu),
            // The Vulkan engine also runs on the processor.
            ("fr", "parakeet-vulkan", InferenceDevice::Cpu),
        ] {
            let speech = &mut config.speech;
            speech
                .language_runtimes
                .insert(language.into(), Some(runtime.into()));
            speech.language_devices.insert(language.into(), device);
        }
        let voice = &mut config.reading.speech.selection.single;
        voice.runtime = Some("sherpa-webgpu".into());
        voice.device = Device::Gpu;
        let pictures = &mut config.reading.ocr.selection.single;
        pictures.runtime = Some("paddle-cpu".into());
        pictures.device = Device::Cpu;
        let before = config.clone();

        let changes = use_everywhere(&mut config, Some(&BuiltIn::default()));
        assert!(changes.stt && changes.reader);
        let runtime = |config: &AppConfig, language: &str| {
            config.speech.language_runtimes[language].clone().unwrap()
        };
        assert_eq!(runtime(&config, "en"), "crispasr-cuda");
        assert_eq!(runtime(&config, "ar"), "crispasr-cpu");
        assert_eq!(runtime(&config, "fr"), "parakeet-vulkan");
        assert_eq!(config.speech.runtime_dir, folder("parakeet-cuda"));
        let reading = &config.reading;
        let voice = reading.speech.selection.single.runtime.as_deref();
        assert_eq!(voice, Some("sherpa-cuda"));
        let pictures = reading.ocr.selection.single.runtime.as_deref();
        assert_eq!(pictures, Some("paddle-cpu"));

        use_everywhere(&mut config, None);
        assert_eq!(config, before);

        // On a laptop, what was given to the graphics in the processor stays there.
        let own = BuiltIn {
            vulkan: vec!["intel".into()],
            dawn: vec![1],
        };
        config.speech.vulkan_adapter = Some("intel".into());
        config.reading.speech.selection.single.webgpu_adapter = Some(1);
        let before = config.clone();
        let changes = use_everywhere(&mut config, Some(&own));
        assert!(!changes.stt && !changes.reader);
        assert_eq!(config, before);
    }
}
