//! Installed module inventory and action-time requirements; no native libraries are loaded.
use crate::config::{AppConfig, ModelSelectionMode};
use reader_core::routing;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
fn stt_runtime_path(runtime: &routing::Runtime) -> Option<PathBuf> {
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
fn stt_runtime_at<'a>(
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
        .unwrap_or_default()
}

pub(crate) fn apply_first_run_runtimes() -> anyhow::Result<()> {
    use crate::config::InferenceDevice;
    use routing::{Device, Feature};

    let dedicated = crate::infer::parakeet_native::vulkan_adapters()
        .iter()
        .any(|adapter| adapter.kind == 1);
    let registry = routing::registry();
    let root = crate::assets::root();
    let available = |id| {
        registry
            .runtimes
            .iter()
            .find(|runtime| runtime.id == id && routing::runtime_installed(runtime, &root))
    };
    let _lock = crate::config::lock_config()?;
    let mut app = AppConfig::load()?;
    if app.speech.inference_device == InferenceDevice::Auto {
        let vulkan = available("parakeet-vulkan").and_then(stt_runtime_path);
        let using_vulkan = vulkan.as_ref().is_some_and(|path| {
            app.speech.runtime_dir.is_empty() || app.parakeet_runtime_dir_path() == *path
        });
        app.speech.inference_device = if dedicated && using_vulkan {
            InferenceDevice::Gpu
        } else {
            InferenceDevice::Cpu
        };
        if let Some(path) = vulkan.filter(|_| using_vulkan) {
            app.speech.runtime_dir = path.to_string_lossy().into_owned();
        }
        app.save()?;
    }
    let mut reader = crate::reader::load()?;
    let mut changed = false;
    for (feature, selection, cpu_id) in [
        (Feature::Tts, &mut reader.speech.selection, "sherpa-cpu"),
        (Feature::Ocr, &mut reader.ocr.selection, "paddle-cpu"),
    ] {
        let binding = &mut selection.single;
        if binding.device != Device::Auto
            || binding.runtime.as_deref().is_some_and(|id| id != cpu_id)
        {
            continue;
        }
        let webgpu =
            feature == Feature::Tts && available("sherpa-webgpu").is_some_and(webgpu_ready);
        binding.runtime = Some(if webgpu { "sherpa-webgpu" } else { cpu_id }.into());
        binding.device = if webgpu { Device::Gpu } else { Device::Cpu };
        changed = true;
    }
    if changed {
        let revision = reader.revision;
        crate::reader::store().save(reader, revision)?;
    }
    Ok(())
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
        let _lock = crate::config::lock_config()?;
        let mut config = AppConfig::load()?;
        config.speech.runtime_dir = path.to_string_lossy().into_owned();
        let device = if runtime.backend == "cpu" {
            crate::config::InferenceDevice::Cpu
        } else {
            crate::config::InferenceDevice::Gpu
        };
        config.speech.inference_device = device;
        for language in config.speech.language_models.keys() {
            config
                .speech
                .language_runtimes
                .insert(language.clone(), Some(id.into()));
            config
                .speech
                .language_devices
                .insert(language.clone(), device);
        }
        config.save()?;
        return Ok(true);
    }
    let mut config = crate::reader::load()?;
    let selection = match runtime.feature {
        routing::Feature::Tts => &mut config.speech.selection,
        routing::Feature::Ocr => &mut config.ocr.selection,
        routing::Feature::Stt => unreachable!(),
    };
    let bindings = std::iter::once(&mut selection.single).chain(selection.languages.values_mut());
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
    let revision = config.revision;
    crate::reader::store().save(config, revision)?;
    Ok(false)
}
pub fn runtime_ready(path: Option<&std::path::Path>) -> bool {
    path.is_some_and(|path| {
        crate::infer::crispasr::library_path(path).is_file()
            || crate::config::parakeet_native_library_candidates(path)
                .iter()
                .any(|p| p.is_file())
    })
}

pub fn stt_runtime_for_model(config: &AppConfig, language: &str, model: &Path) -> Option<PathBuf> {
    let engine = crate::models::model_engine(
        model
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
    );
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
    let root = crate::assets::root();
    let device = stt_device(config, language);
    let backend = selected_runtime.map(|runtime| runtime.backend.as_str());
    registry
        .runtimes
        .iter()
        .filter(|runtime| {
            runtime.feature == routing::Feature::Stt
                && runtime.engine == engine
                && routing::runtime_installed(runtime, &root)
        })
        .min_by_key(|runtime| backend_rank(&runtime.backend, device, backend))
        .and_then(stt_runtime_path)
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

fn model_recommendation(id: &str, usable_nvidia_voice: bool) -> Option<&'static str> {
    match id {
        "kokoro" if usable_nvidia_voice => Some("nvidia_voice"),
        "supertonic3" if usable_nvidia_voice => Some("multilingual_voice"),
        "supertonic3" => Some("cpu_voice"),
        "paddle-ar-en" => Some("available_ocr"),
        "paddle-pp-ocrv6-small-rec" => Some("english_ocr"),
        _ => None,
    }
}

pub fn inventory(config: &AppConfig) -> Value {
    let registry = routing::registry();
    let reader = crate::reader::load().ok();
    let nvidia_cuda12 = nvidia_cuda12_available();
    let usable_nvidia_voice = nvidia_cuda12
        && registry.runtimes.iter().any(|runtime| {
            runtime.id == "sherpa-cuda"
                && routing::runtime_installed(runtime, &crate::assets::root())
        });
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
            let recommendation = model_recommendation(&model.id, usable_nvidia_voice);
            json!({
                "id": model.id,
                "feature": model.feature,
                "engine": model.engine,
                "label": model.label,
                "languages": model.languages,
                "installed": routing::asset_installed(&model.asset, &crate::assets::root()),
                "asset": model.asset,
                "recommended": recommendation.is_some(),
                "recommendation": recommendation,
                "benchmark_score": model.benchmark_score,
            })
        })
        .collect::<Vec<_>>();
    let leaderboard_scores = crate::open_asr::scores();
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
                let benchmark = crate::models::benchmark_wer(&model.file);
                let params = crate::models::model_params(
                    &model.family,
                    &model.file,
                    &model.quant,
                    model.size_mb,
                );
                let estimate = leaderboard_scores.get(&model.family).map(|family| {
                    crate::models::estimate_wer(
                        &model.file,
                        &model.quant,
                        params,
                        model.download_url.as_deref(),
                        *family,
                    )
                });
                json!({
                    "id": model.file,
                    "feature": "stt",
                    "engine": crate::models::model_engine(&model.file),
                    "label": format!("{} · {}", model.family, model.quant),
                    "languages": languages,
                    "installed": model.installed,
                    "recommended": model.recommended,
                    "recommendation": model.recommended.then_some("speech_model"),
                    "asset": null,
                    "size_mb": model.size_mb,
                    "benchmark_wer": benchmark.map(|(_, wer)| wer),
                    "benchmark_dataset": benchmark.map(|(dataset, _)| dataset),
                    "published_wer": crate::models::published_wer(&model.file),
                    "leaderboard_wer": leaderboard_scores.get(&model.family),
                    "estimated_wer": estimate.map(|estimate| estimate.wer),
                    "wer_factor": estimate.map(|estimate| estimate.factor),
                    "wer_basis": estimate.map(|estimate| estimate.basis),
                    "params_millions": params.millions,
                    "params_basis": params.basis,
                })
            }),
    );
    json!({"runtimes":runtimes,"models":models,"vulkan_adapters":crate::infer::parakeet_native::vulkan_adapters(),"cpu_name":cpu_name()})
}

/// Processor model as people know it, such as "Intel Core i7-12700H".
fn cpu_name() -> Option<String> {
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
    #[cfg(not(target_arch = "x86_64"))]
    None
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
    pub dedicated_gpu: bool,
}

impl AutoInventory {
    pub fn capture(config: &AppConfig) -> Self {
        let registry = routing::registry();
        let mut installed = std::collections::BTreeSet::new();
        for asset in crate::assets::catalog() {
            if crate::assets::installed_at(&crate::assets::root(), &asset) {
                installed.insert(asset.id);
            }
        }
        Self {
            registry,
            installed,
            stt_models: crate::models::installed_models(config),
            nvidia_cuda12: nvidia_cuda12_available(),
            dedicated_gpu: crate::infer::parakeet_native::vulkan_adapters()
                .iter()
                .any(|adapter| adapter.kind == 1),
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
    for feature in [routing::Feature::Tts, routing::Feature::Ocr] {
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
        let selection = if feature == routing::Feature::Tts {
            &mut reader.speech.selection
        } else {
            &mut reader.ocr.selection
        };
        result.reader |= auto_select_reader(selection, feature, completed, languages, inventory);
    }
    result
}

/// Merge completion selections into the latest on-disk configurations.
pub fn persist_auto_select(completed: &str) -> anyhow::Result<AutoChanges> {
    let _guard = crate::config::lock_config()?;
    let mut stt = AppConfig::load()?;
    let languages = crate::capture::input_language::keyboard_languages()
        .languages
        .into_iter()
        .map(|language| language.id)
        .collect::<Vec<_>>();
    let inventory = AutoInventory::capture(&stt);
    let mut reader = crate::reader::load()?;
    let changes = auto_select(&mut stt, &mut reader, completed, &languages, &inventory);
    if changes.stt {
        stt.save()?;
    }
    if changes.reader {
        for attempt in 0..3 {
            let revision = reader.revision;
            match crate::reader::store().save(reader.clone(), revision) {
                Ok(_) => return Ok(changes),
                Err(error) if attempt < 2 && error.to_string().contains("revision conflict") => {
                    reader = crate::reader::load()?;
                    let mut latest_stt = stt.clone();
                    if !auto_select(
                        &mut latest_stt,
                        &mut reader,
                        completed,
                        &languages,
                        &inventory,
                    )
                    .reader
                    {
                        return Ok(AutoChanges {
                            stt: changes.stt,
                            reader: false,
                        });
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(changes)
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
    use crate::config::InferenceDevice;
    let device = match config.speech.inference_device {
        InferenceDevice::Auto if !inventory.dedicated_gpu => InferenceDevice::Cpu,
        device => device,
    };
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
    let compatible = |runtime: &routing::Runtime, model: &crate::models::ModelSpec| {
        runtime.engine == crate::models::model_engine(&model.file)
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
                            || (crate::models::model_engine(&model.file) == "crispasr"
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
                                            || config.speech.inference_device
                                                == crate::config::InferenceDevice::Auto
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
                            runtime: selection
                                .single
                                .runtime
                                .clone()
                                .filter(|_| selection.single.device != routing::Device::Auto),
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
    let mut runtimes: Vec<_> = inventory
        .registry
        .runtimes
        .iter()
        .filter(|runtime| {
            runtime.feature == feature
                && inventory.has_runtime(runtime)
                && binding.runtime.as_ref().is_none_or(|id| id == &runtime.id)
                && (binding.device != routing::Device::Gpu || runtime.backend != "cpu")
        })
        .collect();
    runtimes.sort_by_key(|runtime| {
        (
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
    let nvidia_installed = inventory.nvidia_cuda12
        && inventory
            .registry
            .runtimes
            .iter()
            .any(|r| r.id == "sherpa-cuda" && inventory.has_runtime(r));
    models.sort_by_key(|model| {
        (
            model.asset != completed,
            model_recommendation(&model.id, nvidia_installed).is_none(),
        )
    });
    for runtime in runtimes {
        for model in &models {
            if runtime.engine != model.engine {
                continue;
            }
            let mut candidate = binding.clone();
            if candidate.runtime.is_none() {
                candidate.runtime = Some(runtime.id.clone());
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
                || model.file == "lemura-arabic-asr-lite-q8_0.gguf";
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
            dedicated_gpu: false,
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
            Some("lemura-arabic-asr-lite-q8_0.gguf")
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
    fn voice_recommendations_depend_on_installed_nvidia_runtime() {
        assert_eq!(
            model_recommendation("supertonic3", false),
            Some("cpu_voice")
        );
        assert_eq!(model_recommendation("kokoro", false), None);
        assert_eq!(model_recommendation("kokoro", true), Some("nvidia_voice"));
        assert_eq!(
            model_recommendation("supertonic3", true),
            Some("multilingual_voice")
        );
        assert_eq!(model_recommendation("unknown", true), None);
    }
    #[test]
    fn ocr_recommends_v6_small_for_english_and_arabic_bundle_for_both() {
        assert_eq!(
            model_recommendation("paddle-pp-ocrv6-small-rec", false),
            Some("english_ocr")
        );
        assert_eq!(
            model_recommendation("paddle-ar-en", false),
            Some("available_ocr")
        );
    }
}
