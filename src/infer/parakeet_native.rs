use crate::transcript::{Segment, Transcript, Word};
use anyhow::{anyhow, Context, Result};
use libloading::Library;
use std::ffi::{c_char, c_float, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

type Ctx = *mut c_void;
type Stream = *mut c_void;

/// A streaming model works in steps of this length, so it hears no more at a time.
const STEP: usize = 16_000 * 160 / 1_000;

pub struct ParakeetNative {
    api: Api,
    ctx: Ctx,
    /// The line a streaming model is in the middle of.
    stream: Stream,
    /// The newest sound of that line, up to one step.
    recent: Vec<i16>,
    /// The model starts a line without a space, also in the middle of ours.
    needs_space: bool,
}

impl ParakeetNative {
    pub fn load(runtime_dir: &Path, model_path: &Path) -> Result<Self> {
        let api = Api::load(runtime_dir)?;
        let ctx = create_context(&api, model_path)?;
        Ok(Self {
            api,
            ctx,
            stream: null_mut(),
            recent: Vec::new(),
            needs_space: false,
        })
    }

    /// What was said, with the time of every word.
    pub fn transcribe_timed(&self, samples: &[f32]) -> Result<Transcript> {
        #[derive(serde::Deserialize)]
        struct Clip {
            text: String,
            words: Vec<Heard>,
        }
        #[derive(serde::Deserialize)]
        struct Heard {
            w: String,
            start: f64,
            end: f64,
        }
        if samples.is_empty() {
            return Ok(Transcript::default());
        }
        let pcm = pcm_with_end_context(samples.iter().copied());
        let count = pcm.len() as c_int;
        let ptr =
            unsafe { (self.api.transcribe_timed)(self.ctx, pcm.as_ptr(), &count, 1, 16_000, 0) };
        let json = self.take_raw(ptr, "parakeet_capi_transcribe_pcm_batch_json")?;
        let mut clips: Vec<Clip> = serde_json::from_str(&json).context("reading the word times")?;
        let clip = clips.pop().context("the engine returned no transcript")?;
        let length = samples.len() as f64 / 16_000.0;
        let words: Vec<Word> = clip
            .words
            .into_iter()
            .map(|heard| Word {
                word: without_language_marks(heard.w).trim().to_owned(),
                start: heard.start.min(length),
                end: heard.end.min(length),
            })
            .filter(|word| !word.word.is_empty())
            .collect();
        let text = without_language_marks(clip.text).trim().to_owned();
        let (Some(first), Some(last)) = (words.first(), words.last()) else {
            return Ok(text.into());
        };
        Ok(Transcript::new(vec![Segment {
            start: first.start,
            end: last.end,
            text,
            words,
        }]))
    }

    pub fn transcribe_pcm16_16k(&self, samples: &[i16]) -> Result<String> {
        let pcm = pcm_with_end_context(samples.iter().map(|&s| f32::from(s) / 32768.0));
        let ptr = unsafe {
            (self.api.transcribe_pcm)(self.ctx, pcm.as_ptr(), pcm.len() as c_int, 16_000, 0)
        };
        let text = self.take_string(ptr, "parakeet_capi_transcribe_pcm")?;
        Ok(text.trim().to_owned())
    }

    /// Gives a streaming model the next sound of a line and returns the words it adds, with
    /// their spaces. `ends` brings the last ones, and the next call starts a new line. A line
    /// break after a word means that the model heard the speaker finish there.
    pub fn stream_pcm16_16k(
        &mut self,
        samples: &[i16],
        ends: bool,
        language: &str,
    ) -> Result<String> {
        let mut all = String::new();
        let steps = samples.len().div_ceil(STEP).max(1);
        for step in 0..steps {
            let from = (step * STEP).min(samples.len());
            let sound = &samples[from..(from + STEP).min(samples.len())];
            let last = ends && step + 1 == steps;
            let (words, finished) = self.stream_step(sound, last, language)?;
            all.push_str(&words);
            self.recent.extend_from_slice(sound);
            self.recent.drain(..self.recent.len().saturating_sub(STEP));
            if finished && !last {
                // It would write the last words once more when it hears the next ones. The new
                // line hears the last moment again, in case somebody had already gone on.
                self.end_stream();
                self.needs_space = true;
                let recent = std::mem::take(&mut self.recent);
                all.push('\n');
                all.push_str(&self.stream_step(&recent, false, language)?.0);
            }
        }
        if ends {
            self.recent.clear();
            self.needs_space = false;
        }
        Ok(all)
    }

    /// The new words, and whether the speaker finished.
    fn stream_step(
        &mut self,
        samples: &[i16],
        ends: bool,
        language: &str,
    ) -> Result<(String, bool)> {
        if self.stream.is_null() {
            let language = CString::new(language)?;
            self.stream = unsafe { (self.api.stream_begin)(self.ctx, language.as_ptr()) };
            if self.stream.is_null() {
                self.take_string(null_mut(), "parakeet_capi_stream_begin_lang")?;
            }
        }
        let pcm: Vec<f32> = samples
            .iter()
            .map(|&sample| f32::from(sample) / 32768.0)
            .collect();
        let mut events = 0;
        let ptr = unsafe {
            (self.api.stream_feed)(self.stream, pcm.as_ptr(), pcm.len() as c_int, &mut events)
        };
        let fed = self.take_string(ptr, "parakeet_capi_stream_feed");
        let text = match fed {
            Ok(text) if ends => {
                let ptr = unsafe { (self.api.stream_finalize)(self.stream) };
                self.take_string(ptr, "parakeet_capi_stream_finalize")
                    .map(|last| text + &last)
            }
            fed => fed,
        };
        if ends || text.is_err() {
            self.end_stream();
        }
        let mut text = text?;
        if self.needs_space && !text.trim().is_empty() {
            self.needs_space = false;
            if !text.starts_with(' ') {
                text.insert(0, ' ');
            }
        }
        Ok((text, events != 0))
    }

    fn end_stream(&mut self) {
        // The library accepts null.
        unsafe { (self.api.stream_free)(self.stream) };
        self.stream = null_mut();
    }

    fn take_string(&self, ptr: *mut c_char, operation: &str) -> Result<String> {
        self.take_raw(ptr, operation).map(without_language_marks)
    }

    fn take_raw(&self, ptr: *mut c_char, operation: &str) -> Result<String> {
        if ptr.is_null() {
            let error_ptr = unsafe { (self.api.last_error)(self.ctx) };
            anyhow::ensure!(!error_ptr.is_null(), "{operation} returned no result");
            let error = unsafe { CStr::from_ptr(error_ptr) }.to_string_lossy();
            if error.trim().is_empty() {
                return Err(anyhow!("{operation} failed"));
            }
            return Err(anyhow!("{operation} failed: {error}"));
        }
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { (self.api.free_string)(ptr) };
        Ok(text)
    }
}

/// Multilingual models end sentences with the language they heard, such as `<en-US>`.
fn without_language_marks(mut text: String) -> String {
    let mut from = 0;
    while let Some(start) = text[from..].find('<').map(|at| from + at) {
        let Some(end) = text[start..].find('>').map(|at| start + at) else {
            break;
        };
        let inside = &text[start + 1..end];
        let marks = (2..=10).contains(&inside.len())
            && inside
                .chars()
                .all(|letter| letter.is_ascii_alphabetic() || letter == '-');
        if marks {
            let space = usize::from(text[..start].ends_with(' '));
            text.replace_range(start - space..=end, "");
            from = start - space;
        } else {
            from = start + 1;
        }
    }
    text
}

// Offline decoding still needs right context at a recording boundary. In
// particular, realtime EOU RNNT can truncate its final token without it. This
// is synthetic silence, not another 200 ms of microphone capture or a sleep.
fn pcm_with_end_context(samples: impl ExactSizeIterator<Item = f32>) -> Vec<f32> {
    const END_CONTEXT_SAMPLES: usize = 16_000 / 5;
    let mut pcm = Vec::with_capacity(samples.len() + END_CONTEXT_SAMPLES);
    pcm.extend(samples);
    if !pcm.is_empty() {
        pcm.resize(pcm.len() + END_CONTEXT_SAMPLES, 0.0);
    }
    pcm
}

#[cfg(test)]
mod end_context_tests {
    use super::{pcm_with_end_context, without_language_marks};
    #[test]
    fn language_marks_are_not_part_of_the_text() {
        let clean = |text: &str| without_language_marks(text.to_owned());
        assert_eq!(clean(" so cool. <en-US> It's"), " so cool. It's");
        assert_eq!(clean("<ar-AR>"), "");
        assert_eq!(clean("1 < 2 > 1 <"), "1 < 2 > 1 <");
    }
    #[test]
    fn end_context_keeps_the_complete_original_audio_and_empty_input_empty() {
        let input = [i16::MIN, 0, i16::MAX, 1234];
        let pcm = pcm_with_end_context(input.iter().map(|&s| f32::from(s) / 32768.0));
        assert_eq!(pcm.len(), input.len() + 3200);
        for (actual, expected) in pcm.iter().zip(input) {
            assert_eq!(*actual, expected as f32 / 32768.0);
        }
        assert!(pcm[input.len()..].iter().all(|value| *value == 0.0));
        assert!(pcm_with_end_context([].into_iter()).is_empty());
    }
}

impl Drop for ParakeetNative {
    fn drop(&mut self) {
        self.end_stream();
        if !self.ctx.is_null() {
            unsafe { (self.api.free)(self.ctx) };
            self.ctx = null_mut();
        }
    }
}

struct Api {
    _lib: Library,
    load: unsafe extern "C" fn(*const c_char) -> Ctx,
    free: unsafe extern "C" fn(Ctx),
    transcribe_timed:
        unsafe extern "C" fn(Ctx, *const c_float, *const c_int, c_int, c_int, c_int) -> *mut c_char,
    transcribe_pcm: unsafe extern "C" fn(Ctx, *const c_float, c_int, c_int, c_int) -> *mut c_char,
    stream_begin: unsafe extern "C" fn(Ctx, *const c_char) -> Stream,
    stream_feed: unsafe extern "C" fn(Stream, *const c_float, c_int, *mut c_int) -> *mut c_char,
    stream_finalize: unsafe extern "C" fn(Stream) -> *mut c_char,
    stream_free: unsafe extern "C" fn(Stream),
    free_string: unsafe extern "C" fn(*mut c_char),
    last_error: unsafe extern "C" fn(Ctx) -> *const c_char,
}

impl Api {
    fn load(runtime_dir: &Path) -> Result<Self> {
        let library_path = parakeet_library_path(runtime_dir)?;
        #[cfg(target_os = "linux")]
        if let Some(index) = requested_vulkan_index()? {
            std::env::set_var("GGML_VK_VISIBLE_DEVICES", index.to_string());
        }
        #[cfg(windows)]
        reader_core::native_paths::configure_windows_dll_search(runtime_dir, &library_path)?;
        let lib = unsafe { Library::new(&library_path) }
            .with_context(|| format!("loading {}", library_path.display()))?;
        unsafe {
            let abi_version: unsafe extern "C" fn() -> c_int =
                sym(&lib, b"parakeet_capi_abi_version\0")?;
            let actual_abi = abi_version();
            // Versions 7 to 10 only add functions. 6 is the v0.5.0 engine that the
            // catalog still ships for Linux CUDA.
            anyhow::ensure!(
                (6..=10).contains(&actual_abi),
                "unsupported parakeet.cpp C ABI {actual_abi}; expected 6 to 10"
            );
            #[cfg(target_os = "linux")]
            select_native_gpu_device(&lib)?;
            #[cfg(windows)]
            select_windows_native_device(runtime_dir)?;
            Ok(Self {
                load: sym(&lib, b"parakeet_capi_load\0")?,
                free: sym(&lib, b"parakeet_capi_free\0")?,
                transcribe_timed: sym(&lib, b"parakeet_capi_transcribe_pcm_batch_json\0")?,
                transcribe_pcm: sym(&lib, b"parakeet_capi_transcribe_pcm\0")?,
                stream_begin: sym(&lib, b"parakeet_capi_stream_begin_lang\0")?,
                stream_feed: sym(&lib, b"parakeet_capi_stream_feed\0")?,
                stream_finalize: sym(&lib, b"parakeet_capi_stream_finalize\0")?,
                stream_free: sym(&lib, b"parakeet_capi_stream_free\0")?,
                free_string: sym(&lib, b"parakeet_capi_free_string\0")?,
                last_error: sym(&lib, b"parakeet_capi_last_error\0")?,
                _lib: lib,
            })
        }
    }
}

#[cfg(windows)]
unsafe fn select_windows_native_device(runtime_dir: &Path) -> Result<()> {
    let cuda_library = ["bin/ggml-cuda.dll", "ggml-cuda.dll"]
        .iter()
        .map(|name| runtime_dir.join(name))
        .find(|path| path.is_file());
    if cuda_library.is_some() {
        let requested = std::env::var("PARAKEET_DEVICE").ok();
        if requested.as_deref() == Some("cpu") {
            return set_windows_native_env("PARAKEET_DEVICE", "cpu");
        }
        if requested.is_some() {
            // Parakeet otherwise silently falls back to CPU when a named
            // device is absent. Check the same CUDA registry it uses.
            require_windows_backend(runtime_dir, c"CUDA0")
                .context("gpu_unavailable: CUDA requires an available NVIDIA GPU")?;
        }
        return set_windows_native_env("PARAKEET_DEVICE", "CUDA0");
    }
    select_windows_vulkan_device()
}

#[cfg(windows)]
unsafe fn require_windows_backend(runtime_dir: &Path, device: &CStr) -> Result<()> {
    let path = parakeet_library_path(runtime_dir)?.with_file_name("ggml.dll");
    let ggml = Library::new(path).context("loading the runtime's device registry")?;
    let find: unsafe extern "C" fn(*const c_char) -> Ctx =
        sym(&ggml, b"ggml_backend_dev_by_name\0")?;
    anyhow::ensure!(
        !find(device.as_ptr()).is_null(),
        "GPU device is unavailable"
    );
    Ok(())
}

#[cfg(windows)]
unsafe fn select_windows_vulkan_device() -> Result<()> {
    let requested = std::env::var("PARAKEET_DEVICE").ok();
    if requested.as_deref() == Some("cpu") {
        set_windows_native_env("PARAKEET_DEVICE", "cpu")?;
        return Ok(());
    }
    // The Windows runtime only exports the Parakeet C API, not ggml's
    // enumeration API. Query the same Vulkan loader before ggml initializes.
    let result = vulkan_devices();
    match result {
        Ok(devices) => {
            if let Some(device) = requested_vulkan_adapter(&devices)?
                .or_else(|| devices.iter().find(|device| device.kind == 1))
                .or_else(|| devices.iter().find(|device| device.kind == 2))
            {
                let index = device.index;
                // ggml applies this filter to Vulkan physical-device indices,
                // then exposes the sole selected device as Vulkan0.
                set_windows_native_env("GGML_VK_VISIBLE_DEVICES", &index.to_string())?;
                set_windows_native_env("PARAKEET_DEVICE", "Vulkan0")?;
                tracing::info!(physical_index = index, gpu = %device.name, "selected physical Vulkan GPU");
                return Ok(());
            }
            anyhow::ensure!(
                requested.is_none(),
                "gpu_unavailable: Vulkan requires an available physical GPU"
            );
        }
        Err(error) => {
            if requested.is_some() {
                return Err(error).context("gpu_unavailable: Vulkan could not initialize");
            }
            tracing::warn!(%error, "Vulkan unavailable; automatic mode uses CPU");
        }
    }
    set_windows_native_env("PARAKEET_DEVICE", "cpu")?;
    Ok(())
}

#[cfg(windows)]
pub(super) unsafe fn set_windows_native_env(key: &str, value: &str) -> Result<()> {
    // Rust updates the Win32 environment; the MSVC DLL reads UCRT's getenv.
    // Keep both views synchronized even if UCRT initialized before DLL load.
    let crt = Library::new("ucrtbase.dll").context("loading native runtime environment API")?;
    let putenv: unsafe extern "C" fn(*const c_char, *const c_char) -> c_int =
        sym(&crt, b"_putenv_s\0")?;
    let key_c = CString::new(key)?;
    let value_c = CString::new(value)?;
    anyhow::ensure!(
        putenv(key_c.as_ptr(), value_c.as_ptr()) == 0,
        "failed to update native runtime environment variable {key}"
    );
    std::env::set_var(key, value);
    Ok(())
}

#[cfg(any(windows, target_os = "linux"))]
unsafe fn vulkan_devices() -> Result<Vec<VulkanAdapter>> {
    use ash::{vk, Entry};
    let entry = Entry::load().context("loading Vulkan driver")?;
    let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_2);
    let info = vk::InstanceCreateInfo::default().application_info(&application);
    let instance = entry
        .create_instance(&info, None)
        .map_err(|error| anyhow!("creating Vulkan instance: {error:?}"))?;
    let result = (|| {
        let physical_devices = instance
            .enumerate_physical_devices()
            .map_err(|error| anyhow!("enumerating Vulkan devices: {error:?}"))?;
        Ok(physical_devices
            .iter()
            .enumerate()
            .filter_map(|(index, device)| {
                let properties = instance.get_physical_device_properties(*device);
                let description = CStr::from_ptr(properties.device_name.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                let compute = instance
                    .get_physical_device_queue_family_properties(*device)
                    .iter()
                    .any(|queue| queue.queue_flags.contains(vk::QueueFlags::COMPUTE));
                let mut vulkan11 = vk::PhysicalDeviceVulkan11Features::default();
                let mut ids = vk::PhysicalDeviceIDProperties::default();
                let mut pci = vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
                let has_pci = instance
                    .enumerate_device_extension_properties(*device)
                    .is_ok_and(|extensions| {
                        extensions.iter().any(|extension| {
                            CStr::from_ptr(extension.extension_name.as_ptr())
                                == ash::ext::pci_bus_info::NAME
                        })
                    });
                let mut properties2 = vk::PhysicalDeviceProperties2::default().push_next(&mut ids);
                if has_pci {
                    properties2 = properties2.push_next(&mut pci);
                }
                instance.get_physical_device_properties2(*device, &mut properties2);
                let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut vulkan11);
                instance.get_physical_device_features2(*device, &mut features);
                let kind = if !compute
                    || properties.api_version < vk::API_VERSION_1_2
                    || vulkan11.storage_buffer16_bit_access == vk::FALSE
                {
                    0
                } else if properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU {
                    1
                } else if properties.device_type == vk::PhysicalDeviceType::INTEGRATED_GPU {
                    2
                } else {
                    0
                };
                (kind != 0).then(|| VulkanAdapter {
                    index,
                    id: ids
                        .device_uuid
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect(),
                    vendor_id: properties.vendor_id,
                    device_id: properties.device_id,
                    name: description,
                    pci_address: has_pci.then(|| {
                        format!(
                            "{:04x}:{:02x}:{:02x}.{:x}",
                            pci.pci_domain, pci.pci_bus, pci.pci_device, pci.pci_function
                        )
                    }),
                    kind,
                })
            })
            .collect())
    })();
    if cfg!(windows) && result.is_ok() {
        // Kept until the process ends: the engine opens the driver right after this, and
        // Windows would otherwise unload it and start it again.
        std::mem::forget(entry);
    } else {
        instance.destroy_instance(None);
    }
    result
}

#[derive(serde::Serialize)]
pub(crate) struct VulkanAdapter {
    #[serde(skip)]
    index: usize,
    pub(crate) id: String,
    pub(crate) vendor_id: u32,
    #[serde(skip)]
    pub(crate) device_id: u32,
    pub(crate) name: String,
    pub(crate) pci_address: Option<String>,
    pub(crate) kind: c_int,
}

/// The graphics cards Settings offers. Workers validate and select their actual device
/// independently. Asking starts the graphics driver, so each process asks once.
pub(crate) fn vulkan_adapters() -> &'static [VulkanAdapter] {
    static ADAPTERS: std::sync::OnceLock<Vec<VulkanAdapter>> = std::sync::OnceLock::new();
    ADAPTERS.get_or_init(find_vulkan_adapters)
}

fn find_vulkan_adapters() -> Vec<VulkanAdapter> {
    #[cfg(any(windows, target_os = "linux"))]
    {
        let mut devices = unsafe { vulkan_devices() }.unwrap_or_default();
        devices.sort_by_key(|device| device.kind);
        let mut ids = std::collections::BTreeSet::new();
        devices.retain(|device| ids.insert(device.id.clone()));
        devices
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    Vec::new()
}

#[cfg(target_os = "linux")]
fn requested_vulkan_index() -> Result<Option<usize>> {
    if std::env::var_os("SMALLTALKAI_VULKAN_ADAPTER").is_none()
        || std::env::var("PARAKEET_DEVICE").as_deref() == Ok("cpu")
    {
        return Ok(None);
    }
    let devices = unsafe { vulkan_devices() }?;
    Ok(requested_vulkan_adapter(&devices)?.map(|device| device.index))
}

#[cfg(any(windows, target_os = "linux"))]
fn requested_vulkan_adapter(devices: &[VulkanAdapter]) -> Result<Option<&VulkanAdapter>> {
    let Some(id) = std::env::var_os("SMALLTALKAI_VULKAN_ADAPTER") else {
        return Ok(None);
    };
    devices
        .iter()
        .find(|device| id == std::ffi::OsStr::new(&device.id))
        .map(Some)
        .context("gpu_unavailable: the selected Vulkan GPU is unavailable")
}

// CrispASR's explicit Vulkan runtime prefers a discrete GPU when the user
// has no saved adapter. The UUID keeps manual selection stable across boots.
#[cfg(any(windows, target_os = "linux"))]
pub(super) fn pin_crispasr_vulkan_adapter() -> Result<String> {
    let devices = unsafe { vulkan_devices() }?;
    let device = requested_vulkan_adapter(&devices)?
        .or_else(|| devices.iter().min_by_key(|device| device.kind))
        .context("gpu_unavailable: no physical Vulkan GPU is available")?;
    let index = device.index.to_string();
    #[cfg(windows)]
    unsafe {
        set_windows_native_env("GGML_VK_VISIBLE_DEVICES", &index)?;
    }
    #[cfg(target_os = "linux")]
    std::env::set_var("GGML_VK_VISIBLE_DEVICES", index);
    Ok(device.name.clone())
}

// Keep native backend enumeration inside the disposable inference process.
#[cfg(target_os = "linux")]
unsafe fn select_native_gpu_device(lib: &Library) -> Result<()> {
    let requested = std::env::var("PARAKEET_DEVICE").ok();
    if requested.as_deref() == Some("cpu") {
        return Ok(());
    }
    let count: unsafe extern "C" fn() -> usize = sym(lib, b"ggml_backend_dev_count\0")?;
    let get: unsafe extern "C" fn(usize) -> Ctx = sym(lib, b"ggml_backend_dev_get\0")?;
    let name: unsafe extern "C" fn(Ctx) -> *const c_char = sym(lib, b"ggml_backend_dev_name\0")?;
    let description: unsafe extern "C" fn(Ctx) -> *const c_char =
        sym(lib, b"ggml_backend_dev_description\0")?;
    let device_type: unsafe extern "C" fn(Ctx) -> c_int = sym(lib, b"ggml_backend_dev_type\0")?;
    let mut candidates = Vec::new();
    for index in 0..count() {
        let device = get(index);
        let device_name = CStr::from_ptr(name(device)).to_string_lossy().into_owned();
        let device_description = CStr::from_ptr(description(device))
            .to_string_lossy()
            .into_owned();
        candidates.push((device_name, device_description, device_type(device)));
    }
    if let Some(index) = preferred_gpu_device(&candidates) {
        let (name, description, _) = &candidates[index];
        std::env::set_var("PARAKEET_DEVICE", name);
        tracing::info!(device = %name, gpu = %description, "selected physical GPU");
    } else {
        anyhow::ensure!(
            requested.is_none(),
            "gpu_unavailable: the selected runtime requires an available physical GPU"
        );
        // Automatic mode may fall back to CPU, explicit GPU mode may not.
        std::env::set_var("PARAKEET_DEVICE", "cpu");
    }
    Ok(())
}

#[cfg(any(target_os = "linux", all(windows, test)))]
fn preferred_gpu_device(devices: &[(String, String, c_int)]) -> Option<usize> {
    // ggml device types: 0 = CPU, 1 = discrete GPU, 2 = integrated GPU.
    // Software Vulkan implementations must never satisfy explicit GPU mode.
    devices
        .iter()
        .enumerate()
        .filter(|(_, (name, description, kind))| {
            let description = description.to_ascii_lowercase();
            (name.starts_with("Vulkan") || name.starts_with("CUDA"))
                && matches!(kind, 1 | 2)
                && !description.contains("llvmpipe")
                && !description.contains("lavapipe")
                && !description.contains("software")
        })
        .min_by_key(|(_, (_, _, kind))| if *kind == 1 { 0 } else { 1 })
        .map(|(index, _)| index)
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod gpu_tests {
    use super::*;

    #[test]
    fn discrete_gpu_wins_over_integrated_and_software_devices() {
        let devices = vec![
            ("Vulkan0".into(), "AMD Radeon integrated".into(), 2),
            ("Vulkan1".into(), "NVIDIA RTX 3050 Ti".into(), 1),
            ("Vulkan2".into(), "llvmpipe".into(), 1),
            ("CPU".into(), "AMD Ryzen".into(), 0),
        ];
        assert_eq!(preferred_gpu_device(&devices), Some(1));
        assert_eq!(preferred_gpu_device(&devices[..1]), Some(0));
        assert_eq!(preferred_gpu_device(&devices[2..]), None);
        assert_eq!(preferred_gpu_device(&[]), None);
    }
}

unsafe fn sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T> {
    Ok(*lib.get::<T>(name)?)
}

fn create_context(api: &Api, model_path: &Path) -> Result<Ctx> {
    anyhow::ensure!(
        model_path.exists(),
        "Parakeet GGUF model is missing: {}",
        model_path.display()
    );
    let model = CString::new(model_path.to_string_lossy().as_bytes())
        .context("model path contains an interior NUL byte")?;
    let ctx = unsafe { (api.load)(model.as_ptr()) };
    anyhow::ensure!(!ctx.is_null(), "parakeet_capi_load returned null");
    Ok(ctx)
}

fn parakeet_library_path(runtime_dir: &Path) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "android")]
    {
        candidates.extend(super::faster_builds(runtime_dir, "parakeet"));
        candidates.push(runtime_dir.join("libparakeet.so"));
    }
    #[cfg(windows)]
    {
        candidates.push(runtime_dir.join("bin").join("parakeet.dll"));
        candidates.push(runtime_dir.join("parakeet.dll"));
    }
    #[cfg(target_os = "linux")]
    {
        candidates.push(runtime_dir.join("bin").join("libparakeet.so"));
        candidates.push(runtime_dir.join("lib").join("libparakeet.so"));
        candidates.push(runtime_dir.join("libparakeet.so"));
        candidates.push(runtime_dir.join("bin").join("parakeet.so"));
        candidates.push(runtime_dir.join("lib").join("parakeet.so"));
        candidates.push(runtime_dir.join("parakeet.so"));
    }
    #[cfg(target_os = "macos")]
    {
        candidates.push(runtime_dir.join("bin").join("libparakeet.dylib"));
        candidates.push(runtime_dir.join("lib").join("libparakeet.dylib"));
        candidates.push(runtime_dir.join("libparakeet.dylib"));
    }
    for path in &candidates {
        if path.exists() {
            return Ok(path.clone());
        }
    }
    let searched = candidates
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    anyhow::bail!("Parakeet native library is missing; searched: {searched}")
}
