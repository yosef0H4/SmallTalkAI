use anyhow::{bail, Context, Result};
use clap::Parser;
use libloading::Library;
use reader_core::wire::{
    read_json_frame, write_json_frame, write_pcm_frame, PcmHeader, WorkerEvent, WorkerRequest,
};
use std::collections::{HashSet, VecDeque};
use std::ffi::{CStr, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use tracing_subscriber::EnvFilter;

const WARM_UP_AFTER: std::time::Duration = std::time::Duration::from_millis(30);

#[derive(Debug, Clone, Parser)]
#[command(name = "smalltalkai-tts", about = "Disposable native speech worker")]
struct Args {
    #[arg(long)]
    model_dir: PathBuf,
    /// The folder holds a voice somebody added, whose kind is read from its files.
    #[arg(long)]
    own_voice: bool,
    #[arg(long)]
    runtime_dir: PathBuf,
    #[arg(long, default_value = "cpu", value_parser = ["cpu", "gpu"])]
    device: String,
    /// Defaults to a share of the processor that leaves other programs responsive.
    #[arg(long, default_value_t = default_threads())]
    threads: i32,
    #[arg(long)]
    library: Option<PathBuf>,
    #[arg(long)]
    webgpu: bool,
    #[arg(long, default_value = "local_kokoro")]
    provider: String,
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    remote_voice: Option<String>,
    #[arg(long, default_value = "wav")]
    format: String,
    #[arg(long, default_value_t = false, action = clap::ArgAction::Set)]
    fallback_to_local: bool,
    #[arg(long, default_value = "local_kokoro")]
    fallback_provider: String,
    #[arg(long, default_value_t = 3)]
    request_connect_timeout_secs: u64,
    #[arg(long, default_value_t = 30)]
    request_queue_timeout_secs: u64,
    #[arg(long, default_value_t = 180)]
    request_cold_model_load_timeout_secs: u64,
    #[arg(long, default_value_t = 30)]
    request_warm_model_load_timeout_secs: u64,
    #[arg(long, default_value_t = 60)]
    request_warm_inference_timeout_secs: u64,
    #[arg(long, default_value_t = 60)]
    request_stream_inactivity_timeout_secs: u64,
    #[arg(long, default_value_t = 300)]
    request_total_timeout_secs: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vits {
    model: *const std::ffi::c_char,
    lexicon: *const std::ffi::c_char,
    tokens: *const std::ffi::c_char,
    data_dir: *const std::ffi::c_char,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: *const std::ffi::c_char,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Matcha {
    acoustic_model: *const std::ffi::c_char,
    vocoder: *const std::ffi::c_char,
    lexicon: *const std::ffi::c_char,
    tokens: *const std::ffi::c_char,
    data_dir: *const std::ffi::c_char,
    noise_scale: f32,
    length_scale: f32,
    dict_dir: *const std::ffi::c_char,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Kokoro {
    model: *const std::ffi::c_char,
    voices: *const std::ffi::c_char,
    tokens: *const std::ffi::c_char,
    data_dir: *const std::ffi::c_char,
    length_scale: f32,
    dict_dir: *const std::ffi::c_char,
    lexicon: *const std::ffi::c_char,
    lang: *const std::ffi::c_char,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Kitten {
    model: *const std::ffi::c_char,
    voices: *const std::ffi::c_char,
    tokens: *const std::ffi::c_char,
    data_dir: *const std::ffi::c_char,
    length_scale: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Zipvoice {
    tokens: *const std::ffi::c_char,
    encoder: *const std::ffi::c_char,
    decoder: *const std::ffi::c_char,
    vocoder: *const std::ffi::c_char,
    data_dir: *const std::ffi::c_char,
    lexicon: *const std::ffi::c_char,
    feat_scale: f32,
    t_shift: f32,
    target_rms: f32,
    guidance_scale: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Pocket {
    lm_flow: *const std::ffi::c_char,
    lm_main: *const std::ffi::c_char,
    encoder: *const std::ffi::c_char,
    decoder: *const std::ffi::c_char,
    text_conditioner: *const std::ffi::c_char,
    vocab_json: *const std::ffi::c_char,
    token_scores_json: *const std::ffi::c_char,
    voice_embedding_cache_capacity: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Supertonic {
    duration_predictor: *const std::ffi::c_char,
    text_encoder: *const std::ffi::c_char,
    vector_estimator: *const std::ffi::c_char,
    vocoder: *const std::ffi::c_char,
    tts_json: *const std::ffi::c_char,
    unicode_indexer: *const std::ffi::c_char,
    voice_style: *const std::ffi::c_char,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Model {
    vits: Vits,
    num_threads: i32,
    debug: i32,
    provider: *const std::ffi::c_char,
    matcha: Matcha,
    kokoro: Kokoro,
    kitten: Kitten,
    zipvoice: Zipvoice,
    pocket: Pocket,
    supertonic: Supertonic,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TtsConfig {
    model: Model,
    rule_fsts: *const std::ffi::c_char,
    max_num_sentences: i32,
    rule_fars: *const std::ffi::c_char,
    silence_scale: f32,
}
#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GenerationConfig {
    silence_scale: f32,
    speed: f32,
    sid: i32,
    reference_audio: *const f32,
    reference_audio_len: i32,
    reference_sample_rate: i32,
    reference_text: *const std::ffi::c_char,
    num_steps: i32,
    extra: *const std::ffi::c_char,
}

/// With sleeping threads (see `SessionConfig`), more of them finish the same work sooner
/// for little extra processor time. Past six there is nothing left to gain.
fn default_threads() -> i32 {
    let cores = reader_core::processor::fast_cores();
    #[cfg(target_os = "linux")]
    if let Some(cores) = reader_core::processor::physical_cores() {
        return cores.clamp(2, 6) as i32;
    }
    let threads = if cfg!(target_os = "android") {
        cores.clamp(2, 4)
    } else {
        (cores * 3 / 8).clamp(2, 6)
    };
    threads as i32
}

/// Sherpa reads ONNX Runtime options from a file named in its provider setting.
struct SessionConfig(PathBuf);
impl SessionConfig {
    fn write() -> Result<Self> {
        let path =
            std::env::temp_dir().join(format!("smalltalkai-tts-{}.config", std::process::id()));
        // ONNX Runtime keeps waiting threads busy by default, which only wastes power.
        std::fs::write(&path, "SessionConfig.session.intra_op.allow_spinning=0\n")?;
        Ok(Self(path))
    }
}
impl Drop for SessionConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct NativeTts {
    _lib: Library,
    #[cfg(any(windows, target_os = "android"))]
    _onnx: Library,
    #[cfg(target_os = "linux")]
    _onnx: Option<Library>,
    handle: *const std::ffi::c_void,
    generate: unsafe extern "C" fn(
        *const std::ffi::c_void,
        *const std::ffi::c_char,
        *const GenerationConfig,
        Option<unsafe extern "C" fn(*const f32, i32, f32, *mut std::ffi::c_void) -> i32>,
        *mut std::ffi::c_void,
    ) -> *const Audio,
    destroy_audio: unsafe extern "C" fn(*const Audio),
    destroy: unsafe extern "C" fn(*const std::ffi::c_void),
    sample_rate: u32,
    supertonic: bool,
    own: Option<reader_core::own::Kind>,
    chinese: bool,
}
impl Drop for NativeTts {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.handle) }
    }
}

/// Kokoro's recurrent layers. They run one small step after another, so on the GPU they spend
/// more time waiting for each other than on work. The adapter reads one name per line.
const KOKORO_CPU_NODES: &str = "/text_encoder/lstms.0/LSTM\n/text_encoder/lstms.2/LSTM\n\
    /text_encoder/lstms.4/LSTM\n/lstm/LSTM\n/shared/LSTM\n/text_encoder/lstm/LSTM";

impl NativeTts {
    fn load(args: &Args, provider: &str) -> Result<Self> {
        use reader_core::own::{Kind, Voice};
        let own = args
            .own_voice
            .then(|| Voice::find(&args.model_dir, None))
            .transpose()?;
        let kokoro = own.as_ref().is_none_or(|own| own.kind == Kind::Kokoro);
        if provider == "webgpu" && args.provider == "local_kokoro" && kokoro {
            std::env::set_var("SMALLTALKAI_SHERPA_WEBGPU_CPU_NODES", KOKORO_CPU_NODES);
        }
        let library_path = if let Some(path) = &args.library {
            path.clone()
        } else if args.webgpu && !cfg!(target_os = "android") {
            let adapter = match std::env::consts::OS {
                "windows" => "sherpa-onnx-c-api.dll",
                "linux" => "libsherpa-onnx-c-api.so",
                platform => {
                    bail!("The packaged Dawn speech runtime is unavailable on {platform}")
                }
            };
            std::env::current_exe()?
                .with_file_name("sherpa-webgpu")
                .join(adapter)
        } else {
            if cfg!(windows) {
                [
                    args.runtime_dir.join("bin/sherpa-onnx-c-api.dll"),
                    args.runtime_dir.join("lib/sherpa-onnx-c-api.dll"),
                ]
                .into_iter()
                .find(|path| path.is_file())
                .unwrap_or_else(|| args.runtime_dir.join("bin/sherpa-onnx-c-api.dll"))
            } else if cfg!(target_os = "android") {
                // One runtime serves both the processor and Dawn.
                args.runtime_dir.join("libsherpa-onnx-c-api.so")
            } else {
                args.runtime_dir.join("lib/libsherpa-onnx-c-api.so")
            }
        };
        if provider == "webgpu" {
            // The adapter passes this address on to ONNX Runtime. On Windows a library sees the
            // variables as they were when it was loaded.
            let runtime = args.runtime_dir.join("lib").join(if cfg!(windows) {
                "onnxruntime.dll"
            } else {
                "libonnxruntime.so"
            });
            let runtime = if cfg!(target_os = "android") {
                library_path.with_file_name("libonnxruntime.so")
            } else {
                runtime
            };
            if let Some(cache) = reader_core::program_cache::interface("tts", &runtime) {
                std::env::set_var("SMALLTALKAI_SHERPA_WEBGPU_CACHE", cache);
            }
        }
        #[cfg(windows)]
        reader_core::native_paths::configure_windows_dll_search(&args.runtime_dir, &library_path)?;
        #[cfg(windows)]
        let onnx = unsafe {
            let directory = if args.webgpu {
                args.runtime_dir.join("lib")
            } else {
                library_path
                    .parent()
                    .context("Sherpa library has no parent")?
                    .to_owned()
            };
            libloading::os::windows::Library::load_with_flags(
                directory.join("onnxruntime.dll"),
                0x00000100 | 0x00001000,
            )
            .map(Library::from)
        }
        .context("loading the selected Windows ONNX runtime")?;
        #[cfg(target_os = "linux")]
        let onnx = if args.webgpu {
            // The adapter depends on the SONAME libonnxruntime.so.1. Open the
            // verified runtime directly so another installed ORT cannot take its place.
            Some(
                unsafe { Library::new(args.runtime_dir.join("lib/libonnxruntime.so")) }
                    .context("loading the selected Linux Dawn ONNX runtime")?,
            )
        } else {
            None
        };
        #[cfg(target_os = "android")]
        // An app's library folder is not on a worker's search path, so Sherpa would not
        // find its ONNX runtime unless that is already loaded.
        let onnx = unsafe { Library::new(library_path.with_file_name("libonnxruntime.so")) }
            .context("loading the Android ONNX runtime")?;
        #[cfg(windows)]
        let library = unsafe {
            // Resolve ONNX dependencies beside the selected runtime, before System32.
            const SEARCH_DLL_LOAD_DIR: u32 = 0x00000100;
            const SEARCH_DEFAULT_DIRS: u32 = 0x00001000;
            libloading::os::windows::Library::load_with_flags(
                &library_path,
                SEARCH_DLL_LOAD_DIR | SEARCH_DEFAULT_DIRS,
            )
            .map(Library::from)
        };
        #[cfg(not(windows))]
        let library = unsafe { Library::new(&library_path) };
        let library = library
            .with_context(|| format!("loading Sherpa-ONNX C API at {}", library_path.display()))?;
        let version = unsafe {
            library.get::<unsafe extern "C" fn() -> *const std::ffi::c_char>(
                b"SherpaOnnxGetVersionStr\0",
            )
        }
        .context("Sherpa library has no version function")?;
        let version = unsafe { CStr::from_ptr(version()) }.to_string_lossy();
        if !version.contains("1.13.8") {
            bail!("unsupported Sherpa-ONNX ABI version {version}; expected v1.13.8");
        }
        let create = unsafe {
            library.get::<unsafe extern "C" fn(*const TtsConfig) -> *const std::ffi::c_void>(
                b"SherpaOnnxCreateOfflineTts\0",
            )
        }
        .context("Sherpa C API is missing TTS constructor")?;
        let destroy = unsafe {
            *library.get::<unsafe extern "C" fn(*const std::ffi::c_void)>(
                b"SherpaOnnxDestroyOfflineTts\0",
            )?
        };
        let sample_rate_fn = unsafe {
            library.get::<unsafe extern "C" fn(*const std::ffi::c_void) -> i32>(
                b"SherpaOnnxOfflineTtsSampleRate\0",
            )
        }
        .context("Sherpa C API is missing sample-rate query")?;
        let generate = *unsafe {
            library.get::<unsafe extern "C" fn(
                *const std::ffi::c_void,
                *const std::ffi::c_char,
                *const GenerationConfig,
                Option<unsafe extern "C" fn(*const f32, i32, f32, *mut std::ffi::c_void) -> i32>,
                *mut std::ffi::c_void,
            ) -> *const Audio>(b"SherpaOnnxOfflineTtsGenerateWithConfig\0")
        }
        .context("Sherpa C API is missing TTS generator")?;
        let destroy_audio = unsafe {
            *library.get::<unsafe extern "C" fn(*const Audio)>(
                b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0",
            )?
        };
        let model = args
            .model_dir
            .canonicalize()
            .context("Kokoro model directory is unavailable")?;
        let supertonic = args.provider == "local_supertonic";
        let session = (provider == "cpu")
            .then(SessionConfig::write)
            .and_then(|written| {
                written
                    .inspect_err(|error| tracing::warn!(%error, "using default session options"))
                    .ok()
            });
        let provider = CString::new(match &session {
            Some(session) => format!("{provider}:{}", session.0.display()),
            None => provider.to_owned(),
        })?;
        let mut config = TtsConfig::default();
        config.model.num_threads = args.threads.clamp(1, 8);
        config.model.provider = provider.as_ptr();
        // Keep every C string alive through the constructor call.
        let joined = |names: &[String]| {
            let paths = names
                .iter()
                .map(|name| Ok(cstr_path(&model.join(name))?.into_string()?))
                .collect::<Result<Vec<_>>>()?;
            Ok::<_, anyhow::Error>(CString::new(paths.join(","))?)
        };
        let lexicons = joined(own.as_ref().map_or(&[], |own| &own.lexicons))?;
        let rules = joined(own.as_ref().map_or(&[], |own| &own.rules))?;
        let paths: Vec<CString> = if let Some(own) = &own {
            let data = if own.data {
                cstr_path(&model.join("espeak-ng-data"))?
            } else {
                CString::default()
            };
            vec![
                cstr_path(&model.join(&own.model))?,
                cstr_path(&model.join("voices.bin"))?,
                cstr_path(&model.join("tokens.txt"))?,
                data,
            ]
        } else if supertonic {
            [
                "duration_predictor.int8.onnx",
                "text_encoder.int8.onnx",
                "vector_estimator.int8.onnx",
                "vocoder.int8.onnx",
                "tts.json",
                "unicode_indexer.bin",
                "voice.bin",
            ]
            .iter()
            .map(|name| find_file(&model, &[*name]).and_then(|path| cstr_path(&path)))
            .collect::<Result<_>>()?
        } else {
            ["model.onnx", "voices.bin", "tokens.txt", "espeak-ng-data"]
                .iter()
                .map(|name| cstr_path(&model.join(name)))
                .collect::<Result<_>>()?
        };
        let lang = c"en-US";
        // Every other language is pronounced by rules, not by a word list. Phones that
        // installed Kokoro before it read Chinese do not have this file.
        let chinese = model.join(CHINESE_WORDS);
        let lexicon = if chinese.is_file() {
            cstr_path(&chinese)?
        } else {
            CString::default()
        };
        if let Some(own) = own.as_ref().filter(|own| own.kind != Kind::Kokoro) {
            let [model, voices, tokens, data_dir] = [0, 1, 2, 3].map(|index| paths[index].as_ptr());
            if own.kind == Kind::Kitten {
                config.model.kitten = Kitten {
                    model,
                    voices,
                    tokens,
                    data_dir,
                    length_scale: 1.0,
                };
            } else {
                config.model.vits = Vits {
                    model,
                    lexicon: lexicons.as_ptr(),
                    tokens,
                    data_dir,
                    noise_scale: 0.667,
                    noise_scale_w: 0.8,
                    length_scale: 1.0,
                    dict_dir: ptr::null(),
                };
            }
            config.rule_fsts = rules.as_ptr();
        } else if supertonic {
            config.model.supertonic = Supertonic {
                duration_predictor: paths[0].as_ptr(),
                text_encoder: paths[1].as_ptr(),
                vector_estimator: paths[2].as_ptr(),
                vocoder: paths[3].as_ptr(),
                tts_json: paths[4].as_ptr(),
                unicode_indexer: paths[5].as_ptr(),
                voice_style: paths[6].as_ptr(),
            };
        } else {
            // Validate required files before passing them to native code.
            if own.is_none() {
                for name in ["model.onnx", "voices.bin", "tokens.txt"] {
                    find_file(&model, &[name])?;
                }
            }
            config.model.kokoro = Kokoro {
                model: paths[0].as_ptr(),
                voices: paths[1].as_ptr(),
                tokens: paths[2].as_ptr(),
                data_dir: paths[3].as_ptr(),
                length_scale: 1.0,
                dict_dir: ptr::null(),
                lexicon: lexicon.as_ptr(),
                lang: lang.as_ptr(),
            };
        }
        config.max_num_sentences = 1;
        let handle = unsafe { create(&config) };
        if handle.is_null() {
            if args.webgpu && std::env::var_os(reader_core::routing::WEBGPU_ADAPTER_ENV).is_some() {
                bail!("Sherpa-ONNX could not initialize the chosen Dawn adapter. Check the GPU selection in Settings.");
            }
            bail!("Sherpa-ONNX could not load the voice with provider {provider:?}");
        }
        let sample_rate = unsafe { sample_rate_fn(handle) };
        if !(8_000..=192_000).contains(&sample_rate) {
            unsafe { destroy(handle) };
            bail!("Sherpa returned an invalid sample rate {sample_rate}");
        }
        Ok(Self {
            _lib: library,
            #[cfg(any(windows, target_os = "linux", target_os = "android"))]
            _onnx: onnx,
            handle,
            generate,
            destroy_audio,
            destroy,
            sample_rate: sample_rate as u32,
            supertonic,
            own: own.map(|own| own.kind),
            chinese: chinese.is_file(),
        })
    }

    fn synthesize(
        &self,
        text: &str,
        voice: &str,
        speed: f32,
        language: &str,
        steps: Option<u32>,
        cancelled: &AtomicBool,
    ) -> Result<Option<Vec<i16>>> {
        let (sid, lang) = if let Some(kind) = self.own {
            let sid = voice
                .strip_prefix("sid:")
                .and_then(|id| id.parse::<i32>().ok())
                .with_context(|| format!("unsupported voice '{voice}'; expected sid:0"))?;
            let code = reader_core::routing::primary(language);
            // Plain `en` is British to eSpeak. The other kinds know their language themselves.
            let british = kind == reader_core::own::Kind::Kokoro && code == "en";
            (sid, if british { "en-us".into() } else { code })
        } else if self.supertonic {
            let sid = voice
                .strip_prefix("sid:")
                .unwrap_or(voice)
                .parse::<i32>()
                .ok()
                .filter(|id| (0..10).contains(id))
                .with_context(|| {
                    format!(
                        "unsupported Supertonic speaker '{voice}'; expected sid:0 through sid:9"
                    )
                })?;
            let code = language
                .split(['-', '_'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            anyhow::ensure!(
                [
                    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr",
                    "hi", "hr", "hu", "id", "it", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk",
                    "sl", "sv", "tr", "uk", "vi"
                ]
                .contains(&code.as_str()),
                "unsupported Supertonic language '{language}'"
            );
            (sid, code)
        } else {
            let voice = reader_core::kokoro::find(voice)
                .with_context(|| format!("unsupported Kokoro voice '{voice}'"))?;
            anyhow::ensure!(
                self.chinese || voice.language != "zh",
                "This copy of Kokoro has no Chinese word list. Remove Kokoro and download it again to read Chinese."
            );
            (voice.speaker, voice.accent.to_owned())
        };
        let extra = CString::new(serde_json::json!({"lang": lang}).to_string())?;
        let text = CString::new(text).context("speech input contains a null character")?;
        let config = GenerationConfig {
            speed,
            sid,
            silence_scale: 0.15,
            num_steps: generation_steps(steps),
            extra: extra.as_ptr(),
            ..GenerationConfig::default()
        };
        let generated = unsafe {
            (self.generate)(
                self.handle,
                text.as_ptr(),
                &config,
                Some(cancel_progress),
                cancelled as *const AtomicBool as *mut std::ffi::c_void,
            )
        };
        if generated.is_null() {
            if cancelled.load(Ordering::Acquire) {
                return Ok(None);
            }
            bail!("Kokoro synthesis failed")
        }
        let audio = unsafe { &*generated };
        if cancelled.load(Ordering::Acquire) {
            unsafe { (self.destroy_audio)(generated) };
            return Ok(None);
        }
        if audio.samples.is_null()
            || audio.n <= 0
            || audio.n as usize > self.sample_rate as usize * 30
        {
            unsafe { (self.destroy_audio)(generated) };
            bail!("Kokoro returned empty or overlong audio")
        }
        let output = unsafe { std::slice::from_raw_parts(audio.samples, audio.n as usize) }
            .iter()
            .map(|x| (x.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
            .collect();
        unsafe { (self.destroy_audio)(generated) };
        Ok(Some(output))
    }
}

unsafe extern "C" fn cancel_progress(
    _samples: *const f32,
    _count: i32,
    _progress: f32,
    context: *mut std::ffi::c_void,
) -> i32 {
    let cancelled = unsafe { &*(context.cast::<AtomicBool>()) };
    i32::from(!cancelled.load(Ordering::Acquire))
}

fn find_file(dir: &Path, names: &[&str]) -> Result<PathBuf> {
    for name in names {
        let path = dir.join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("model pack is missing one of {}", names.join(", "))
}
/// The one word list Kokoro still needs.
const CHINESE_WORDS: &str = "lexicon-zh.txt";
fn cstr_path(path: &Path) -> Result<CString> {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    let text = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    };
    CString::new(text.as_bytes()).context("model path contains a null byte")
}
fn generation_steps(steps: Option<u32>) -> i32 {
    steps
        .filter(|steps| *steps > 0)
        .unwrap_or(5)
        .min(i32::MAX as u32) as i32
}

fn request_budgets(args: &Args) -> reader_core::request_budget::RequestBudgets {
    use std::time::Duration;
    reader_core::request_budget::RequestBudgets {
        connect: Duration::from_secs(args.request_connect_timeout_secs),
        queue: Duration::from_secs(args.request_queue_timeout_secs),
        cold_model_load: Duration::from_secs(args.request_cold_model_load_timeout_secs),
        warm_model_load: Duration::from_secs(args.request_warm_model_load_timeout_secs),
        warm_inference: Duration::from_secs(args.request_warm_inference_timeout_secs),
        stream_inactivity: Duration::from_secs(args.request_stream_inactivity_timeout_secs),
        total: Duration::from_secs(args.request_total_timeout_secs),
    }
}

#[derive(Debug)]
struct TransientRemoteError(String);

impl std::fmt::Display for TransientRemoteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for TransientRemoteError {}

fn transient_remote_error(message: String) -> anyhow::Error {
    TransientRemoteError(message).into()
}

fn is_transient_remote_error(error: &anyhow::Error) -> bool {
    error.downcast_ref::<TransientRemoteError>().is_some()
}

fn run_local_fallback<T>(
    remote_error: anyhow::Error,
    enabled: bool,
    local: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if enabled && is_transient_remote_error(&remote_error) {
        local().map_err(|local_error| {
            anyhow::anyhow!("remote speech failed ({remote_error}); local fallback unavailable or failed: {local_error}. Install the configured local speech runtime and model, or disable local fallback.")
        })
    } else {
        Err(remote_error)
    }
}

fn remote_stream(
    args: &Args,
    transport: (&reqwest::blocking::Client, std::time::Duration),
    text: &str,
    voice: &str,
    speed: f32,
    cancelled: &AtomicBool,
    mut emit: impl FnMut(&[i16], u32, u64, bool) -> Result<()>,
) -> Result<(u32, u64)> {
    let (client, request_timeout) = transport;
    anyhow::ensure!(
        args.format == "wav" || args.format == "pcm",
        "remote speech response format must be WAV or PCM"
    );
    let base = args
        .base_url
        .as_deref()
        .context("remote speech needs --base-url")?;
    let model = args
        .model
        .as_deref()
        .context("remote speech needs --model")?;
    let key = std::env::var("SMALLTALKAI_SPEECH_API_KEY").unwrap_or_default();
    let instructions = std::env::var(reader_core::provider_prompts::SPEECH_ENV).unwrap_or_default();
    reader_core::provider_prompts::validate(&instructions)?;
    let mut body = serde_json::json!({
        "model": model,
        "input": text,
        "voice": args.remote_voice.as_deref().unwrap_or(voice),
        "response_format": args.format,
        "speed": speed
    });
    if let Some(instructions) = reader_core::provider_prompts::speech(model, &instructions) {
        body["instructions"] = instructions.into();
    }
    let mut request = client
        .post(reader_core::provider_url::operation(base, "audio/speech")?)
        .json(&body);
    if !key.is_empty() {
        request = request.bearer_auth(&key)
    }
    let response = request.timeout(request_timeout).send().map_err(|error| {
        if error.is_timeout() || error.is_connect() {
            transient_remote_error(format!("connecting to remote speech provider: {error}"))
        } else {
            anyhow::Error::from(error).context("connecting to remote speech provider")
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        let mut error_body = Vec::new();
        use std::io::Read;
        response
            .take(65_536)
            .read_to_end(&mut error_body)
            .context("reading speech provider rejection")?;
        let message = reader_core::provider_error::http_error(
            "speech provider",
            &status.to_string(),
            &error_body,
            &key,
        );
        if status.as_u16() == 429 || status.is_server_error() {
            return Err(transient_remote_error(message));
        }
        bail!(message)
    }
    let mut reader = response.take(64 * 1024 * 1024);
    let (rate, data_size) = if args.format == "pcm" {
        (24_000u32, None)
    } else {
        let mut riff = [0u8; 12];
        reader
            .read_exact(&mut riff)
            .map_err(|error| transient_io_error("speech response has no WAV header", error))?;
        anyhow::ensure!(
            &riff[0..4] == b"RIFF" && &riff[8..12] == b"WAVE",
            "speech provider response is not a RIFF WAV stream"
        );
        let mut rate = 0;
        let mut format = 0;
        let mut channels = 0;
        let mut bits = 0;
        let data_len = loop {
            let mut chunk = [0u8; 8];
            reader
                .read_exact(&mut chunk)
                .context("truncated WAV header")?;
            let len = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            if &chunk[0..4] == b"fmt " {
                anyhow::ensure!((16..=4096).contains(&len), "unsupported WAV format block");
                let mut fmt = vec![0u8; len as usize];
                reader.read_exact(&mut fmt)?;
                format = u16::from_le_bytes([fmt[0], fmt[1]]);
                channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            } else if &chunk[0..4] == b"data" {
                break len;
            } else {
                let mut skip = reader.by_ref().take(len as u64);
                std::io::copy(&mut skip, &mut std::io::sink())?;
                if len % 2 == 1 {
                    let mut pad = [0];
                    reader.read_exact(&mut pad)?;
                }
            }
        };
        anyhow::ensure!(
            format == 1 && channels == 1 && bits == 16 && (8_000..=192_000).contains(&rate),
            "speech WAV must be mono 16-bit PCM with a supported sample rate"
        );
        (rate, Some(data_len))
    };
    let mut pending = Vec::<i16>::with_capacity(8192);
    let mut offset = 0u64;
    let mut total = 0u64;
    let mut raw = [0u8; 8192];
    let mut pending_byte = None;
    let mut remaining = data_size;
    loop {
        anyhow::ensure!(
            !cancelled.load(Ordering::Acquire),
            "remote speech synthesis canceled"
        );
        let max = remaining
            .map(|n| n.min(raw.len() as u32) as usize)
            .unwrap_or(raw.len());
        if max == 0 {
            break;
        }
        let n = reader
            .read(&mut raw[..max])
            .map_err(|error| transient_io_error("reading streamed speech audio", error))?;
        if n == 0 {
            break;
        }
        if let Some(value) = remaining.as_mut() {
            *value -= n as u32
        }
        let mut i = 0;
        if let Some(low) = pending_byte.take() {
            if n > 0 {
                pending.push(i16::from_le_bytes([low, raw[0]]));
                i = 1
            } else {
                pending_byte = Some(low)
            }
        }
        while i + 1 < n {
            pending.push(i16::from_le_bytes([raw[i], raw[i + 1]]));
            i += 2
        }
        if i < n {
            pending_byte = Some(raw[i]);
        }
        while pending.len() > 4096 {
            let packet: Vec<i16> = pending.drain(..4096).collect();
            total += packet.len() as u64;
            anyhow::ensure!(
                total <= rate as u64 * 30,
                "speech provider audio exceeds the 30-second unit limit"
            );
            emit(&packet, rate, offset, false)?;
            offset = total;
        }
        if remaining == Some(0) {
            break;
        }
    }
    anyhow::ensure!(
        pending_byte.is_none(),
        "speech provider returned odd-length PCM data"
    );
    if !pending.is_empty() {
        total += pending.len() as u64;
        anyhow::ensure!(
            total <= rate as u64 * 30,
            "speech provider audio exceeds the 30-second unit limit"
        );
        emit(&pending, rate, offset, true)?
    }
    anyhow::ensure!(total > 0, "speech provider returned no audio");
    Ok((rate, total))
}

fn transient_io_error(context: &str, error: std::io::Error) -> anyhow::Error {
    use std::io::ErrorKind;
    if matches!(
        error.kind(),
        ErrorKind::TimedOut
            | ErrorKind::Interrupted
            | ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
    ) {
        transient_remote_error(format!("{context}: {error}"))
    } else {
        anyhow::Error::from(error).context(context.to_owned())
    }
}

fn remote_stream_with_retry(
    args: &Args,
    client: &reqwest::blocking::Client,
    text: &str,
    voice: &str,
    speed: f32,
    cancelled: &AtomicBool,
    mut emit: impl FnMut(&[i16], u32, u64, bool) -> Result<()>,
) -> Result<(u32, u64)> {
    use reader_core::request_budget::{RequestBudget, RequestStage};
    let budgets = request_budgets(args);
    let started = std::time::Instant::now();
    let mut budget = RequestBudget::new(started, true, budgets);
    budget.set_stage(RequestStage::LoadingModel, started);
    for attempt in 0..2 {
        anyhow::ensure!(
            !cancelled.load(Ordering::Acquire),
            "remote speech synthesis canceled"
        );
        let remaining = budget
            .deadline()
            .unwrap_or(started)
            .saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(transient_remote_error(
                "speech request exceeded its configured timeout budget".into(),
            ));
        }
        let mut buffered = Vec::<(Vec<i16>, u32, u64, bool)>::new();
        let result = remote_stream(
            args,
            (client, remaining),
            text,
            voice,
            speed,
            cancelled,
            |samples, rate, offset, final_chunk| {
                buffered.push((samples.to_vec(), rate, offset, final_chunk));
                Ok(())
            },
        );
        match result {
            Ok(total) => {
                for (samples, rate, offset, final_chunk) in buffered {
                    emit(&samples, rate, offset, final_chunk)?;
                }
                return Ok(total);
            }
            Err(error) if attempt == 0 && is_transient_remote_error(&error) => {
                tracing::warn!(%error, "transient speech-provider failure; retrying once");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(error) => return Err(error),
        }
    }
    Err(transient_remote_error(
        "speech provider remained unavailable after bounded retry".into(),
    ))
}
fn emit(event: &WorkerEvent) -> Result<()> {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    write_json_frame(&mut lock, event)
}

#[derive(Default)]
struct EngineState {
    engine: Option<NativeTts>,
    provider: String,
    cuda_proven: bool,
    device: String,
}
struct SynthesisRequest<'a> {
    job_id: &'a str,
    generation: u64,
    sentence: u32,
    unit: u32,
    text: &'a str,
    voice: &'a str,
    speed: f32,
}
struct LocalSynthesisRequest<'a> {
    text: &'a str,
    voice: &'a str,
    language: &'a str,
    speed: f32,
    steps: Option<u32>,
    device: &'a str,
}

fn process_request(
    args: &Args,
    client: &reqwest::blocking::Client,
    state: &mut EngineState,
    cancelled: &AtomicBool,
    request: WorkerRequest,
) -> Result<bool> {
    match request {
        WorkerRequest::Shutdown => Ok(true),
        WorkerRequest::Hello {
            protocol,
            incarnation,
        } => {
            anyhow::ensure!(protocol == 1, "unsupported controller protocol {protocol}");
            emit(&WorkerEvent::Ready {
                incarnation,
                engine: engine_label(args).into(),
                device: "Worker ready; model loading is deferred until requested".into(),
            })?;
            Ok(false)
        }
        WorkerRequest::Prepare { device } => {
            if let Err(error) = prepare(args, state, &device) {
                emit(&WorkerEvent::Error {
                    job_id: None,
                    generation: None,
                    code: "tts_failed".into(),
                    message: format!("{error:#}"),
                })?;
            }
            Ok(false)
        }
        WorkerRequest::Synthesize {
            job_id,
            generation,
            sentence,
            unit,
            text,
            voice,
            steps,
            language,
            speed,
            device,
        } => {
            if matches!(args.provider.as_str(), "local_kokoro" | "local_supertonic") {
                let result = (|| {
                    if state.engine.is_none() {
                        prepare(args, state, &device)?;
                    }
                    synthesize_local(
                        args,
                        state,
                        LocalSynthesisRequest {
                            text: &text,
                            voice: &voice,
                            language: &language,
                            speed,
                            steps,
                            device: &device,
                        },
                        cancelled,
                    )
                })();
                if cancelled.load(Ordering::Acquire) {
                    if state.engine.is_some() {
                        emit_local_ready(args, &job_id, state)?;
                    }
                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                    return Ok(false);
                }
                let samples = match result {
                    Ok(samples) => samples,
                    Err(error) => {
                        *state = EngineState::default();
                        emit(&WorkerEvent::Error {
                            job_id: Some(job_id),
                            generation: Some(generation),
                            code: "tts_failed".into(),
                            message: format!("{error:#}"),
                        })?;
                        return Ok(false);
                    }
                };
                let Some(samples) = samples else {
                    if state.engine.is_some() {
                        emit_local_ready(args, &job_id, state)?;
                    }
                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                    return Ok(false);
                };
                emit_local_ready(args, &job_id, state)?;
                if !emit_local_audio(
                    &job_id, generation, sentence, unit, state, &samples, cancelled,
                )? {
                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                    return Ok(false);
                }
            } else {
                let result = synthesize_remote(
                    args,
                    client,
                    SynthesisRequest {
                        job_id: &job_id,
                        generation,
                        sentence,
                        unit,
                        text: &text,
                        voice: &voice,
                        speed,
                    },
                    cancelled,
                );
                if cancelled.load(Ordering::Acquire) {
                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                    return Ok(false);
                }
                if let Err(remote_error) = result {
                    if cancelled.load(Ordering::Acquire) {
                        emit(&WorkerEvent::Cancelled { job_id, generation })?;
                        return Ok(false);
                    }
                    if args.fallback_to_local && is_transient_remote_error(&remote_error) {
                        let local_args = Args {
                            provider: args.fallback_provider.clone(),
                            ..args.clone()
                        };
                        if !matches!(
                            local_args.provider.as_str(),
                            "local_kokoro" | "local_supertonic"
                        ) {
                            bail!(
                                "local speech fallback provider must be local_kokoro or local_supertonic"
                            )
                        }
                        let local_result = run_local_fallback(remote_error, true, || {
                            synthesize_local(
                                &local_args,
                                state,
                                LocalSynthesisRequest {
                                    text: &text,
                                    voice: &voice,
                                    language: &language,
                                    speed,
                                    steps,
                                    device: &device,
                                },
                                cancelled,
                            )
                        });
                        match local_result {
                            Ok(Some(samples)) => {
                                emit(&WorkerEvent::Ready {
                                    incarnation: job_id.clone(),
                                    engine: format!(
                                        "{} (local fallback)",
                                        engine_label(&local_args)
                                    ),
                                    device: "Remote speech failed; using installed local model"
                                        .into(),
                                })?;
                                if !emit_local_audio(
                                    &job_id, generation, sentence, unit, state, &samples, cancelled,
                                )? {
                                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                                    return Ok(false);
                                }
                            }
                            Ok(None) => {
                                emit(&WorkerEvent::Cancelled { job_id, generation })?;
                                return Ok(false);
                            }
                            Err(local_error) => {
                                emit(&WorkerEvent::Error {
                                    job_id: Some(job_id),
                                    generation: Some(generation),
                                    code: "speech_fallback_failed".into(),
                                    message: format!("{local_error:#}"),
                                })?;
                                return Ok(false);
                            }
                        }
                    } else {
                        let message = format!("{remote_error:#}");
                        emit(&WorkerEvent::Error {
                            job_id: Some(job_id),
                            generation: Some(generation),
                            code: "remote_speech_failed".into(),
                            message,
                        })?;
                        return Ok(false);
                    }
                }
            }
            emit(&WorkerEvent::Finished { job_id, generation })?;
            Ok(false)
        }
        WorkerRequest::Cancel { .. } => Ok(false),
        WorkerRequest::Recognize { .. } => {
            emit(&WorkerEvent::Error {
                job_id: None,
                generation: None,
                code: "wrong_worker".into(),
                message: "OCR requests must be sent to smalltalkai-ocr".into(),
            })?;
            Ok(false)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct JobKey {
    id: String,
    generation: u64,
}

#[derive(Default)]
struct WorkerControl {
    active: Option<JobKey>,
    queued: HashSet<JobKey>,
    canceled: HashSet<JobKey>,
    completed: HashSet<JobKey>,
    completed_order: VecDeque<JobKey>,
}

enum InputMessage {
    Request(WorkerRequest),
    Error(String),
}

fn request_job_key(request: &WorkerRequest) -> Option<JobKey> {
    match request {
        WorkerRequest::Synthesize {
            job_id, generation, ..
        } => Some(JobKey {
            id: job_id.clone(),
            generation: *generation,
        }),
        _ => None,
    }
}

fn start_control_reader(
    control: Arc<Mutex<WorkerControl>>,
    cancelled: Arc<AtomicBool>,
) -> Receiver<InputMessage> {
    let (sender, receiver) = sync_channel(8);
    std::thread::spawn(move || read_control_input(sender, control, cancelled));
    receiver
}

fn read_control_input(
    sender: SyncSender<InputMessage>,
    control: Arc<Mutex<WorkerControl>>,
    cancelled: Arc<AtomicBool>,
) {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    loop {
        let request = match read_json_frame::<WorkerRequest>(&mut reader) {
            Ok(request) => request,
            Err(error) if error.to_string().contains("failed to fill whole buffer") => break,
            Err(error) => {
                let _ = sender.send(InputMessage::Error(error.to_string()));
                break;
            }
        };
        match request {
            WorkerRequest::Cancel { job_id, generation } => {
                let key = JobKey {
                    id: job_id,
                    generation,
                };
                let mut state = control
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                record_cancel(key, &mut state, &cancelled);
            }
            request => {
                if let Some(key) = request_job_key(&request) {
                    control
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .queued
                        .insert(key);
                }
                if sender.send(InputMessage::Request(request)).is_err() {
                    break;
                }
            }
        }
    }
}

fn record_cancel(key: JobKey, state: &mut WorkerControl, cancelled: &AtomicBool) {
    if state.active.as_ref() == Some(&key) {
        cancelled.store(true, Ordering::Release);
    } else if state.queued.contains(&key) || !state.completed.contains(&key) {
        state.canceled.insert(key);
        while state.canceled.len() > 256 {
            let Some(oldest) = state.canceled.iter().next().cloned() else {
                break;
            };
            state.canceled.remove(&oldest);
        }
    }
}

fn activate_request(
    request: &WorkerRequest,
    control: &Mutex<WorkerControl>,
    cancelled: &AtomicBool,
) {
    let Some(key) = request_job_key(request) else {
        return;
    };
    let mut state = control
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.queued.remove(&key);
    let was_canceled = state.canceled.remove(&key);
    state.completed.remove(&key);
    state.completed_order.retain(|completed| completed != &key);
    state.active = Some(key);
    cancelled.store(was_canceled, Ordering::Release);
}

fn finish_request(request: &WorkerRequest, control: &Mutex<WorkerControl>, cancelled: &AtomicBool) {
    let Some(key) = request_job_key(request) else {
        return;
    };
    let mut state = control
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.active.as_ref() == Some(&key) {
        state.active = None;
    }
    state.completed.insert(key.clone());
    state.completed_order.push_back(key);
    while state.completed_order.len() > 256 {
        if let Some(expired) = state.completed_order.pop_front() {
            state.completed.remove(&expired);
        }
    }
    cancelled.store(false, Ordering::Release);
}

fn prepare(args: &Args, state: &mut EngineState, device: &str) -> Result<()> {
    if !matches!(args.provider.as_str(), "local_kokoro" | "local_supertonic") {
        return emit(&WorkerEvent::Ready {
            incarnation: "prepared".into(),
            engine: "OpenAI-compatible speech".into(),
            device: "Remote route configured; provider contact occurs on request".into(),
        });
    }
    if state.engine.is_none() {
        load_engine(args, state, device)?;
    }
    emit(&WorkerEvent::Ready {
        incarnation: "prepared".into(),
        engine: engine_label(args).into(),
        device: state.device.clone(),
    })
}

/// Speaks one word and drops the sound. The graphics driver compiles its programs for a voice at
/// the first use, which takes longer than speaking a sentence.
fn warm_up(state: &EngineState) -> Result<()> {
    let Some(engine) = state.engine.as_ref().filter(|_| state.provider == "webgpu") else {
        return Ok(());
    };
    let voice = if engine.supertonic || engine.own.is_some() {
        "sid:0"
    } else {
        "af_heart"
    };
    engine
        .synthesize("Ready.", voice, 1.0, "en", None, &AtomicBool::new(false))
        .map(|_| ())
}

fn load_engine(args: &Args, state: &mut EngineState, device: &str) -> Result<()> {
    if args.webgpu {
        let provider = if device == "cpu" { "cpu" } else { "webgpu" };
        let engine = NativeTts::load(args, provider);
        state.engine = Some(if provider == "webgpu" {
            engine.context("gpu_unavailable: Dawn speech could not initialize")?
        } else {
            engine?
        });
        state.provider = provider.into();
        state.device = if provider == "webgpu" {
            "Dawn"
        } else {
            "CPU model loaded"
        }
        .into();
        return Ok(());
    }
    let cuda = device == "gpu";
    let provider = if cuda { "cuda" } else { "cpu" };
    let loaded = NativeTts::load(args, provider);
    state.engine = Some(if cuda {
        loaded.context("gpu_unavailable: CUDA speech could not initialize")?
    } else {
        loaded?
    });
    state.provider = provider.into();
    state.device = if cuda {
        "Model loaded · CUDA inference pending"
    } else {
        "CPU model loaded"
    }
    .into();
    Ok(())
}

fn synthesize_local(
    args: &Args,
    state: &mut EngineState,
    request: LocalSynthesisRequest<'_>,
    cancelled: &AtomicBool,
) -> Result<Option<Vec<i16>>> {
    if state.engine.is_none() {
        load_engine(args, state, request.device)?;
    }
    let samples = state.engine.as_ref().unwrap().synthesize(
        request.text,
        request.voice,
        request.speed,
        request.language,
        request.steps,
        cancelled,
    )?;
    if samples.is_none() || cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    verify_cuda(state)?;
    Ok(samples)
}

/// A CUDA choice that quietly ran on the processor is an error, not a slower success.
fn verify_cuda(state: &mut EngineState) -> Result<()> {
    if state.provider != "cuda" || state.cuda_proven {
        return Ok(());
    }
    anyhow::ensure!(
        reader_core::cuda::onnx_cuda_verified(),
        "gpu_unavailable: CUDA was requested but this worker could not prove its own NVIDIA allocation after inference"
    );
    state.cuda_proven = true;
    state.device = "CUDA verified · Sherpa provider + NVIDIA allocation".into();
    Ok(())
}

fn emit_local_audio(
    job_id: &str,
    generation: u64,
    sentence: u32,
    unit: u32,
    state: &EngineState,
    samples: &[i16],
    cancelled: &AtomicBool,
) -> Result<bool> {
    const CHUNK: usize = 4096;
    let total = samples.len();
    let rate = state.engine.as_ref().unwrap().sample_rate;
    for (index, chunk) in samples.chunks(CHUNK).enumerate() {
        if cancelled.load(Ordering::Acquire) {
            return Ok(false);
        }
        let final_chunk = (index + 1) * CHUNK >= total;
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        write_pcm_frame(
            &mut lock,
            &PcmHeader {
                job_id: job_id.into(),
                generation,
                sentence,
                unit,
                sample_rate: rate,
                sample_offset: (index * CHUNK) as u64,
                final_chunk,
                sample_count: chunk.len() as u32,
            },
            chunk,
        )?;
    }
    Ok(true)
}

fn engine_label(args: &Args) -> &'static str {
    if args.own_voice {
        "sherpa-onnx-own-v1.13.8"
    } else if args.provider == "local_supertonic" {
        "sherpa-onnx-supertonic-v1.13.8"
    } else {
        "sherpa-onnx-kokoro-v1.13.8"
    }
}

fn emit_local_ready(args: &Args, job_id: &str, state: &EngineState) -> Result<()> {
    emit(&WorkerEvent::Ready {
        incarnation: job_id.into(),
        engine: engine_label(args).into(),
        device: state.device.clone(),
    })
}

fn synthesize_remote(
    args: &Args,
    client: &reqwest::blocking::Client,
    request: SynthesisRequest<'_>,
    cancelled: &AtomicBool,
) -> Result<()> {
    emit(&WorkerEvent::Ready {
        incarnation: request.job_id.into(),
        engine: "OpenAI-compatible speech".into(),
        device: "Remote provider".into(),
    })?;
    remote_stream_with_retry(
        args,
        client,
        request.text,
        request.voice,
        request.speed,
        cancelled,
        |chunk, rate, offset, final_chunk| {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            write_pcm_frame(
                &mut lock,
                &PcmHeader {
                    job_id: request.job_id.into(),
                    generation: request.generation,
                    sentence: request.sentence,
                    unit: request.unit,
                    sample_rate: rate,
                    sample_offset: offset,
                    final_chunk,
                    sample_count: chunk.len() as u32,
                },
                chunk,
            )
        },
    )
    .map(|_| ())
}

/// Trusts the phone's own certificates. The default verifier asks Android through
/// Java, which this process does not have.
fn system_roots(builder: reqwest::blocking::ClientBuilder) -> reqwest::blocking::ClientBuilder {
    #[cfg(target_os = "android")]
    {
        let folders = [
            "/apex/com.android.conscrypt/cacerts",
            "/system/etc/security/cacerts",
        ];
        let certificates: Vec<_> = folders
            .iter()
            .filter_map(|folder| std::fs::read_dir(folder).ok())
            .map(|files| {
                files
                    .flatten()
                    .filter_map(|file| std::fs::read(file.path()).ok())
                    .filter_map(|pem| reqwest::Certificate::from_pem(&pem).ok())
                    .collect::<Vec<_>>()
            })
            .find(|certificates| !certificates.is_empty())
            .unwrap_or_default();
        builder.tls_certs_only(certificates)
    }
    #[cfg(not(target_os = "android"))]
    builder
}

fn main() -> Result<()> {
    // ONNX Runtime reports usage to Microsoft unless told not to before it loads.
    std::env::set_var("ORT_DISABLE_TELEMETRY", "1");
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let budgets = request_budgets(&args);
    let client = system_roots(reqwest::blocking::Client::builder())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(budgets.connect)
        .build()?;
    let mut state = EngineState::default();
    let control = Arc::new(Mutex::new(WorkerControl::default()));
    let cancelled = Arc::new(AtomicBool::new(false));
    let input = start_control_reader(Arc::clone(&control), Arc::clone(&cancelled));
    let mut waiting = None;
    while let Some(message) = waiting.take().or_else(|| input.recv().ok()) {
        let request = match message {
            InputMessage::Request(request) => request,
            InputMessage::Error(error) => bail!("reading worker request: {error}"),
        };
        let cold = matches!(request, WorkerRequest::Prepare { .. }) && state.engine.is_none();
        activate_request(&request, &control, &cancelled);
        let stop = process_request(&args, &client, &mut state, &cancelled, request.clone());
        finish_request(&request, &control, &cancelled);
        if stop? {
            break;
        }
        if cold {
            // Text that is already there compiles the same programs, and must not wait for this.
            waiting = input.recv_timeout(WARM_UP_AFTER).ok();
            if waiting.is_none() {
                if let Err(error) = warm_up(&state) {
                    tracing::warn!("preparing the graphics programs failed: {error:#}");
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn native_paths_accept_canonical_drive_and_unc_paths() {
        for (input, expected) in [
            (r"\\?\C:\models\kokoro", r"C:\models\kokoro"),
            (r"\\?\UNC\host\models\kokoro", r"\\host\models\kokoro"),
            (r"C:\models\kokoro", r"C:\models\kokoro"),
        ] {
            assert_eq!(
                super::cstr_path(std::path::Path::new(input))
                    .unwrap()
                    .to_str()
                    .unwrap(),
                expected
            );
        }
    }

    use super::*;
    #[test]
    fn supertonic_steps_use_explicit_value_or_sherpa_default() {
        assert_eq!(generation_steps(None), 5);
        assert_eq!(generation_steps(Some(0)), 5);
        assert_eq!(generation_steps(Some(12)), 12);
    }
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn provider_503() -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&request);
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            }
        });
        (format!("http://{address}/v1"), server)
    }

    fn remote_args(base_url: String, fallback_to_local: bool) -> Args {
        Args {
            model_dir: PathBuf::new(),
            own_voice: false,
            runtime_dir: PathBuf::new(),
            device: "cpu".into(),
            threads: 2,
            library: None,
            webgpu: false,
            provider: "openai_compatible".into(),
            base_url: Some(base_url),
            model: Some("fixture-model".into()),
            remote_voice: Some("alloy".into()),
            format: "pcm".into(),
            fallback_to_local,
            fallback_provider: "local_kokoro".into(),
            request_connect_timeout_secs: 3,
            request_queue_timeout_secs: 30,
            request_cold_model_load_timeout_secs: 180,
            request_warm_model_load_timeout_secs: 30,
            request_warm_inference_timeout_secs: 60,
            request_stream_inactivity_timeout_secs: 60,
            request_total_timeout_secs: 300,
        }
    }

    fn remote_failure(args: &Args) -> anyhow::Result<()> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(request_budgets(args).connect)
            .build()?;
        remote_stream_with_retry(
            args,
            &client,
            "fixture text",
            "alloy",
            1.0,
            &AtomicBool::new(false),
            |_, _, _, _| Ok(()),
        )
        .map(|_| ())
    }

    #[test]
    fn cancellation_before_queued_synthesis_is_consumed_but_late_cancel_is_ignored() {
        let control = Mutex::new(WorkerControl::default());
        let canceled = AtomicBool::new(false);
        let key = JobKey {
            id: "request-a".into(),
            generation: 7,
        };
        {
            let mut state = control.lock().unwrap();
            record_cancel(key.clone(), &mut state, &canceled);
            assert!(state.canceled.contains(&key));
        }
        let request = WorkerRequest::Synthesize {
            job_id: key.id.clone(),
            generation: key.generation,
            sentence: 0,
            unit: 0,
            text: "hello".into(),
            voice: "af_heart".into(),
            steps: None,
            language: "en-us".into(),
            speed: 1.0,
            device: "cpu".into(),
        };
        activate_request(&request, &control, &canceled);
        assert!(canceled.load(Ordering::Acquire));
        finish_request(&request, &control, &canceled);
        assert!(!canceled.load(Ordering::Acquire));
        {
            let mut state = control.lock().unwrap();
            record_cancel(key.clone(), &mut state, &canceled);
            assert!(!state.canceled.contains(&key));
        }
        activate_request(&request, &control, &canceled);
        assert!(!canceled.load(Ordering::Acquire));
    }

    #[test]
    fn pcm_response_streams_before_provider_finishes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (sent_tx, sent_rx) = mpsc::channel();
        let (server_tx, server_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            let headers = String::from_utf8(head).unwrap();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            let mut request_body = vec![0; content_length];
            stream.read_exact(&mut request_body).unwrap();
            assert!(serde_json::from_slice::<serde_json::Value>(&request_body).is_ok());
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            let first = vec![0x11; 8194];
            write!(stream, "{:x}\r\n", first.len()).unwrap();
            stream.write_all(&first).unwrap();
            stream.write_all(b"\r\n").unwrap();
            stream.flush().unwrap();
            server_tx.send(()).unwrap();
            sent_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .expect("worker should yield first PCM before response end");
            let last = [0x22; 2];
            write!(stream, "{:x}\r\n", last.len()).unwrap();
            stream.write_all(&last).unwrap();
            stream.write_all(b"\r\n0\r\n\r\n").unwrap();
        });
        let args = Args {
            model_dir: PathBuf::new(),
            own_voice: false,
            runtime_dir: PathBuf::new(),
            device: "cpu".into(),
            threads: 2,
            library: None,
            webgpu: false,
            provider: "openai_compatible".into(),
            base_url: Some(format!("http://{address}/v1")),
            model: Some("mock".into()),
            remote_voice: Some("alloy".into()),
            format: "pcm".into(),
            fallback_to_local: false,
            fallback_provider: "local_kokoro".into(),
            request_connect_timeout_secs: 3,
            request_queue_timeout_secs: 30,
            request_cold_model_load_timeout_secs: 180,
            request_warm_model_load_timeout_secs: 30,
            request_warm_inference_timeout_secs: 60,
            request_stream_inactivity_timeout_secs: 60,
            request_total_timeout_secs: 300,
        };
        let client = reqwest::blocking::Client::new();
        let cancelled = AtomicBool::new(false);
        let mut first = false;
        let mut final_packet = false;
        let (_, total) = remote_stream(
            &args,
            (&client, std::time::Duration::from_secs(3)),
            "hello",
            "alloy",
            1.0,
            &cancelled,
            |samples, rate, offset, last| {
                assert_eq!(rate, 24_000);
                if !first {
                    assert_eq!(samples.len(), 4096);
                    assert_eq!(offset, 0);
                    first = true;
                    server_rx
                        .recv_timeout(std::time::Duration::from_secs(3))
                        .unwrap();
                    sent_tx.send(()).unwrap();
                } else {
                    final_packet = last;
                    assert_eq!(offset, 4096);
                }
                Ok(())
            },
        )
        .unwrap();
        server.join().unwrap();
        assert!(first);
        assert!(final_packet);
        assert_eq!(total, 4098);
    }

    #[test]
    fn repeated_503_uses_local_speech_only_when_opted_in() {
        let (base_url, server) = provider_503();
        let args = remote_args(base_url, true);
        let remote_error = remote_failure(&args).unwrap_err();
        assert!(is_transient_remote_error(&remote_error));
        let output = run_local_fallback(remote_error, args.fallback_to_local, || {
            Ok("local speech fixture")
        })
        .unwrap();
        server.join().unwrap();
        assert_eq!(output, "local speech fixture");
    }

    #[test]
    fn repeated_503_does_not_use_local_speech_when_fallback_is_disabled() {
        let (base_url, server) = provider_503();
        let args = remote_args(base_url, false);
        let remote_error = remote_failure(&args).unwrap_err();
        let local_called = std::cell::Cell::new(false);
        assert!(
            run_local_fallback(remote_error, args.fallback_to_local, || {
                local_called.set(true);
                Ok("must not run")
            })
            .is_err()
        );
        server.join().unwrap();
        assert!(!local_called.get());
    }
}
