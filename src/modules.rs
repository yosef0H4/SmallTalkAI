//! Installed module inventory and action-time requirements; no native libraries are loaded.
use crate::config::{AppConfig, ModelSelectionMode};
use reader_core::routing;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
pub(crate) fn stt_runtime_path(runtime: &routing::Runtime) -> Option<PathBuf> {
    runtime.asset.as_deref().map(crate::assets::directory)
}

pub fn catalog_stt_runtime_path(path: &Path) -> bool {
    routing::registry()
        .runtimes
        .iter()
        .filter(|runtime| runtime.feature == routing::Feature::Stt)
        .filter_map(stt_runtime_path)
        .any(|candidate| candidate == path)
}

/// Catalog entry for a dictation runtime directory. A copy downloaded before
/// the app bundled that runtime still counts.
pub(crate) fn stt_runtime_at<'a>(
    registry: &'a routing::Registry,
    path: &Path,
) -> Option<&'a routing::Runtime> {
    let downloads = crate::assets::root();
    registry.runtimes.iter().find(|runtime| {
        runtime.feature == routing::Feature::Stt
            && runtime.asset.as_deref().is_some_and(|asset| {
                crate::assets::directory(asset) == path || downloads.join(asset) == path
            })
    })
}

pub fn dictation_vulkan_adapter(config: &AppConfig, runtime: &Path) -> Option<String> {
    let adapter = config.speech.vulkan_adapter.as_ref()?;
    stt_runtime_at(&routing::registry(), runtime)
        .filter(|entry| entry.backend == "vulkan")
        .map(|_| adapter.clone())
}

fn webgpu_ready(runtime: &routing::Runtime) -> bool {
    webgpu_adapter_inventory(runtime).is_some_and(|adapters| !adapters.is_empty())
}

fn webgpu_adapter_inventory(runtime: &routing::Runtime) -> Option<Vec<Value>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let asset = runtime.asset.as_deref()?;
    let directory = crate::assets::directory(asset);
    #[cfg(target_os = "android")]
    let executable = reader_core::phone::native()?.join("libsmalltalkai-ocr.so");
    #[cfg(not(target_os = "android"))]
    let executable = std::env::current_exe().ok().and_then(|path| {
        path.parent()
            .map(|parent| parent.join(format!("smalltalkai-ocr{}", std::env::consts::EXE_SUFFIX)))
    })?;
    let mut command = Command::new(executable);
    command
        .arg("--probe-webgpu")
        .arg("--runtime-dir")
        .arg(&directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    reader_core::native_paths::configure_worker_libraries(&mut command, &directory).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let output = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(128 * 1024).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return serde_json::from_slice(&output.join().ok()?.ok()?).ok();
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = output.join();
                return None;
            }
        }
    }
}

pub fn scan_webgpu_adapters() -> Vec<Value> {
    let registry = routing::registry();
    registry
        .runtimes
        .iter()
        .find(|entry| {
            entry.id == "sherpa-webgpu" && routing::runtime_installed(entry, &crate::assets::root())
        })
        .and_then(webgpu_adapter_inventory)
        .map(|found| {
            let real: Vec<_> = crate::infer::parakeet_native::vulkan_adapters()
                .iter()
                .map(|card| (u64::from(card.vendor_id), u64::from(card.device_id)))
                .collect();
            each_card_once(found, &real)
        })
        .unwrap_or_default()
}

/// Windows lists a card again for a virtual screen that is drawn on it. It stays in the list as
/// often as it is in the computer, which `real` tells by vendor and device.
fn each_card_once(found: Vec<Value>, real: &[(u64, u64)]) -> Vec<Value> {
    let mut kept: Vec<Value> = Vec::new();
    for card in found {
        let same = |other: &Value| {
            ["vendor_id", "device_id", "name"]
                .iter()
                .all(|key| other[*key] == card[*key])
        };
        let id = (card["vendor_id"].as_u64(), card["device_id"].as_u64());
        let there = real
            .iter()
            .filter(|(vendor, device)| id == (Some(*vendor), Some(*device)))
            .count();
        if kept.iter().filter(|other| same(other)).count() < there.max(1) {
            kept.push(card);
        }
    }
    kept
}

/// What the engines on this computer can use.
struct Fit {
    /// The folder of the Vulkan engine for dictation, when there is a graphics card for it.
    vulkan: Option<Option<PathBuf>>,
    /// Reading aloud works on the graphics card.
    webgpu: bool,
}
/// Picks the graphics card for speech, once per computer and before the first model is used: voices
/// and dictation are faster there and leave the CPU free. Text in pictures stays on the
/// processor, which is as quick for one picture and needs no video memory.
pub(crate) fn fit_computer() -> anyhow::Result<()> {
    if AppConfig::load()?.general.fitted {
        return Ok(());
    }
    // A phone's processor is the better choice for all of it.
    let fit = if cfg!(target_os = "android") {
        Fit {
            vulkan: None,
            webgpu: false,
        }
    } else {
        let registry = routing::registry();
        let root = crate::assets::root();
        let available = |id| {
            registry
                .runtimes
                .iter()
                .find(|runtime| runtime.id == id && routing::runtime_installed(runtime, &root))
        };
        let dedicated = crate::infer::parakeet_native::vulkan_adapters()
            .iter()
            .any(|adapter| adapter.kind == 1);
        let vulkan = available("parakeet-vulkan").and_then(stt_runtime_path);
        let any = vulkan.is_some() || available("crispasr-vulkan").is_some();
        Fit {
            vulkan: (dedicated && any).then_some(vulkan),
            webgpu: available("sherpa-webgpu").is_some_and(webgpu_ready),
        }
    };
    AppConfig::update(|app| {
        if std::mem::replace(&mut app.general.fitted, true) {
            return Ok(());
        }
        // An X11 desktop has no shortcut portal.
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "x11") {
            app.general.linux_hotkey_backend = crate::config::LinuxHotkeyBackend::X11;
        }
        if !cfg!(target_os = "android") {
            fit.apply(app);
        }
        Ok(())
    })
}
impl Fit {
    fn apply(self, app: &mut AppConfig) {
        use routing::{Device, Feature};
        if let Some(folder) = self.vulkan {
            app.speech.inference_device = crate::config::InferenceDevice::Gpu;
            if let Some(path) = folder {
                app.speech.runtime_dir = path.to_string_lossy().into_owned();
            }
        }
        let reader = &mut app.reading;
        for (feature, selection, cpu_id) in [
            (Feature::Tts, &mut reader.speech.selection, "sherpa-cpu"),
            (Feature::Ocr, &mut reader.ocr.selection, "paddle-cpu"),
        ] {
            let binding = &mut selection.single;
            if binding.runtime.as_deref().is_some_and(|id| id != cpu_id) {
                continue;
            }
            let webgpu = feature == Feature::Tts && self.webgpu;
            binding.runtime = Some(if webgpu { "sherpa-webgpu" } else { cpu_id }.into());
            binding.device = if webgpu { Device::Gpu } else { Device::Cpu };
        }
    }
}
pub fn stt_runtime(config: &AppConfig, language: &str) -> Option<PathBuf> {
    let language_runtime = config
        .speech
        .language_runtimes
        .get(language)
        .and_then(Option::as_ref);
    if let (ModelSelectionMode::FollowKeyboard, Some(id)) =
        (config.speech.selection_mode, language_runtime)
    {
        let runtime = routing::registry()
            .runtimes
            .into_iter()
            .find(|runtime| runtime.id == *id && runtime.feature == routing::Feature::Stt)?;
        return stt_runtime_path(&runtime);
    }
    if config.speech.runtime_dir.is_empty() {
        return routing::bundled_default(routing::Feature::Stt)
            .as_ref()
            .and_then(stt_runtime_path);
    }
    Some(config.parakeet_runtime_dir_path())
}

pub fn choose_runtime(id: &str) -> anyhow::Result<bool> {
    use anyhow::Context;
    let registry = routing::registry();
    let runtime = registry
        .runtimes
        .iter()
        .find(|runtime| runtime.id == id)
        .context("Unknown runtime")?;
    let root = crate::assets::root();
    anyhow::ensure!(
        routing::runtime_installed(runtime, &root),
        "Runtime is not installed"
    );
    if uses_shared_nvidia(runtime) {
        let assets = crate::assets::catalog();
        anyhow::ensure!(
            assets
                .iter()
                .any(|asset| asset.id == crate::assets::NVIDIA_RUNTIME
                    && crate::assets::installed_at(&root, asset)),
            "Install the shared NVIDIA runtime first"
        );
    }
    if runtime.feature == routing::Feature::Stt {
        let path = stt_runtime_path(runtime).context("Runtime has no directory")?;
        AppConfig::update(|config| {
            config.speech.runtime_dir = path.to_string_lossy().into_owned();
            let device = if runtime.backend == "cpu" {
                crate::config::InferenceDevice::Cpu
            } else {
                crate::config::InferenceDevice::Gpu
            };
            config.speech.inference_device = device;
            for language in config
                .speech
                .language_models
                .keys()
                .cloned()
                .collect::<Vec<_>>()
            {
                config
                    .speech
                    .language_runtimes
                    .insert(language.clone(), Some(id.into()));
                config
                    .speech
                    .language_devices
                    .insert(language.clone(), device);
            }
            Ok(())
        })?;
        return Ok(true);
    }
    AppConfig::update(|config| {
        let config = &mut config.reading;
        let bindings = config
            .selections_mut()
            .filter(|(feature, _)| *feature == runtime.feature)
            .flat_map(|(_, selection)| {
                std::iter::once(&mut selection.single).chain(selection.languages.values_mut())
            });
        for binding in bindings {
            if let Some(model) = registry
                .models
                .iter()
                .find(|model| Some(&model.id) == binding.model.as_ref())
            {
                anyhow::ensure!(
                    model.engine == runtime.engine,
                    "Model and runtime use different engines"
                );
            }
            let device = if runtime.backend == "cpu" {
                routing::Device::Cpu
            } else {
                routing::Device::Gpu
            };
            if binding.runtime.as_deref() == Some(id) && binding.device == device {
                continue;
            }
            binding.runtime = Some(id.into());
            binding.device = device;
            binding.webgpu_adapter = None;
        }
        Ok(false)
    })
}
pub fn runtime_ready(path: Option<&std::path::Path>) -> bool {
    if cfg!(target_os = "android") {
        return true;
    }
    path.is_some_and(|path| {
        crate::infer::crispasr::library_path(path).is_file()
            || crate::config::parakeet_native_library_candidates(path)
                .iter()
                .any(|p| p.is_file())
    })
}

pub fn stt_runtime_for_model(config: &AppConfig, language: &str, model: &Path) -> Option<PathBuf> {
    let engine = crate::models::model_engine(&config.speech, model);
    let registry = routing::registry();
    let selected = stt_runtime(config, language);
    let selected_runtime = selected
        .as_deref()
        .and_then(|path| stt_runtime_at(&registry, path));
    if let Some(path) = &selected {
        let selected_engine = selected_runtime.map_or_else(
            || {
                if crate::infer::crispasr::library_path(path).is_file() {
                    "crispasr"
                } else {
                    "parakeet"
                }
            },
            |runtime| runtime.engine.as_str(),
        );
        if selected_engine == engine {
            return selected;
        }
    }
    // The saved runtime belongs to another engine: stay on the same device.
    let backend = selected_runtime.map(|runtime| runtime.backend.as_str());
    best_stt_runtime(&registry, engine, stt_device(config, language), backend)
        .and_then(stt_runtime_path)
}

fn best_stt_runtime<'a>(
    registry: &'a routing::Registry,
    engine: &str,
    device: crate::config::InferenceDevice,
    backend: Option<&str>,
) -> Option<&'a routing::Runtime> {
    let root = crate::assets::root();
    registry
        .runtimes
        .iter()
        .filter(|runtime| {
            runtime.feature == routing::Feature::Stt
                && runtime.engine == engine
                && routing::runtime_installed(runtime, &root)
        })
        .min_by_key(|runtime| backend_rank(&runtime.backend, device, backend))
}

/// The folder of the engine that subtitles run on, and the graphics card for it.
pub fn subtitles_runtime(
    config: &AppConfig,
    subtitles: &crate::config::SubtitlesConfig,
) -> Option<(PathBuf, Option<String>)> {
    let model = crate::subtitles::model(subtitles);
    let registry = routing::registry();
    let engine = crate::models::model_engine(&config.speech, &config.model_dir_path().join(model));
    let wanted = subtitles.runtime.as_deref();
    let runtime = registry
        .runtimes
        .iter()
        .find(|runtime| {
            wanted == Some(&runtime.id)
                && runtime.engine == engine
                && routing::runtime_installed(runtime, &crate::assets::root())
        })
        .or_else(|| best_stt_runtime(&registry, engine, subtitles.device, None))?;
    let card = subtitles
        .graphics_card
        .clone()
        .filter(|_| runtime.backend == "vulkan");
    Some((stt_runtime_path(runtime)?, card))
}

fn stt_device(config: &AppConfig, language: &str) -> crate::config::InferenceDevice {
    match config.speech.selection_mode {
        ModelSelectionMode::FollowKeyboard => config
            .speech
            .language_devices
            .get(language)
            .copied()
            .unwrap_or(config.speech.inference_device),
        ModelSelectionMode::SingleModel => config.speech.inference_device,
    }
}

/// Lower is better. The processor never goes through a GPU runtime while a CPU
/// build exists, and a GPU choice never silently lands on the processor.
fn backend_rank(
    backend: &str,
    device: crate::config::InferenceDevice,
    preferred: Option<&str>,
) -> usize {
    let order = if device == crate::config::InferenceDevice::Cpu {
        ["cpu", "vulkan", "cuda"]
    } else {
        if preferred == Some(backend) {
            return 0;
        }
        ["vulkan", "cuda", "cpu"]
    };
    1 + order
        .iter()
        .position(|entry| *entry == backend)
        .unwrap_or(order.len())
}
pub fn requirement_message(
    feature: &str,
    runtime: bool,
    model: bool,
    language: Option<&str>,
) -> String {
    use crate::localization::{current, translate};
    let locale = current();
    let feature = translate(locale, &format!("module.{feature}"), &[]);
    let runtime = translate(
        locale,
        if runtime {
            "module.ready"
        } else {
            "module.missing"
        },
        &[],
    );
    let model = translate(
        locale,
        if model {
            "module.ready"
        } else {
            "module.missing"
        },
        &[],
    );
    translate(
        locale,
        "module.requirements",
        &[
            ("feature", feature.as_str()),
            ("runtime", runtime.as_str()),
            ("model", model.as_str()),
            ("language", language.unwrap_or("")),
        ],
    )
}
// Driver and GPU capability are necessary signals, not proof that CUDA will load.
fn nvidia_cuda12_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(detect_nvidia_cuda12)
}

// A 12.8-era driver handles PTX on both platforms. Linux includes native
// Pascal kernels, which also passed with the older 550 driver on the GTX 1070.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn cuda12_compatible_devices(output: &str, windows: bool) -> bool {
    let minimum_driver = if windows { (570, 65, 0) } else { (570, 26, 0) };
    output.lines().any(|line| {
        let Some((driver, capability)) = line.split_once(',') else {
            return false;
        };
        let mut driver = driver.trim().split('.').map(str::parse::<u32>);
        let version = match (driver.next(), driver.next(), driver.next().transpose()) {
            (Some(Ok(major)), Some(Ok(minor)), Ok(patch)) => (major, minor, patch.unwrap_or(0)),
            _ => return false,
        };
        let Some((major, minor)) = capability.trim().split_once('.') else {
            return false;
        };
        let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else {
            return false;
        };
        let capability = (major, minor);
        let tested_pascal_driver = !windows && capability == (6, 1) && version >= (550, 163, 1);
        capability >= (6, 1) && (version >= minimum_driver || tested_pascal_driver)
    })
}
fn detect_nvidia_cuda12() -> bool {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut command = Command::new("nvidia-smi");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        command
            .args([
                "--query-gpu=driver_version,compute_cap",
                "--format=csv,noheader,nounits",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .is_some_and(|mut child| {
                let deadline = Instant::now() + Duration::from_millis(500);
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) if status.success() => {
                            let mut output = String::new();
                            break child.stdout.take().is_some_and(|out| {
                                out.take(65536).read_to_string(&mut output).is_ok()
                                    && cuda12_compatible_devices(&output, cfg!(windows))
                            });
                        }
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break false;
                        }
                    }
                }
            })
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}
fn uses_shared_nvidia(runtime: &routing::Runtime) -> bool {
    runtime.backend == "cuda"
}

fn runtime_recommendation(id: &str, nvidia_cuda12: bool) -> Option<&'static str> {
    match id {
        "parakeet-vulkan" => Some("vulkan_cpu_gpu"),
        "sherpa-webgpu" | "paddle-webgpu" => Some("webgpu"),
        "sherpa-cuda" if nvidia_cuda12 => Some("nvidia_driver_detected"),
        "sherpa-cpu" if !nvidia_cuda12 => Some("cpu_voice"),
        "paddle-cpu" => Some("small_capture_cpu"),
        _ => None,
    }
}

pub fn inventory(config: &AppConfig) -> Value {
    let registry = routing::registry();
    let reader = crate::reader::load().ok();
    let nvidia_cuda12 = nvidia_cuda12_available();
    let runtimes=registry.runtimes.iter().map(|runtime| {
        let directory=runtime.asset.as_ref().map(|id|crate::assets::directory(id));
        let installed=reader_core::routing::runtime_installed(runtime,&crate::assets::root());
        let bundled=runtime.asset.as_deref().is_some_and(|id|routing::bundled_asset(id).is_some());
        let default = bundled && matches!(runtime.id.as_str(), "parakeet-vulkan" | "sherpa-cpu" | "paddle-cpu");
        let selected = match runtime.feature {
            routing::Feature::Stt => directory.as_ref().is_some_and(|path| Some(path) == stt_runtime(config, "").as_ref()),
            routing::Feature::Tts => reader.as_ref().and_then(|config| config.speech.selection.single.runtime.as_deref()) == Some(runtime.id.as_str()),
            routing::Feature::Ocr => reader.as_ref().and_then(|config| config.ocr.selection.single.runtime.as_deref()) == Some(runtime.id.as_str()),
        };
        let action_asset = if uses_shared_nvidia(runtime) { Some(crate::assets::NVIDIA_RUNTIME) } else { runtime.asset.as_deref() };
        let recommendation = runtime_recommendation(&runtime.id, nvidia_cuda12);
        json!({"id":runtime.id,"feature":runtime.feature,"engine":runtime.engine,"backend":runtime.backend,"label":runtime.label,"installed":installed,"bundled":bundled,"default":default,"selected":selected,"directory":directory,"asset":runtime.asset,"action_asset":action_asset,"recommended":recommendation.is_some(),"recommendation":recommendation})
    }).collect::<Vec<_>>();
    let mut models = registry
        .models
        .iter()
        .map(|model| {
            let recommendation = crate::models::recommendation(&model.id);
            json!({
                "id": model.id,
                "feature": model.feature,
                "engine": model.engine,
                "label": model.label,
                "languages": model.languages,
                "installed": routing::asset_installed(&model.asset, &crate::assets::root()),
                "asset": if model.own { &model.id } else { &model.asset },
                "own": model.own,
                "voices": model.voices,
                "speakers": routing_speakers(&model.id),
                "private_only": model.private_only,
                "recommended": recommendation.is_some(),
                "recommendation": recommendation,
                "size_mb": if model.own {
                    crate::own_models::size_mb(Path::new(&model.asset))
                } else {
                    crate::assets::download_mb(&model.asset)
                },
            })
        })
        .collect::<Vec<_>>();
    models.extend(
        crate::models::catalog_for_config(config)
            .iter()
            .map(|model| {
                let languages = model
                    .languages
                    .iter()
                    .filter_map(|label| {
                        label
                            .rsplit_once('(')
                            .map(|(_, id)| id.trim_end_matches(')').to_owned())
                    })
                    .collect::<Vec<_>>();
                json!({
                    "id": model.file,
                    "feature": "stt",
                    "engine": crate::models::model_engine(
                        &config.speech,
                        &config.model_dir_path().join(&model.file),
                    ),
                    "label": if model.own {
                        model.family.clone()
                    } else {
                        format!("{} · {}", model.family, model.quant)
                    },
                    "own": model.own,
                    "languages": languages,
                    "installed": model.installed,
                    "recommended": model.recommended,
                    "recommendation": crate::models::recommendation(&model.file),
                    "asset": null,
                    "size_mb": model.size_mb,
                })
            }),
    );
    json!({"runtimes":runtimes,"models":models,"vulkan_adapters":crate::infer::parakeet_native::vulkan_adapters(),"cpu_name":cpu_name()})
}

/// Accent and more about the speakers that our list has by name.
fn routing_speakers(model: &str) -> Value {
    json!(reader_core::speakers::of(model).unwrap_or_default())
}

/// Processor model as people know it, such as "Intel Core i7-12700H".
pub fn cpu_name() -> Option<String> {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        const BRAND: std::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;
        // CPUID exists on every x86-64 processor; the first leaf reports the last.
        #[allow(unused_unsafe)]
        let bytes = unsafe {
            if __cpuid(0x8000_0000).eax < *BRAND.end() {
                return None;
            }
            BRAND
                .map(__cpuid)
                .flat_map(|part| [part.eax, part.ebx, part.ecx, part.edx])
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        };
        short_cpu_name(&String::from_utf8_lossy(&bytes))
    }
    #[cfg(target_os = "android")]
    {
        let read = |name: &std::ffi::CStr| {
            unsafe extern "C" {
                fn __system_property_get(
                    name: *const std::ffi::c_char,
                    value: *mut std::ffi::c_char,
                ) -> i32;
            }
            // Android's own limit for a value, with the zero at its end.
            let mut value = [0u8; 92];
            // SAFETY: The name ends with a zero and the buffer has the size Android asks for.
            let length = unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr().cast()) };
            String::from_utf8_lossy(&value[..length.clamp(0, 91) as usize])
                .trim()
                .to_owned()
        };
        phone_chip(&read(c"ro.soc.manufacturer"), &read(c"ro.soc.model"))
    }
    #[cfg(not(any(target_arch = "x86_64", target_os = "android")))]
    None
}

/// Phones only know the number of their chip. These are the names people know from the box.
#[cfg(any(target_os = "android", test))]
fn phone_chip(maker: &str, model: &str) -> Option<String> {
    const NAMES: &[(&str, &str)] = &[
        ("SM8850", "Snapdragon 8 Elite Gen 5"),
        ("SM8750", "Snapdragon 8 Elite"),
        ("SM8735", "Snapdragon 8s Gen 4"),
        ("SM8650", "Snapdragon 8 Gen 3"),
        ("SM8635", "Snapdragon 8s Gen 3"),
        ("SM8550", "Snapdragon 8 Gen 2"),
        ("SM8475", "Snapdragon 8+ Gen 1"),
        ("SM8450", "Snapdragon 8 Gen 1"),
        ("SM8350", "Snapdragon 888"),
        ("SM8250", "Snapdragon 865"),
        ("SM8150", "Snapdragon 855"),
        ("SM7675", "Snapdragon 7+ Gen 3"),
        ("SM7550", "Snapdragon 7 Gen 3"),
        ("SM7475", "Snapdragon 7+ Gen 2"),
        ("SM7450", "Snapdragon 7 Gen 1"),
        ("SM7325", "Snapdragon 778G"),
        ("SM7250", "Snapdragon 765G"),
        ("SM6450", "Snapdragon 6 Gen 1"),
        ("SM6375", "Snapdragon 695"),
        ("SM6225", "Snapdragon 680"),
        ("MT6991", "Dimensity 9400"),
        ("MT6989", "Dimensity 9300"),
        ("MT6985", "Dimensity 9200"),
        ("MT6983", "Dimensity 9000"),
        ("MT6897", "Dimensity 8300"),
        ("MT6896", "Dimensity 8200"),
        ("MT6895", "Dimensity 8100"),
        ("S5E9955", "Exynos 2500"),
        ("S5E9945", "Exynos 2400"),
        ("S5E9925", "Exynos 2200"),
        ("S5E8845", "Exynos 1480"),
        ("S5E8835", "Exynos 1380"),
        ("S5E8825", "Exynos 1280"),
    ];
    let number = model.to_uppercase();
    if let Some((_, name)) = NAMES.iter().find(|(start, _)| number.starts_with(start)) {
        return Some((*name).to_owned());
    }
    // An emulator says AOSP, and older phones say nothing.
    let maker = match maker {
        "" | "AOSP" | "unknown" => return None,
        "QTI" => "Qualcomm",
        maker => maker,
    };
    (!model.is_empty()).then(|| format!("{maker} {model}"))
}

#[cfg(any(target_arch = "x86_64", test))]
fn short_cpu_name(brand: &str) -> Option<String> {
    let name = brand
        .trim_matches(['\0', ' '])
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    let name = name.split(" with ").next()?.split('@').next()?;
    let words = name
        .split_whitespace()
        .filter(|word| !matches!(*word, "CPU" | "Processor") && !word.ends_with("-Core"))
        .collect::<Vec<_>>();
    let words = match words.as_slice() {
        [generation, "Gen", rest @ ..] if generation.starts_with(|c: char| c.is_ascii_digit()) => {
            rest
        }
        words => words,
    };
    (!words.is_empty()).then(|| words.join(" "))
}

/// Immutable snapshot used by completion-only automatic assignment.
#[derive(Clone)]
pub struct AutoInventory {
    pub registry: routing::Registry,
    pub installed: std::collections::BTreeSet<String>,
    pub stt_models: Vec<crate::models::ModelSpec>,
    pub nvidia_cuda12: bool,
}

impl AutoInventory {
    pub fn capture(config: &AppConfig) -> Self {
        let registry = routing::registry();
        let mut installed = std::collections::BTreeSet::new();
        for asset in crate::assets::catalog() {
            if crate::assets::installed_at(&crate::assets::root(), &asset)
                || routing::bundled_asset(&asset.id).is_some()
            {
                installed.insert(asset.id);
            }
        }
        #[cfg(target_os = "android")]
        installed.extend(registry.runtimes.iter().filter_map(|r| r.asset.clone()));
        Self {
            registry,
            installed,
            stt_models: crate::models::installed_models(config),
            nvidia_cuda12: nvidia_cuda12_available(),
        }
    }
    fn has_runtime(&self, runtime: &routing::Runtime) -> bool {
        runtime.asset.as_ref().map_or_else(
            || self.installed.contains(&runtime.id),
            |asset| self.installed.contains(asset),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoChanges {
    pub stt: bool,
    pub reader: bool,
}

/// Apply only after a user-requested download completed successfully.
pub fn auto_select(
    stt: &mut AppConfig,
    reader: &mut reader_core::AppConfig,
    completed: &str,
    languages: &[String],
    inventory: &AutoInventory,
) -> AutoChanges {
    let mut result = AutoChanges::default();
    let speech_event = inventory
        .stt_models
        .iter()
        .any(|model| model.file == completed)
        || inventory.registry.runtimes.iter().any(|runtime| {
            runtime.feature == routing::Feature::Stt
                && (runtime.asset.as_deref() == Some(completed)
                    || (runtime.asset.is_none() && runtime.id == completed))
        });
    if speech_event {
        result.stt = auto_select_stt(stt, completed, languages, inventory);
    }
    for (feature, selection) in reader.selections_mut() {
        let relevant = inventory.registry.runtimes.iter().any(|runtime| {
            runtime.feature == feature && runtime.asset.as_deref() == Some(completed)
        }) || inventory
            .registry
            .models
            .iter()
            .any(|model| model.feature == feature && model.asset == completed);
        if !relevant {
            continue;
        }
        result.reader |= auto_select_reader(selection, feature, completed, languages, inventory);
    }
    result
}

/// Uses a finished download wherever nothing usable was chosen yet.
pub fn persist_auto_select(completed: &str) -> anyhow::Result<AutoChanges> {
    // A model can arrive before the first start is answered, or without it.
    fit_computer()?;
    if completed == crate::assets::NVIDIA_RUNTIME {
        let own = crate::cuda::BuiltIn::here();
        return AppConfig::update(|config| Ok(crate::cuda::use_everywhere(config, Some(&own))));
    }
    let languages = crate::capture::input_language::keyboard_languages()
        .languages
        .into_iter()
        .map(|language| language.id)
        .collect::<Vec<_>>();
    AppConfig::update(|config| {
        let inventory = AutoInventory::capture(config);
        let mut reading = std::mem::take(&mut config.reading);
        let changes = auto_select(config, &mut reading, completed, &languages, &inventory);
        config.reading = reading;
        Ok(changes)
    })
}

fn crispasr_device(runtime: &routing::Runtime) -> crate::config::InferenceDevice {
    if runtime.backend == "cpu" {
        crate::config::InferenceDevice::Cpu
    } else {
        crate::config::InferenceDevice::Gpu
    }
}

fn auto_select_stt(
    config: &mut AppConfig,
    completed: &str,
    languages: &[String],
    inventory: &AutoInventory,
) -> bool {
    let mut runtimes: Vec<_> = inventory
        .registry
        .runtimes
        .iter()
        .filter(|r| r.feature == routing::Feature::Stt && inventory.has_runtime(r))
        .collect();
    let device = config.speech.inference_device;
    runtimes.sort_by_key(|r| {
        (
            r.asset.as_deref() != Some(completed),
            backend_rank(&r.backend, device, None),
        )
    });
    let mut models: Vec<_> = inventory
        .stt_models
        .iter()
        .filter(|m| m.installed && !m.languages.is_empty())
        .collect();
    models.sort_by_key(|m| {
        (
            m.file != completed,
            m.file != crate::models::DEFAULT_RECOMMENDED_MODEL,
            !m.recommended,
        )
    });
    let folder = config.model_dir_path();
    let engines: std::collections::BTreeMap<String, &str> = models
        .iter()
        .map(|model| {
            let engine = crate::models::model_engine(&config.speech, &folder.join(&model.file));
            (model.file.clone(), engine)
        })
        .collect();
    let compatible = |runtime: &routing::Runtime, model: &crate::models::ModelSpec| {
        runtime.engine == engines[&model.file]
    };
    let mut changed = false;
    if config.speech.selection_mode == ModelSelectionMode::SingleModel {
        let pair = models.iter().find_map(|model| {
            if config
                .speech
                .single_model_filename
                .as_ref()
                .is_some_and(|existing| existing != &model.file)
            {
                return None;
            }
            runtimes
                .iter()
                .find(|runtime| {
                    compatible(runtime, model)
                        && (config.speech.runtime_dir.is_empty()
                            || stt_runtime_path(runtime)
                                .is_some_and(|path| config.parakeet_runtime_dir_path() == path)
                            || (engines[&model.file] == "crispasr"
                                && config.speech.single_model_filename.is_none()
                                && routing::bundled_default(routing::Feature::Stt)
                                    .as_ref()
                                    .and_then(stt_runtime_path)
                                    .as_ref()
                                    == Some(&config.parakeet_runtime_dir_path())))
                })
                .map(|runtime| (*runtime, *model))
        });
        if let Some((runtime, model)) = pair {
            if config.speech.single_model_filename.is_none() {
                config.speech.single_model_filename = Some(model.file.clone());
                changed = true;
            }
            if let Some(path) = stt_runtime_path(runtime).filter(|path| {
                config.speech.runtime_dir.is_empty() || config.parakeet_runtime_dir_path() != *path
            }) {
                config.speech.runtime_dir = path.to_string_lossy().into_owned();
                if runtime.engine == "crispasr" {
                    config.speech.inference_device = crispasr_device(runtime);
                }
                changed = true;
            }
        }
    } else {
        for language in languages {
            let pair = models.iter().find_map(|model| {
                if config
                    .speech
                    .language_models
                    .get(language)
                    .and_then(Option::as_ref)
                    .is_some_and(|existing| existing != &model.file)
                    || !model.languages.iter().any(|label| {
                        label
                            .rsplit_once('(')
                            .is_some_and(|(_, id)| id.trim_end_matches(')') == language)
                    })
                {
                    return None;
                }
                runtimes
                    .iter()
                    .find(|runtime| {
                        compatible(runtime, model)
                            && config
                                .speech
                                .language_runtimes
                                .get(language)
                                .and_then(Option::as_ref)
                                .map_or_else(
                                    || {
                                        (runtime.engine == "crispasr"
                                            && config
                                                .speech
                                                .language_models
                                                .get(language)
                                                .is_none_or(Option::is_none))
                                            || config.speech.runtime_dir.is_empty()
                                            || stt_runtime_path(runtime).is_some_and(|path| {
                                                config.parakeet_runtime_dir_path() == path
                                            })
                                    },
                                    |existing| existing == &runtime.id,
                                )
                    })
                    .map(|runtime| (*runtime, *model))
            });
            if let Some((runtime, model)) = pair {
                if config
                    .speech
                    .language_models
                    .get(language)
                    .is_none_or(Option::is_none)
                {
                    config
                        .speech
                        .language_models
                        .insert(language.clone(), Some(model.file.clone()));
                    changed = true;
                }
                if config
                    .speech
                    .language_runtimes
                    .get(language)
                    .is_none_or(Option::is_none)
                {
                    config
                        .speech
                        .language_runtimes
                        .insert(language.clone(), Some(runtime.id.clone()));
                    if runtime.engine == "crispasr" {
                        config
                            .speech
                            .language_devices
                            .insert(language.clone(), crispasr_device(runtime));
                    }
                    changed = true;
                }
            }
        }
    }
    changed
}

fn auto_select_reader(
    selection: &mut routing::Selection,
    feature: routing::Feature,
    completed: &str,
    languages: &[String],
    inventory: &AutoInventory,
) -> bool {
    let mut changed = false;
    match selection.mode {
        routing::SelectionMode::SingleModel => {
            changed |=
                fill_reader_binding(&mut selection.single, feature, None, completed, inventory)
        }
        routing::SelectionMode::FollowKeyboard | routing::SelectionMode::AutoDetect => {
            let mut targets: std::collections::BTreeSet<String> =
                languages.iter().map(|l| routing::primary(l)).collect();
            targets.extend(selection.languages.keys().cloned());
            for language in targets {
                let mut binding =
                    selection
                        .languages
                        .get(&language)
                        .cloned()
                        .unwrap_or_else(|| routing::Binding {
                            runtime: selection.single.runtime.clone(),
                            device: selection.single.device,
                            ..Default::default()
                        });
                if fill_reader_binding(&mut binding, feature, Some(&language), completed, inventory)
                {
                    selection.languages.insert(language, binding);
                    changed = true;
                }
            }
        }
    }
    changed
}

fn fill_reader_binding(
    binding: &mut routing::Binding,
    feature: routing::Feature,
    language: Option<&str>,
    completed: &str,
    inventory: &AutoInventory,
) -> bool {
    // The first start picks an engine before there is a model. It is only a wish: a model that needs another one gets it.
    let wish = binding
        .runtime
        .clone()
        .filter(|_| binding.model.is_none() && feature == routing::Feature::Tts);
    let wished = |runtime: &routing::Runtime| wish.as_deref() == Some(runtime.id.as_str());
    let mut runtimes: Vec<_> = inventory
        .registry
        .runtimes
        .iter()
        .filter(|runtime| {
            runtime.feature == feature
                && inventory.has_runtime(runtime)
                && (wish.is_some()
                    || binding.runtime.as_ref().is_none_or(|id| id == &runtime.id)
                        && (binding.device != routing::Device::Gpu || runtime.backend != "cpu"))
        })
        .collect();
    runtimes.sort_by_key(|runtime| {
        (
            wish.is_some() && !wished(runtime),
            runtime.asset.as_deref() != Some(completed),
            runtime_recommendation(&runtime.id, inventory.nvidia_cuda12).is_none(),
        )
    });
    let mut models: Vec<_> = inventory
        .registry
        .models
        .iter()
        .filter(|model| {
            model.feature == feature
                && inventory.installed.contains(&model.asset)
                && binding.model.as_ref().is_none_or(|id| id == &model.id)
                && language.is_none_or(|language| {
                    model.languages.is_empty() || model.languages.iter().any(|l| l == language)
                })
        })
        .collect();
    models.sort_by_key(|model| {
        (
            model.asset != completed,
            // With several installed, take the better one over the small one.
            match crate::models::recommendation(&model.id) {
                Some("small" | "multilingual") => 1,
                Some(_) => 0,
                None => 2,
            },
        )
    });
    let mut pairs: Vec<_> = runtimes
        .iter()
        .flat_map(|runtime| models.iter().map(move |model| (*runtime, *model)))
        .filter(|(runtime, model)| runtime.engine == model.engine)
        .collect();
    // What was just downloaded is what the user wants to hear, whichever engine it needs.
    pairs.sort_by_key(|(_, model)| model.asset != completed);
    for (runtime, model) in pairs {
        let mut candidate = binding.clone();
        if candidate.runtime.is_none() || wish.is_some() && !wished(runtime) {
            candidate.runtime = Some(runtime.id.clone());
        }
        if wish.is_some() && !wished(runtime) {
            candidate.device = if runtime.backend == "cpu" {
                routing::Device::Cpu
            } else {
                routing::Device::Gpu
            };
        }
        if candidate.model.is_none() {
            candidate.model = Some(model.id.clone());
        }
        let test = routing::Selection {
            single: candidate.clone(),
            ..Default::default()
        };
        if test.validate(feature).is_ok() && candidate != *binding {
            *binding = candidate;
            return true;
        }
    }
    false
}

pub fn keyboard_fallback<'a>(config: &'a AppConfig, requested: &str) -> Option<&'a str> {
    use crate::config::{ModelSelectionMode, SpeechProvider};
    let fallback = config.speech.fallback_language.as_deref()?;
    if config.speech.selection_mode != ModelSelectionMode::FollowKeyboard
        || fallback == requested
        || config.speech.provider_for(requested) != SpeechProvider::Local
        || stt_model_ready(config, requested)
    {
        return None;
    }
    (config.speech.provider_for(fallback) == SpeechProvider::RemoteOpenAiCompatible
        || stt_model_ready(config, fallback))
    .then_some(fallback)
}

pub fn stt_model_ready(config: &AppConfig, language: &str) -> bool {
    let Some(path) = config.model_path_for(language).filter(|p| p.is_file()) else {
        return false;
    };
    if config.speech.selection_mode == ModelSelectionMode::SingleModel {
        return true;
    }
    crate::models::catalog_for_config(config)
        .iter()
        .find(|model| {
            path.file_name()
                .is_some_and(|name| name == model.file.as_str())
        })
        .is_none_or(|model| {
            model.languages.is_empty()
                || model.languages.iter().any(|label| {
                    label
                        .rsplit_once('(')
                        .is_some_and(|(_, id)| id.trim_end_matches(')') == language)
                })
        })
}

#[cfg(test)]
mod recommendation_tests {
    use super::*;

    #[test]
    fn every_catalog_model_states_its_download_size() {
        for model in routing::registry().models {
            assert!(crate::assets::download_mb(&model.asset) > 0, "{}", model.id);
        }
        for model in crate::models::catalog() {
            assert!(model.size_mb > 0, "{}", model.file);
        }
    }

    #[test]
    fn keyboard_fallback_requires_an_usable_assignment_and_keeps_available_languages() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = dir.path().display().to_string();
        config.speech.selection_mode = crate::config::ModelSelectionMode::FollowKeyboard;
        config.speech.fallback_language = Some("en".into());
        let model = crate::models::DEFAULT_RECOMMENDED_MODEL;
        for id in ["en", "ar"] {
            config
                .speech
                .language_models
                .insert(id.into(), Some(model.into()));
        }
        assert_eq!(keyboard_fallback(&config, "ru"), None);
        std::fs::write(dir.path().join(model), []).unwrap();
        assert_eq!(keyboard_fallback(&config, "ru"), Some("en"));
        assert_eq!(keyboard_fallback(&config, "ar"), None);
        config.speech.selection_mode = crate::config::ModelSelectionMode::SingleModel;
        assert_eq!(keyboard_fallback(&config, "ru"), None);
    }

    const VULKAN_ASSET: &str = if cfg!(windows) {
        "parakeet-vulkan-windows"
    } else {
        "parakeet-vulkan"
    };

    fn inventory_fixture() -> AutoInventory {
        let mut stt_models = crate::models::catalog();
        for model in &mut stt_models {
            model.installed = model.file == "tdt_ctc-110m-q8_0.gguf"
                || model.file == "nemotron-3.5-asr-streaming-0.6b-q4_k.gguf";
        }
        AutoInventory {
            registry: routing::registry(),
            installed: [
                VULKAN_ASSET,
                if cfg!(windows) {
                    "sherpa-cpu-windows"
                } else {
                    "sherpa-cpu"
                },
                "kokoro",
                "supertonic3",
                "paddle-ar-en",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            stt_models,
            nvidia_cuda12: false,
        }
    }

    fn install_runtimes(inventory: &mut AutoInventory, ids: &[&str]) {
        for id in ids {
            let runtime = inventory.registry.runtimes.iter().find(|r| r.id == *id);
            let asset = runtime.unwrap().asset.clone().unwrap();
            inventory.installed.insert(asset);
        }
    }

    #[test]
    fn processor_names_are_short_and_recognizable() {
        for (brand, expected) in [
            (
                "Intel(R) Core(TM) i5-6500 CPU @ 3.20GHz\0\0",
                "Intel Core i5-6500",
            ),
            (
                "12th Gen Intel(R) Core(TM) i7-12700H",
                "Intel Core i7-12700H",
            ),
            (
                "AMD Ryzen 7 5800H with Radeon Graphics         \0",
                "AMD Ryzen 7 5800H",
            ),
            ("AMD Ryzen 5 3600 6-Core Processor", "AMD Ryzen 5 3600"),
        ] {
            assert_eq!(short_cpu_name(brand).as_deref(), Some(expected));
        }
        assert_eq!(short_cpu_name("\0\0  "), None);
    }

    #[test]
    fn phones_show_the_name_people_know() {
        assert_eq!(
            phone_chip("QTI", "SM8550").as_deref(),
            Some("Snapdragon 8 Gen 2")
        );
        assert_eq!(
            phone_chip("QTI", "SM8650-AC").as_deref(),
            Some("Snapdragon 8 Gen 3")
        );
        assert_eq!(
            phone_chip("Samsung", "s5e9945").as_deref(),
            Some("Exynos 2400")
        );
        assert_eq!(
            phone_chip("Google", "Tensor G3").as_deref(),
            Some("Google Tensor G3")
        );
        assert_eq!(phone_chip("QTI", "SM1").as_deref(), Some("Qualcomm SM1"));
        assert_eq!(phone_chip("AOSP", "ranchu"), None);
    }

    #[test]
    fn the_device_decides_the_backend() {
        use crate::config::InferenceDevice::{Cpu, Gpu};
        let best = |device, preferred| {
            ["cuda", "cpu", "vulkan"]
                .into_iter()
                .min_by_key(|backend| backend_rank(backend, device, preferred))
        };
        assert_eq!(best(Cpu, Some("vulkan")), Some("cpu"));
        assert_eq!(best(Gpu, None), Some("vulkan"));
        assert_eq!(best(Gpu, Some("cuda")), Some("cuda"));
    }

    #[test]
    fn cohere_uses_the_saved_device_once_its_runtimes_are_bundled() {
        use crate::config::InferenceDevice;
        let model = crate::models::DEFAULT_RECOMMENDED_MODEL;
        let mut inventory = inventory_fixture();
        install_runtimes(&mut inventory, &["crispasr-cpu", "crispasr-vulkan"]);
        for candidate in &mut inventory.stt_models {
            candidate.installed = candidate.file == model;
        }
        for (device, runtime) in [
            (InferenceDevice::Cpu, "crispasr-cpu"),
            (InferenceDevice::Gpu, "crispasr-vulkan"),
        ] {
            let mut stt = AppConfig::default();
            stt.speech.inference_device = device;
            assert!(auto_select_stt(&mut stt, model, &["en".into()], &inventory));
            assert_eq!(stt.speech.language_runtimes["en"].as_deref(), Some(runtime));
            assert_eq!(stt.speech.language_devices["en"], device);
        }
    }

    /// The first model someone installs runs on the graphics card, for typing and for reading.
    #[test]
    fn a_new_model_uses_the_graphics_card_except_for_pictures() {
        use crate::config::InferenceDevice;
        let model = crate::models::DEFAULT_RECOMMENDED_MODEL;
        let mut inventory = inventory_fixture();
        install_runtimes(
            &mut inventory,
            &["crispasr-cpu", "crispasr-vulkan", "sherpa-webgpu"],
        );
        for candidate in &mut inventory.stt_models {
            candidate.installed = candidate.file == model;
        }
        for card in [true, false] {
            let mut app = AppConfig::default();
            let fit = Fit {
                vulkan: card.then_some(None),
                webgpu: card,
            };
            fit.apply(&mut app);
            let mut reader = std::mem::take(&mut app.reading);
            for done in [model, "supertonic3", "paddle-ar-en"] {
                auto_select(&mut app, &mut reader, done, &["en".into()], &inventory);
            }
            let (typing, reading, device) = if card {
                ("crispasr-vulkan", "sherpa-webgpu", InferenceDevice::Gpu)
            } else {
                ("crispasr-cpu", "sherpa-cpu", InferenceDevice::Cpu)
            };
            assert_eq!(app.speech.language_runtimes["en"].as_deref(), Some(typing));
            assert_eq!(app.speech.language_devices["en"], device);
            let voice = reader.speech.selection.binding(Some("en"));
            assert_eq!(voice.runtime.as_deref(), Some(reading));
            assert_eq!(voice.model.as_deref(), Some("supertonic3"));
            assert_eq!(voice.device == routing::Device::Gpu, card);
            let picture = reader.ocr.selection.binding(Some("en"));
            assert_eq!(picture.runtime.as_deref(), Some("paddle-cpu"));
            assert_eq!(picture.device, routing::Device::Cpu);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_cuda_language_binding_resolves_the_catalog_runtime() {
        let mut config = AppConfig::default();
        config
            .speech
            .language_runtimes
            .insert("en".into(), Some("parakeet-cuda".into()));
        let resolved = stt_runtime(&config, "en").unwrap();
        assert_eq!(resolved, crate::assets::directory("parakeet-cuda-windows"));
        assert_eq!(stt_runtime(&config, "ar"), None);
    }
    #[test]
    fn completion_assigns_a_runtime_for_single_model_mode() {
        let mut stt = AppConfig::default();
        stt.speech.selection_mode = ModelSelectionMode::SingleModel;
        let mut reader = reader_core::AppConfig::default();
        assert!(
            auto_select(
                &mut stt,
                &mut reader,
                VULKAN_ASSET,
                &[],
                &inventory_fixture()
            )
            .stt
        );
        assert!(!stt.speech.runtime_dir.is_empty());
    }
    #[test]
    fn completion_fills_only_compatible_empty_speech_bindings() {
        let inventory = inventory_fixture();
        let mut stt = AppConfig::default();
        let mut reader = reader_core::AppConfig::default();
        let languages = vec!["en".into(), "ar".into()];
        let changed = auto_select(&mut stt, &mut reader, VULKAN_ASSET, &languages, &inventory);
        assert!(changed.stt);
        assert_eq!(
            stt.speech.language_models["en"].as_deref(),
            Some("tdt_ctc-110m-q8_0.gguf")
        );
        assert_eq!(
            stt.speech.language_models["ar"].as_deref(),
            Some("nemotron-3.5-asr-streaming-0.6b-q4_k.gguf")
        );
        stt.speech
            .language_models
            .insert("en".into(), Some("custom.gguf".into()));
        let before = stt.clone();
        auto_select(
            &mut stt,
            &mut reader,
            "tdt_ctc-110m-q8_0.gguf",
            &languages,
            &inventory,
        );
        assert_eq!(stt, before);
    }

    #[test]
    fn cohere_download_prefers_a_compatible_runtime_for_unassigned_languages() {
        let mut inventory = inventory_fixture();
        let model = crate::models::DEFAULT_RECOMMENDED_MODEL;
        inventory
            .stt_models
            .iter_mut()
            .find(|candidate| candidate.file == model)
            .unwrap()
            .installed = true;
        let cpu_asset = inventory
            .registry
            .runtimes
            .iter()
            .find(|runtime| runtime.id == "crispasr-cpu")
            .unwrap()
            .asset
            .clone()
            .unwrap();
        inventory.installed.insert(cpu_asset);
        let mut stt = AppConfig::default();
        stt.speech
            .language_models
            .insert("en".into(), Some("tdt_ctc-110m-q8_0.gguf".into()));
        stt.speech
            .language_runtimes
            .insert("en".into(), Some("parakeet-vulkan".into()));

        assert!(auto_select_stt(
            &mut stt,
            model,
            &["en".into(), "ar".into()],
            &inventory
        ));
        assert_eq!(
            stt.speech.language_models["en"].as_deref(),
            Some("tdt_ctc-110m-q8_0.gguf")
        );
        assert_eq!(stt.speech.language_models["ar"].as_deref(), Some(model));
        assert_eq!(
            stt.speech.language_runtimes["ar"].as_deref(),
            Some("crispasr-cpu")
        );
        assert_eq!(
            stt.speech.language_devices["ar"],
            crate::config::InferenceDevice::Cpu
        );
    }

    /// It needs another engine than the one the first start picks.
    #[test]
    fn a_first_voice_is_used_whatever_engine_it_needs() {
        for card in [true, false] {
            let mut inventory = inventory_fixture();
            install_runtimes(&mut inventory, &["sherpa-webgpu"]);
            let voices = ["kokoro", "supertonic3", "phonon"];
            let mut choose = |here: &[&str], done: &str, languages: &[&str]| {
                for voice in voices {
                    inventory.installed.remove(voice);
                }
                inventory
                    .installed
                    .extend(here.iter().map(|id| id.to_string()));
                let mut app = AppConfig::default();
                let fit = Fit {
                    vulkan: None,
                    webgpu: card,
                };
                fit.apply(&mut app);
                let mut reader = std::mem::take(&mut app.reading);
                let languages: Vec<_> = languages.iter().map(|id| id.to_string()).collect();
                auto_select(&mut app, &mut reader, done, &languages, &inventory);
                reader.speech.selection
            };
            let picked = |binding: routing::Binding| {
                let gpu = binding.device == routing::Device::Gpu;
                (
                    binding.model.unwrap_or_default(),
                    binding.runtime.unwrap_or_default(),
                    gpu,
                )
            };
            let phonon = ("phonon".to_owned(), "phonon-cpu".to_owned(), false);
            let sherpa = if card { "sherpa-webgpu" } else { "sherpa-cpu" };
            let other = |id: &str| (id.to_owned(), sherpa.to_owned(), card);
            let first = choose(&["phonon"], "phonon", &["en"]);
            assert_eq!(picked(first.binding(Some("en"))), phonon);
            let first = choose(&["kokoro", "phonon"], "phonon", &["en"]);
            assert_eq!(picked(first.binding(Some("en"))), phonon);
            let first = choose(&["supertonic3"], "supertonic3", &["en", "ar"]);
            assert_eq!(picked(first.binding(Some("ar"))), other("supertonic3"));
        }
    }

    #[test]
    fn completion_preserves_reader_choices_and_checks_language_and_device() {
        let inventory = inventory_fixture();
        let mut stt = AppConfig::default();
        let mut reader = reader_core::AppConfig::default();
        reader
            .speech
            .selection
            .languages
            .entry("en".into())
            .or_default()
            .voice = Some("af_bella".into());
        let changed = auto_select(
            &mut stt,
            &mut reader,
            "kokoro",
            &["ar".into(), "en".into()],
            &inventory,
        );
        assert!(changed.reader);
        assert_eq!(
            reader.speech.selection.languages["en"].model.as_deref(),
            Some("kokoro")
        );
        assert_eq!(
            reader.speech.selection.languages["en"].voice.as_deref(),
            Some("af_bella")
        );
        assert_eq!(
            reader.speech.selection.languages["ar"].model.as_deref(),
            Some("supertonic3")
        );
        assert_eq!(reader.speech.selection.languages.len(), 2);
        let before = reader.clone();
        auto_select(&mut stt, &mut reader, "unrelated", &[], &inventory);
        assert_eq!(reader, before);
        let mut binding = routing::Binding {
            device: routing::Device::Gpu,
            ..Default::default()
        };
        assert!(!fill_reader_binding(
            &mut binding,
            routing::Feature::Tts,
            Some("en"),
            "kokoro",
            &inventory
        ));
    }

    #[test]
    fn a_card_is_listed_as_often_as_it_is_in_the_computer() {
        let card = |index: u32, device: u32| json!({"index":index,"vendor_id":4318,"device_id":device,"name":"RTX"});
        let found = || vec![card(0, 1), card(2, 1), card(3, 2)];
        let indexes = |real: &[(u64, u64)]| {
            each_card_once(found(), real)
                .iter()
                .filter_map(|card| card["index"].as_u64())
                .collect::<Vec<_>>()
        };
        assert_eq!(indexes(&[(4318, 1), (4318, 2)]), [0, 3]);
        assert_eq!(indexes(&[(4318, 1), (4318, 1), (4318, 2)]), [0, 2, 3]);
        // Without a Vulkan driver nothing is known about the real ones.
        assert_eq!(indexes(&[]), [0, 3]);
    }
    #[test]
    fn runtime_policy_recommends_vulkan_dictation_regardless_of_cuda_detection() {
        for nvidia_cuda12 in [false, true] {
            assert_eq!(
                runtime_recommendation("parakeet-vulkan", nvidia_cuda12),
                Some("vulkan_cpu_gpu")
            );
            assert_eq!(runtime_recommendation("parakeet-cuda", nvidia_cuda12), None);
        }
    }

    #[test]
    fn reader_runtime_policy_preserves_cpu_and_cuda_recommendations() {
        assert_eq!(
            runtime_recommendation("sherpa-cuda", true),
            Some("nvidia_driver_detected")
        );
        assert_eq!(
            runtime_recommendation("sherpa-cpu", false),
            Some("cpu_voice")
        );
        assert_eq!(runtime_recommendation("sherpa-cpu", true), None);
        assert_eq!(
            runtime_recommendation("paddle-cpu", true),
            Some("small_capture_cpu")
        );
        assert_eq!(runtime_recommendation("paddle-cuda", true), None);
    }

    #[test]
    fn cuda12_recognizes_pascal_and_platform_driver_versions() {
        let linux = false;
        let windows = true;
        assert!(cuda12_compatible_devices("550.163.01, 6.1\n", linux));
        assert!(cuda12_compatible_devices("572.16, 12.0\n", windows));
        assert!(!cuda12_compatible_devices("550.163.00, 8.9\n", linux));
        assert!(!cuda12_compatible_devices("550.163.01, 8.9\n", linux));
        assert!(!cuda12_compatible_devices("570.64, 8.9\n", windows));
        assert!(!cuda12_compatible_devices("590.01, 5.2\n", windows));
        assert!(!cuda12_compatible_devices("590.01.01, [N/A]\n", linux));
        assert!(!cuda12_compatible_devices("unknown, 8.9\n", linux));
        assert!(cuda12_compatible_devices(
            "570.26.00, 5.2\n570.26.00, 8.0\n",
            linux
        ));
    }
    #[test]
    fn models_have_the_same_recommendations_on_every_device() {
        use crate::models::recommendation;
        for (id, reason) in [
            ("phonon", Some("best")),
            ("mesm-tts", None),
            ("supertonic3", Some("multilingual")),
            ("kokoro", None),
            ("paddle-pp-ocrv6-tiny-rec", Some("small")),
            ("paddle-pp-ocrv6-small-rec", Some("best")),
            ("paddle-ar-en", Some("arabic")),
            ("unknown", None),
        ] {
            assert_eq!(recommendation(id), reason);
        }
        // Every entry must exist, or a typo would silently drop a recommendation.
        let registry = routing::registry();
        let speech = crate::models::catalog();
        let entries: Vec<Value> =
            serde_json::from_str(include_str!("../assets/catalog/recommended.json")).unwrap();
        for entry in entries {
            let id = entry["id"].as_str().unwrap();
            assert!(
                registry.models.iter().any(|model| model.id == id)
                    || speech.iter().any(|model| model.file == id),
                "unknown model {id}"
            );
        }
    }
}
