//! Voices that sherpa-onnx speaks: Kokoro, Supertonic, mesm-tts and those people add themselves.
use crate::Args;
use anyhow::{bail, Context, Result};
use libloading::Library;
use reader_core::own::{Kind, Voice};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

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
/// Not used. Sherpa expects its place in `Model`.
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

pub struct NativeTts {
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
    pub sample_rate: u32,
    supertonic: bool,
    own: Option<Kind>,
    /// How much louder to play it.
    gain: f32,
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
    pub fn load(args: &Args, provider: &str, own: Option<Voice>) -> Result<Self> {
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
        if own.as_ref().is_some_and(|own| own.kind == Kind::Vits) {
            let [model, tokens, data_dir] = [0, 2, 3].map(|index| paths[index].as_ptr());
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
            gain: own
                .as_ref()
                .map_or(1.0, |own| 10f32.powf(own.gain_db / 20.0)),
            own: own.map(|own| own.kind),
            chinese: chinese.is_file(),
        })
    }

    /// The one to warm up with.
    pub fn usual_voice(&self) -> &'static str {
        if self.supertonic || self.own.is_some() {
            "sid:0"
        } else {
            "af_heart"
        }
    }

    pub fn synthesize(
        &self,
        text: &str,
        voice: &str,
        speed: f32,
        language: &str,
        steps: Option<u32>,
        cancelled: &AtomicBool,
    ) -> Result<Option<Vec<i16>>> {
        let (sid, lang) = if let Some(kind) = self.own {
            // A voice with a name has a file of its own, which holds no other.
            let sid = voice.strip_prefix("sid:").map_or(Ok(0), str::parse::<i32>);
            let sid = sid.with_context(|| format!("unsupported voice '{voice}'"))?;
            let code = reader_core::routing::primary(language);
            // Plain `en` is British to eSpeak. The other kinds know their language themselves.
            let british = kind == Kind::Kokoro && code == "en";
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
            .map(|sample| crate::local::loudness(louder(*sample, self.gain)))
            .collect();
        unsafe { (self.destroy_audio)(generated) };
        Ok(Some(output))
    }
}

/// What would be too loud is bent, not cut off, which would crackle.
fn louder(sample: f32, gain: f32) -> f32 {
    const BEND: f32 = 0.9;
    let sample = sample * gain;
    let over = sample.abs() - BEND;
    if gain == 1.0 || over <= 0.0 {
        return sample;
    }
    (BEND + (1.0 - BEND) * (over / (1.0 - BEND)).tanh()).copysign(sample)
}

/// Writes out what the rules for pronunciation do not read, for the mesm-tts voices: prices, dates
/// and addresses, and times, which they would leave out.
pub fn spell_out(text: &str) -> String {
    use ptts::preprocess::{normalize_text, Lang, Rules};
    let text = normalize_text(text, Lang::En, Rules::DEFAULT);
    let letters: Vec<char> = text.chars().collect();
    let digit = |at: Option<usize>| {
        at.and_then(|at| letters.get(at))
            .is_some_and(char::is_ascii_digit)
    };
    let mut result = String::with_capacity(text.len());
    let mut skip = false;
    for (at, letter) in letters.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        let time = *letter == ':'
            && digit(at.checked_sub(1))
            && digit(Some(at + 1))
            && digit(Some(at + 2))
            && !digit(Some(at + 3));
        match (time, letters.get(at + 1)) {
            (true, Some('0')) => {
                result.push_str(" oh ");
                skip = true;
            }
            (true, _) => result.push(' '),
            _ => result.push(*letter),
        }
    }
    result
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
        .unwrap_or(reader_core::routing::SUPERTONIC_STEPS)
        .min(i32::MAX as u32) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn native_paths_accept_canonical_drive_and_unc_paths() {
        for (input, expected) in [
            (r"\\?\C:\models\kokoro", r"C:\models\kokoro"),
            (r"\\?\UNC\host\models\kokoro", r"\\host\models\kokoro"),
            (r"C:\models\kokoro", r"C:\models\kokoro"),
        ] {
            assert_eq!(
                cstr_path(Path::new(input)).unwrap().to_str().unwrap(),
                expected
            );
        }
    }

    #[test]
    fn supertonic_steps_use_the_chosen_value_or_the_one_in_settings() {
        assert_eq!(generation_steps(None), 5);
        assert_eq!(generation_steps(Some(0)), 5);
        assert_eq!(generation_steps(Some(12)), 12);
    }

    #[test]
    fn times_and_prices_are_written_the_way_they_are_said() {
        for (written, said) in [
            ("Meet me at 3:30, OK?", "Meet me at 3 30, OK?"),
            ("It is 10:05.", "It is 10 oh 5."),
            ("At 7:00 sharp", "At 7 o'clock sharp"),
            ("It costs $5.", "It costs 5 dollars."),
            ("Hello there!", "Hello there!"),
        ] {
            assert_eq!(spell_out(written), said);
        }
    }

    #[test]
    fn a_loud_voice_bends_instead_of_breaking() {
        assert_eq!(louder(0.95, 1.0), 0.95);
        assert_eq!(louder(0.2, 2.0), 0.4);
        assert!((0.9..1.0).contains(&louder(0.6, 2.0)));
        assert_eq!(louder(-0.6, 2.0), -louder(0.6, 2.0));
    }
}
