//! Streaming transducers through Sherpa-ONNX, the runtime that also reads text aloud. It runs
//! them on the processor: a piece of sound is too small to be worth a graphics card.
use anyhow::{Context, Result};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::null;

const SAMPLE_RATE: c_int = 16_000;
/// Silence after the last word, so that the model writes it instead of waiting for more.
const TAIL: usize = SAMPLE_RATE as usize * 3 / 5;

type Recognizer = *const c_void;
type Stream = *const c_void;

pub fn library_path(runtime: &Path) -> PathBuf {
    // Join components separately: Windows does not load a library by a path with slashes.
    if cfg!(windows) {
        runtime.join("lib").join("sherpa-onnx-c-api.dll")
    } else if cfg!(target_os = "android") {
        runtime.join("libsherpa-onnx-c-api.so")
    } else {
        runtime.join("lib").join("libsherpa-onnx-c-api.so")
    }
}

// The C structures of Sherpa-ONNX 1.13.8, in their order. The load checks the version.
#[repr(C)]
struct Config {
    sample_rate: c_int,
    features: c_int,
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
    paraformer: [*const c_char; 2],
    zipformer2_ctc: *const c_char,
    tokens: *const c_char,
    threads: c_int,
    provider: *const c_char,
    debug: c_int,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buffer: *const c_char,
    tokens_buffer_size: c_int,
    nemo_ctc: *const c_char,
    tone_ctc: *const c_char,
    decoding_method: *const c_char,
    max_active_paths: c_int,
    endpoints: c_int,
    endpoint_rules: [f32; 3],
    hotwords_file: *const c_char,
    hotwords_score: f32,
    fst_graph: *const c_char,
    fst_max_active: c_int,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: f32,
    hotwords_buffer: *const c_char,
    hotwords_buffer_size: c_int,
    homophones: [*const c_char; 3],
}

/// Only the first field is read.
#[repr(C)]
struct Answer {
    text: *const c_char,
}

struct Api {
    destroy: unsafe extern "C" fn(Recognizer),
    open: unsafe extern "C" fn(Recognizer) -> Stream,
    close: unsafe extern "C" fn(Stream),
    accept: unsafe extern "C" fn(Stream, c_int, *const f32, c_int),
    ready: unsafe extern "C" fn(Recognizer, Stream) -> c_int,
    decode: unsafe extern "C" fn(Recognizer, Stream),
    answer: unsafe extern "C" fn(Recognizer, Stream) -> *const Answer,
    free: unsafe extern "C" fn(*const Answer),
}

pub struct Sherpa {
    api: Api,
    recognizer: Recognizer,
    /// The line being spoken, and what of it was already answered.
    line: Option<(Stream, String)>,
    /// Never unloaded: their threads may still run. The process ends soon after.
    _libraries: std::mem::ManuallyDrop<[Library; 2]>,
}

fn open_library(path: &Path) -> Result<Library> {
    // SAFETY: the app ships this library.
    #[cfg(windows)]
    let library = unsafe {
        // Its own folder first, before the copy of ONNX Runtime that comes with Windows.
        const SEARCH: u32 = 0x0000_0100 | 0x0000_1000;
        libloading::os::windows::Library::load_with_flags(path, SEARCH).map(Library::from)
    };
    #[cfg(not(windows))]
    let library = unsafe { Library::new(path) };
    library.with_context(|| format!("loading {}", path.display()))
}

impl Sherpa {
    /// `model` is the encoder; its other files are beside it, see [`crate::models::parts`].
    pub fn load(runtime: &Path, model: &Path) -> Result<Self> {
        let library = library_path(&runtime.components().collect::<PathBuf>());
        let onnx = open_library(&library.with_file_name(if cfg!(windows) {
            "onnxruntime.dll"
        } else {
            "libonnxruntime.so"
        }))?;
        let library = open_library(&library)?;
        // SAFETY: the signatures are those of the version that is checked first.
        unsafe {
            let version = library
                .get::<unsafe extern "C" fn() -> *const c_char>(b"SherpaOnnxGetVersionStr")?;
            let version = CStr::from_ptr(version()).to_string_lossy();
            anyhow::ensure!(
                version.contains("1.13.8"),
                "unsupported Sherpa-ONNX version {version}"
            );
            let create = library.get::<unsafe extern "C" fn(*const Config) -> Recognizer>(
                b"SherpaOnnxCreateOnlineRecognizer",
            )?;
            let api = Api {
                destroy: *library.get(b"SherpaOnnxDestroyOnlineRecognizer")?,
                open: *library.get(b"SherpaOnnxCreateOnlineStream")?,
                close: *library.get(b"SherpaOnnxDestroyOnlineStream")?,
                accept: *library.get(b"SherpaOnnxOnlineStreamAcceptWaveform")?,
                ready: *library.get(b"SherpaOnnxIsOnlineStreamReady")?,
                decode: *library.get(b"SherpaOnnxDecodeOnlineStream")?,
                answer: *library.get(b"SherpaOnnxGetOnlineStreamResult")?,
                free: *library.get(b"SherpaOnnxDestroyOnlineRecognizerResult")?,
            };
            let mut files = Vec::new();
            for file in std::iter::once(model.to_owned()).chain(crate::models::parts(model)) {
                anyhow::ensure!(file.is_file(), "model file is missing: {}", file.display());
                files.push(CString::new(file.to_string_lossy().into_owned())?);
            }
            let [encoder, decoder, joiner, tokens] = files.as_slice() else {
                anyhow::bail!("this model has other files than Sherpa-ONNX needs");
            };
            let config = Config {
                sample_rate: SAMPLE_RATE,
                features: 80,
                encoder: encoder.as_ptr(),
                decoder: decoder.as_ptr(),
                joiner: joiner.as_ptr(),
                paraformer: [null(); 2],
                zipformer2_ctc: null(),
                tokens: tokens.as_ptr(),
                // The pieces are so small that more threads mostly wait for each other.
                threads: 1,
                provider: c"cpu".as_ptr(),
                debug: 0,
                // Without it, the library opens the encoder one time more to find out.
                model_type: c"zipformer2".as_ptr(),
                modeling_unit: null(),
                bpe_vocab: null(),
                tokens_buffer: null(),
                tokens_buffer_size: 0,
                nemo_ctc: null(),
                tone_ctc: null(),
                decoding_method: c"greedy_search".as_ptr(),
                max_active_paths: 4,
                endpoints: 0,
                endpoint_rules: [0.0; 3],
                hotwords_file: null(),
                hotwords_score: 0.0,
                fst_graph: null(),
                fst_max_active: 0,
                rule_fsts: null(),
                rule_fars: null(),
                blank_penalty: 0.0,
                hotwords_buffer: null(),
                hotwords_buffer_size: 0,
                homophones: [null(); 3],
            };
            let recognizer = create(&config);
            anyhow::ensure!(
                !recognizer.is_null(),
                "Sherpa-ONNX could not open the model"
            );
            Ok(Self {
                api,
                recognizer,
                line: None,
                _libraries: std::mem::ManuallyDrop::new([library, onnx]),
            })
        }
    }

    /// Hears the next piece and returns the words that it added. `ends` finishes the line.
    pub fn stream_pcm16_16k(&mut self, samples: &[i16], ends: bool) -> Result<String> {
        let (stream, before) = match self.line.take() {
            Some(line) => line,
            // SAFETY: the recognizer lives as long as `self`.
            None => (unsafe { (self.api.open)(self.recognizer) }, String::new()),
        };
        anyhow::ensure!(!stream.is_null(), "Sherpa-ONNX could not start a line");
        let text = self.hear(stream, floats(samples), ends);
        let new = added(&before, &text).to_owned();
        if ends {
            // SAFETY: nothing uses the stream any more.
            unsafe { (self.api.close)(stream) };
        } else {
            self.line = Some((stream, text));
        }
        Ok(new)
    }

    /// A whole recording at once, apart from the line being spoken.
    pub fn transcribe_pcm16_16k(&self, samples: &[i16]) -> Result<String> {
        self.transcribe(floats(samples))
    }

    pub fn transcribe(&self, samples: Vec<f32>) -> Result<String> {
        // SAFETY: the recognizer lives as long as `self`, and the stream only in here.
        unsafe {
            let stream = (self.api.open)(self.recognizer);
            anyhow::ensure!(!stream.is_null(), "Sherpa-ONNX could not start a recording");
            let text = self.hear(stream, samples, true);
            (self.api.close)(stream);
            Ok(text.trim().to_owned())
        }
    }

    /// Everything that was said on this stream so far.
    fn hear(&self, stream: Stream, mut sound: Vec<f32>, ends: bool) -> String {
        if ends {
            sound.resize(sound.len() + TAIL, 0.0);
        }
        // SAFETY: both handles are valid, and the answer is freed once, after its text is copied.
        unsafe {
            (self.api.accept)(stream, SAMPLE_RATE, sound.as_ptr(), sound.len() as c_int);
            while (self.api.ready)(self.recognizer, stream) != 0 {
                (self.api.decode)(self.recognizer, stream);
            }
            let answer = (self.api.answer)(self.recognizer, stream);
            if answer.is_null() {
                return String::new();
            }
            let text = (*answer).text;
            let text = if text.is_null() {
                String::new()
            } else {
                CStr::from_ptr(text).to_string_lossy().into_owned()
            };
            (self.api.free)(answer);
            text
        }
    }
}

fn floats(samples: &[i16]) -> Vec<f32> {
    let float = |&sample| f32::from(sample) / 32_768.0;
    samples.iter().map(float).collect()
}

/// What `now` has after `before`. Half of a letter made of several bytes changes when the rest
/// arrives, so this goes by the part that is the same.
fn added<'a>(before: &str, now: &'a str) -> &'a str {
    let same = before
        .chars()
        .zip(now.chars())
        .take_while(|(old, new)| old == new)
        .map(|(_, new)| new.len_utf8())
        .sum::<usize>();
    &now[same..]
}

impl Drop for Sherpa {
    fn drop(&mut self) {
        // SAFETY: each handle is closed once, the streams before their recognizer.
        unsafe {
            if let Some((stream, _)) = self.line.take() {
                (self.api.close)(stream);
            }
            (self.api.destroy)(self.recognizer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_words_are_answered() {
        assert_eq!(added("", " Hello"), " Hello");
        assert_eq!(added(" Hello", " Hello, world"), ", world");
        assert_eq!(added(" Hello", " Hello"), "");
        assert_eq!(added("你", "你好"), "好");
    }

    /// The size of `SherpaOnnxOnlineRecognizerConfig` in the 1.13.8 header.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn the_config_has_the_size_that_the_library_reads() {
        assert_eq!(std::mem::offset_of!(Config, tokens), 56);
        assert_eq!(std::mem::offset_of!(Config, decoding_method), 144);
        assert_eq!(std::mem::size_of::<Config>(), 272);
    }
}
