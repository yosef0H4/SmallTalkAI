use anyhow::{Context, Result};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

// The Android keyboard compiles this file too (android/rust); it only decodes
// in-memory PCM, so the WAV path and its desktop audio helpers stay desktop-only.
#[cfg(not(target_os = "android"))]
use crate::capture::audio::{downmix_interleaved, LinearResampler};
#[cfg(not(target_os = "android"))]
use crate::infer::chunks::SAMPLE_RATE;

type Handle = *mut c_void;
type Free = unsafe extern "C" fn(Handle);

// Join components separately: LoadLibraryExW with LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
// rejects paths containing forward slashes.
pub fn library_path(runtime: &Path) -> PathBuf {
    if cfg!(windows) {
        runtime.join("bin").join("crispasr.dll")
    } else if cfg!(target_os = "android") {
        // The APK native-library directory holds the libraries directly.
        runtime.join("libcrispasr.so")
    } else {
        runtime.join("lib").join("libcrispasr.so")
    }
}

// The CPU, CUDA, and Vulkan distributions use the same C ABI.
fn gpu_backend(runtime: &Path) -> Result<Option<(&'static CStr, &'static CStr)>> {
    if cfg!(target_os = "android") {
        anyhow::ensure!(
            runtime.join("libggml-vulkan.so").is_file(),
            "gpu_unavailable: Android Vulkan backend is missing"
        );
        return Ok(Some((c"vulkan", c"Vulkan0")));
    }
    let library = |linux: &str, windows: &str| {
        runtime
            .join(if cfg!(windows) { windows } else { linux })
            .is_file()
    };
    if library("lib/libggml-cuda.so.1", "bin/ggml-cuda.dll") {
        return Ok(Some((c"cuda", c"CUDA0")));
    }
    if library("lib/libggml-vulkan.so.1", "bin/ggml-vulkan.dll") {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let gpu = super::parakeet_native::pin_crispasr_vulkan_adapter()?;
            tracing::info!(%gpu, "requested CrispASR Vulkan adapter");
        }
        return Ok(Some((c"vulkan", c"Vulkan0")));
    }
    Ok(None)
}

/// Sets a variable that the native library reads. A value from outside wins.
fn set_native_env(key: &str, value: &str) -> Result<()> {
    if std::env::var_os(key).is_some() {
        return Ok(());
    }
    #[cfg(windows)]
    unsafe {
        super::parakeet_native::set_windows_native_env(key, value)?;
    }
    #[cfg(not(windows))]
    std::env::set_var(key, value);
    Ok(())
}

// ABI from CrispASR v0.8.61. Version 1 uses the runtime's defaults for
// flash attention and layer offload.
#[repr(C)]
struct OpenParams {
    abi_version: c_int,
    threads: c_int,
    use_gpu: c_int,
    verbosity: c_int,
    reserved: [c_int; 8],
}

pub struct CrispAsr {
    session: NonNull<c_void>,
    language: CString,
    close: Free,
    decode: unsafe extern "C" fn(Handle, *const f32, c_int, *const c_char) -> Handle,
    segment_count: unsafe extern "C" fn(Handle) -> c_int,
    segment_text: unsafe extern "C" fn(Handle, c_int) -> *const c_char,
    free_result: Free,
    // Never unload: ggml-cpu uses the OpenMP runtime, whose idle pool threads
    // crash the worker (0xC0000005) if FreeLibrary unmaps their code. The
    // worker process exit releases the mapping.
    _library: std::mem::ManuallyDrop<Library>,
}

/// Loads the build of ggml's processor code that suits these cores. It has the same library name
/// as the one every phone can run, so the engine then uses it instead of loading that one.
#[cfg(target_os = "android")]
fn preload_processor_library(engine: &Path) {
    use std::arch::is_aarch64_feature_detected;
    if !is_aarch64_feature_detected!("dotprod") {
        return;
    }
    let builds: &[&str] = if is_aarch64_feature_detected!("i8mm") {
        &["libggml-cpu-i8mm.so", "libggml-cpu-dotprod.so"]
    } else {
        &["libggml-cpu-dotprod.so"]
    };
    for name in builds {
        let path = engine.with_file_name(name);
        if !path.is_file() {
            continue;
        }
        // SAFETY: the app ships this library, and it only uses instructions checked above.
        match unsafe { Library::new(&path) } {
            Ok(library) => {
                tracing::info!(name, "processor code for newer cores");
                // The engine uses it until the process ends.
                std::mem::forget(library);
                return;
            }
            Err(error) => tracing::warn!(name, %error, "loading processor code"),
        }
    }
}

impl CrispAsr {
    pub fn set_language(&mut self, language: &str) -> Result<()> {
        self.language = CString::new(language)?;
        Ok(())
    }

    pub fn load(
        runtime: &Path,
        model: &Path,
        use_gpu: bool,
        language: &str,
        threads: Option<usize>,
    ) -> Result<Self> {
        let path = library_path(runtime);
        let engine = crate::models::crispasr_backend(model)
            .map(CString::new)
            .transpose()?;
        let model = CString::new(model.to_string_lossy().as_bytes())?;
        let language = CString::new(language)?;
        let backend = if use_gpu { gpu_backend(runtime)? } else { None };
        let most = if cfg!(target_os = "android") { 4 } else { 8 };
        let threads = threads.unwrap_or(super::processor::fast_cores().min(most));
        let params = OpenParams {
            abi_version: 1,
            threads: threads as c_int,
            use_gpu: c_int::from(backend.is_some()),
            verbosity: 1,
            reserved: [0; 8],
        };

        // Resolve all symbols before opening the session so an incompatible
        // library cannot leave a live model behind.
        unsafe {
            #[cfg(windows)]
            let library: Library = {
                use libloading::os::windows::{
                    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                };
                libloading::os::windows::Library::load_with_flags(
                    &path,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
                .map(Into::into)
                .with_context(|| format!("loading {}", path.display()))?
            };
            #[cfg(target_os = "android")]
            preload_processor_library(&path);
            #[cfg(not(windows))]
            let library =
                Library::new(&path).with_context(|| format!("loading {}", path.display()))?;
            let open = library.get::<unsafe extern "C" fn(
                *const c_char,
                *const c_char,
                *const OpenParams,
            ) -> Handle>(b"crispasr_session_open_with_params")?;
            let close = *library.get(b"crispasr_session_close")?;
            let decode = *library.get(b"crispasr_session_transcribe_lang")?;
            let segment_count = *library.get(b"crispasr_session_result_n_segments")?;
            let segment_text = *library.get(b"crispasr_session_result_segment_text")?;
            let free_result = *library.get(b"crispasr_session_result_free")?;
            if let Some((backend, device)) = backend {
                let set_backend = library
                    .get::<unsafe extern "C" fn(*const c_char)>(b"crispasr_set_gpu_backend")?;
                // Windows DLLs export each symbol from its own module: the
                // registry lives in ggml.dll and device accessors in ggml-base.dll.
                #[cfg(windows)]
                let (ggml, ggml_base) = (
                    Library::new(path.with_file_name("ggml.dll"))?,
                    Library::new(path.with_file_name("ggml-base.dll"))?,
                );
                #[cfg(not(windows))]
                let (ggml, ggml_base) = (&library, &library);
                let by_name = ggml
                    .get::<unsafe extern "C" fn(*const c_char) -> Handle>(
                        b"ggml_backend_dev_by_name",
                    )
                    .context("resolving ggml_backend_dev_by_name")?;
                let description = ggml_base
                    .get::<unsafe extern "C" fn(Handle) -> *const c_char>(
                        b"ggml_backend_dev_description",
                    )
                    .context("resolving ggml_backend_dev_description")?;
                let native = NonNull::new(by_name(device.as_ptr())).with_context(|| {
                    format!(
                        "gpu_unavailable: CrispASR cannot find {}",
                        device.to_string_lossy()
                    )
                })?;
                let name = CStr::from_ptr(description(native.as_ptr())).to_string_lossy();
                tracing::info!(backend = %backend.to_string_lossy(), gpu = %name, "CrispASR GPU");
                set_backend(backend.as_ptr());
            }
            if backend.is_some() {
                // Reuses the decoder graph between words: about a fifth less time on Vulkan
                // with the same text. On the CPU the text can change, so it stays off there.
                set_native_env("CRISPASR_COHERE_V2_GRAPH_CACHE", "1")?;
            }
            let session = NonNull::new(open(
                model.as_ptr(),
                engine
                    .as_ref()
                    .map_or(std::ptr::null(), |name| name.as_ptr()),
                &params,
            ))
            .context("CrispASR could not open the model")?;
            // Only the text is used, and some models work out word times separately.
            if let Ok(word_times) = library.get::<unsafe extern "C" fn(Handle, c_int) -> c_int>(
                b"crispasr_session_set_word_timestamps",
            ) {
                word_times(session.as_ptr(), 0);
            }
            Ok(Self {
                session,
                language,
                close,
                decode,
                segment_count,
                segment_text,
                free_result,
                _library: std::mem::ManuallyDrop::new(library),
            })
        }
    }

    pub fn transcribe_pcm16_16k(&self, samples: &[i16]) -> Result<String> {
        let pcm = samples
            .iter()
            .map(|&sample| f32::from(sample) / 32768.0)
            .collect::<Vec<_>>();
        self.transcribe(&pcm)
    }

    #[cfg(not(target_os = "android"))]
    pub fn transcribe_wav(&self, path: &Path) -> Result<String> {
        let mut wav = hound::WavReader::open(path).context("opening WAV for Cohere")?;
        let spec = wav.spec();
        anyhow::ensure!(
            spec.channels > 0 && spec.sample_rate > 0,
            "invalid WAV format"
        );
        let pcm: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<_, _>>()?,
            hound::SampleFormat::Int => {
                let scale = 2_f32.powi(i32::from(spec.bits_per_sample) - 1);
                wav.samples::<i32>()
                    .map(|sample| sample.map(|value| value as f32 / scale))
                    .collect::<Result<_, _>>()?
            }
        };
        let mono = downmix_interleaved(&pcm, spec.channels.into());
        if spec.sample_rate == SAMPLE_RATE {
            return self.transcribe(&mono);
        }
        let samples = LinearResampler::new(spec.sample_rate, SAMPLE_RATE).process(&mono);
        self.transcribe(&samples)
    }

    fn transcribe(&self, pcm: &[f32]) -> Result<String> {
        if pcm.is_empty() {
            return Ok(String::new());
        }
        let count = c_int::try_from(pcm.len()).context("audio exceeds CrispASR sample limit")?;
        // The result owns its UTF-8 segment strings until free_result.
        unsafe {
            let result = NonNull::new((self.decode)(
                self.session.as_ptr(),
                pcm.as_ptr(),
                count,
                self.language.as_ptr(),
            ))
            .context("CrispASR transcription failed")?;
            let mut segments = Vec::new();
            for index in 0..(self.segment_count)(result.as_ptr()) {
                let text = (self.segment_text)(result.as_ptr(), index);
                if !text.is_null() {
                    let text = CStr::from_ptr(text).to_string_lossy();
                    if !text.trim().is_empty() {
                        segments.push(text.trim().to_owned());
                    }
                }
            }
            (self.free_result)(result.as_ptr());
            Ok(segments.join(" "))
        }
    }
}

impl Drop for CrispAsr {
    fn drop(&mut self) {
        unsafe { (self.close)(self.session.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_library_path_uses_only_backslashes() {
        let path = library_path(Path::new(r"C:\SmallTalkAI\crispasr-cpu-windows"));
        assert_eq!(
            path.to_str().unwrap(),
            r"C:\SmallTalkAI\crispasr-cpu-windows\bin\crispasr.dll"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_library_path_points_at_shared_object() {
        let path = library_path(Path::new("/opt/crispasr"));
        assert_eq!(path, Path::new("/opt/crispasr/lib/libcrispasr.so"));
    }
}
