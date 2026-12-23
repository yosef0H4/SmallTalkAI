//! JNI bridge for the Android dictation keyboard.
//!
//! Text transforms, chunking, stuck-worker deadlines and the CrispASR loader are the
//! desktop sources, compiled here unchanged; only the JNI glue is Android-only.

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jdouble, jfloat, jint, jlong, jstring};
use jni::JNIEnv;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

#[path = "../../../src/common/text_transform.rs"]
mod text_transform;

#[path = "../../../src/common/dictation_waveform.rs"]
mod dictation_waveform;

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_waveform(
    mut env: JNIEnv,
    _class: JClass,
    level: jfloat,
    bars: jint,
) -> jstring {
    let mut levels = vec![0.0; bars.clamp(2, 64) as usize];
    dictation_waveform::centered_levels(&mut levels, level);
    new_string(&mut env, &dictation_waveform::glyphs(&levels))
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_meterLevel(
    _env: JNIEnv,
    _class: JClass,
    rms: jfloat,
    previous: jfloat,
) -> jfloat {
    dictation_waveform::smoothed_level(dictation_waveform::rms_dbfs(rms), previous)
}

#[allow(dead_code)]
#[path = "../../../reader/crates/reader-core/src/provider_prompts.rs"]
mod provider_prompts;

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_transcriptionPrompt(
    mut env: JNIEnv,
    _class: JClass,
    model: JString,
    prompt: JString,
) -> jstring {
    let model = string(&mut env, &model);
    let prompt = string(&mut env, &prompt);
    match provider_prompts::transcription(&model, &prompt) {
        Some(prompt) => new_string(&mut env, prompt),
        None => std::ptr::null_mut(),
    }
}

#[allow(dead_code)]
#[path = "../../../src/common/stuck_deadline.rs"]
mod stuck_deadline;

// Without this, Linux looks inside a "src/infer" folder that does not exist.
#[path = "."]
mod infer {
    #[path = "../../../src/infer/chunks.rs"]
    pub mod chunks;
    #[path = "../../../src/infer/crispasr.rs"]
    pub mod crispasr;
    #[cfg(target_os = "android")]
    #[allow(dead_code)]
    #[path = "../../../src/infer/parakeet_native.rs"]
    pub mod parakeet_native;
    #[path = "../../../reader/crates/reader-core/src/processor.rs"]
    pub mod processor;
}

use infer::{
    chunks::{
        append_chunk_text, next_pcm_chunk_len, recording_excerpt, speech_has_ended, transcribe_pcm_chunks, transcribe_remaining, warm_up,
    },
    crispasr::CrispAsr,
};
use stuck_deadline::{base_deadline, Hardware, Phase};

/// The session is only ever used behind this mutex, one call at a time.
enum Engine {
    CrispAsr(CrispAsr),
    #[cfg(target_os = "android")]
    Parakeet(infer::parakeet_native::ParakeetNative),
}
// SAFETY: The private worker serializes access to the native sessions.
unsafe impl Send for Engine {}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

extern "C" {
    fn dup2(old: i32, new: i32) -> i32;
}

fn log(priority: i32, text: &str) {
    if let Ok(text) = std::ffi::CString::new(text.replace('\0', " ")) {
        unsafe { __android_log_write(priority, c"smalltalkai".as_ptr(), text.as_ptr()) };
    }
}

/// Android discards stdout and stderr, where CrispASR, ggml and the C++ runtime
/// report errors. Writing them straight to the log file keeps the last lines even
/// when a GPU driver aborts the process.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_logTo(mut env: JNIEnv, _class: JClass, path: JString) {
    use std::os::fd::IntoRawFd;
    let path = string(&mut env, &path);
    std::panic::set_hook(Box::new(|info| {
        log(6, &format!("panic: {info}"));
        eprintln!("panic: {info}");
    }));
    match std::fs::OpenOptions::new().append(true).create(true).open(&path) {
        Ok(file) => {
            let fd = file.into_raw_fd();
            unsafe {
                dup2(fd, 1);
                dup2(fd, 2);
            }
        }
        Err(error) => log(6, &format!("could not open the log: {error}")),
    }
}

fn string(env: &mut JNIEnv, value: &JString) -> String {
    env.get_string(value).map(Into::into).unwrap_or_default()
}

fn new_string(env: &mut JNIEnv, value: &str) -> jstring {
    env.new_string(value)
        .map(|value| value.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_transform(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
    remove_punctuation: jboolean,
    lowercase: jboolean,
    capitalize_i: jboolean,
) -> jstring {
    let text = string(&mut env, &text);
    let out = text_transform::transform_transcript(
        &text,
        remove_punctuation != 0,
        lowercase != 0,
        capitalize_i != 0,
    );
    new_string(&mut env, &out)
}

/// Deadline in milliseconds. `phase` 0 = loading, 1 = transcribing;
/// `hardware` 0 = GPU, 1 = CPU; `observed_speed` <= 0 means not measured yet.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_deadlineMs(
    _env: JNIEnv,
    _class: JClass,
    phase: jint,
    hardware: jint,
    audio_ms: jlong,
    model_mb: jlong,
    observed_speed: jdouble,
    patience_percent: jint,
) -> jlong {
    let phase = if phase == 0 { Phase::Loading } else { Phase::Transcribing };
    let hardware = if hardware == 0 { Hardware::Gpu } else { Hardware::Cpu };
    let base = base_deadline(
        phase,
        hardware,
        Duration::from_millis(audio_ms.max(0) as u64),
        model_mb.max(0) as u64,
        (observed_speed > 0.0).then_some(observed_speed),
    );
    let patience = f64::from(patience_percent.clamp(50, 500)) / 100.0;
    (base.as_secs_f64() * patience * 1000.0) as jlong
}

/// Loads the model; returns null on success or an error message.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_load(
    mut env: JNIEnv,
    _class: JClass,
    library_dir: JString,
    model: JString,
    language: JString,
    use_gpu: jboolean,
    parakeet: jboolean,
) -> jstring {
    // libomp's affinity probe asserts when Android's sandbox hides the cgroup
    // tree (kmp_affinity.cpp). Set before CrispASR pulls libomp in.
    std::env::set_var("KMP_AFFINITY", "disabled");
    let library_dir = string(&mut env, &library_dir);
    let model = string(&mut env, &model);
    let language = string(&mut env, &language);
    let mut engine = ENGINE.lock().unwrap_or_else(|poison| poison.into_inner());
    *engine = None;
    let runtime_path = Path::new(&library_dir);
    let model_path = Path::new(&model);
    let load_crispasr = || CrispAsr::load(runtime_path, model_path, use_gpu != 0, &language).map(Engine::CrispAsr);
    #[cfg(target_os = "android")]
    let loaded = if parakeet != 0 {
        infer::parakeet_native::ParakeetNative::load(runtime_path, model_path).map(Engine::Parakeet)
    } else {
        load_crispasr()
    };
    #[cfg(not(target_os = "android"))]
    let loaded = load_crispasr();
    match loaded {
        Ok(loaded) => {
            *engine = Some(loaded);
            std::ptr::null_mut()
        }
        Err(error) => new_string(&mut env, &format!("{error:#}")),
    }
}

/// Length of the next slice of a recording that is still running, or 0 while it is
/// too short to cut. `start` counts the samples that earlier slices already took.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_nextChunk(
    env: JNIEnv,
    _class: JClass,
    pcm: JShortArray,
    start: jlong,
) -> jint {
    let mut samples = vec![0; env.get_array_length(&pcm).unwrap_or(0) as usize];
    if env.get_short_array_region(&pcm, 0, &mut samples).is_err() {
        return 0;
    }
    let len = next_pcm_chunk_len(&samples, start.max(0) as u64);
    if len == samples.len() { 0 } else { len as jint }
}

/// Whether the speaker has clearly finished, judged by the end of the recording.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_speechHasEnded(env: JNIEnv, _class: JClass, pcm: JShortArray) -> jboolean {
    let mut samples = vec![0; env.get_array_length(&pcm).unwrap_or(0) as usize];
    let read = env.get_short_array_region(&pcm, 0, &mut samples).is_ok();
    jboolean::from(read && speech_has_ended(&samples))
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_joinChunks(
    mut env: JNIEnv,
    _class: JClass,
    transcript: JString,
    text: JString,
) -> jstring {
    let mut transcript = string(&mut env, &transcript);
    let text = string(&mut env, &text);
    append_chunk_text(&mut transcript, &text);
    new_string(&mut env, &transcript)
}

/// The last words of a slice, short enough to show while recording goes on.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_excerpt(mut env: JNIEnv, _class: JClass, text: JString) -> jstring {
    let text = string(&mut env, &text);
    new_string(&mut env, &recording_excerpt(&text))
}

fn transcribe_from(samples: &[i16], start: u64, transcribe: impl FnMut(&[i16]) -> anyhow::Result<String>) -> anyhow::Result<String> {
    if start == 0 {
        return transcribe_pcm_chunks(samples, transcribe);
    }
    let mut transcript = String::new();
    transcribe_remaining(samples, start, &mut transcript, transcribe)?;
    Ok(transcript)
}

/// Transcribes a file of 16 kHz mono PCM, the part of a recording after `start` samples. Returns the text, or "\u{1}error" on failure.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_transcribe(
    mut env: JNIEnv,
    _class: JClass,
    pcm: JString,
    language: JString,
    one_shot: jboolean,
    start: jlong,
) -> jstring {
    let start = start.max(0) as u64;
    let language = string(&mut env, &language);
    let path = string(&mut env, &pcm);
    let Ok(bytes) = std::fs::read(&path) else {
        return new_string(&mut env, "\u{1}could not read the recording");
    };
    let samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
    drop(bytes);
    let mut engine = ENGINE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(engine) = engine.as_mut() else {
        return new_string(&mut env, "\u{1}model is not loaded");
    };
    let result = match engine {
        Engine::CrispAsr(engine) => engine.set_language(&language).and_then(|()| {
            if one_shot != 0 {
                engine.transcribe_pcm16_16k(&samples)
            } else {
                transcribe_from(&samples, start, |chunk| engine.transcribe_pcm16_16k(chunk))
            }
        }),
        #[cfg(target_os = "android")]
        Engine::Parakeet(engine) if one_shot != 0 => engine.transcribe_pcm16_16k(&samples),
        #[cfg(target_os = "android")]
        Engine::Parakeet(engine) => transcribe_from(&samples, start, |chunk| engine.transcribe_pcm16_16k(chunk)),
    };
    match result {
        Ok(text) => new_string(&mut env, &text),
        Err(error) => new_string(&mut env, &format!("\u{1}{error:#}")),
    }
}

/// Runs one round of silence through the loaded model. Returns whether another one helps.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_warmUp(_env: JNIEnv, _class: JClass, round: jint) -> jboolean {
    let engine = ENGINE.lock().unwrap_or_else(|poison| poison.into_inner());
    let round = round.max(0) as usize;
    let more = match engine.as_ref() {
        Some(Engine::CrispAsr(engine)) => warm_up(round, |silence| engine.transcribe_pcm16_16k(silence)),
        #[cfg(target_os = "android")]
        Some(Engine::Parakeet(engine)) => warm_up(round, |silence| engine.transcribe_pcm16_16k(silence)),
        None => Ok(false),
    };
    jboolean::from(more.unwrap_or(false))
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_unload(_env: JNIEnv, _class: JClass) {
    *ENGINE.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
}

/// Unpacks the `required` top-level entries of a verified voice archive, without its
/// outer folder. The Chinese word list is kept too, but is not required, so that voices
/// installed before it was needed stay usable. Returns null on success or an error message.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_unpack(
    mut env: JNIEnv,
    _class: JClass,
    archive: JString,
    directory: JString,
    required: JString,
) -> jstring {
    let archive = string(&mut env, &archive);
    let directory = string(&mut env, &directory);
    let required = string(&mut env, &required);
    match unpack(Path::new(&archive), Path::new(&directory), &required) {
        Ok(()) => std::ptr::null_mut(),
        Err(error) => new_string(&mut env, &format!("{error:#}")),
    }
}

fn unpack(archive: &Path, directory: &Path, required: &str) -> anyhow::Result<()> {
    use std::path::{Component, PathBuf};
    let file = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(archive)?);
    for entry in tar::Archive::new(bzip2::read::BzDecoder::new(file)).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let parts: Vec<_> = path.components().filter(|part| *part != Component::CurDir).skip(1).collect();
        anyhow::ensure!(parts.iter().all(|part| matches!(part, Component::Normal(_))), "unsafe path in the archive");
        let Some(first) = parts.first().and_then(|part| part.as_os_str().to_str()) else { continue };
        if !entry.header().entry_type().is_file() || !(first.starts_with("LICENSE") || first == "lexicon-zh.txt" || required.lines().any(|name| name == first)) {
            continue;
        }
        let target = directory.join(parts.iter().collect::<PathBuf>());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut entry, &mut std::fs::File::create(&target)?)?;
    }
    Ok(())
}
