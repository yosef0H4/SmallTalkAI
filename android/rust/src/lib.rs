//! What the Android app loads. The engines, the settings and the Settings window are the same
//! code as on a computer; this file only carries calls between them and Kotlin.
#![cfg(target_os = "android")]

mod host;
mod subtitles;

use jni::objects::{JClass, JFloatArray, JShortArray, JString};
use jni::sys::{jboolean, jdouble, jfloat, jint, jlong, jshortArray, jstring};
use jni::JNIEnv;
use reader_core::resample::Resampler;
use smalltalkai::common::stuck_deadline::{base_deadline, Hardware, Phase};
use smalltalkai::common::{dictation_waveform, text_transform, wav};
use smalltalkai::infer::chunks::{
    append_chunk_text, next_pcm_chunk_len, recording_excerpt, speech_has_ended,
    transcribe_pcm_chunks, transcribe_remaining, warm_up,
};
use smalltalkai::infer::crispasr::CrispAsr;
use smalltalkai::infer::earlybird::Earlybird;
use smalltalkai::infer::parakeet_native::ParakeetNative;
use smalltalkai::transcript::Transcript;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

rune::android_main!(smalltalkai_settings::start);

/// The session is only ever used behind this mutex, one call at a time.
enum Engine {
    CrispAsr(CrispAsr),
    Parakeet(ParakeetNative),
    Earlybird(Box<Earlybird>),
}
impl Engine {
    fn transcribe(&self, samples: &[i16]) -> anyhow::Result<String> {
        match self {
            Self::CrispAsr(engine) => engine.transcribe_pcm16_16k(samples),
            Self::Parakeet(engine) => engine.transcribe_pcm16_16k(samples),
            Self::Earlybird(engine) => Ok(engine.transcribe_pcm16_16k(samples)),
        }
    }
}
// SAFETY: The private worker serializes access to the native sessions.
unsafe impl Send for Engine {}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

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

#[link(name = "log")]
extern "C" {
    fn __android_log_write(
        priority: i32,
        tag: *const std::ffi::c_char,
        text: *const std::ffi::c_char,
    ) -> i32;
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
pub extern "system" fn Java_ai_smalltalk_android_Native_logTo(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) {
    use std::os::fd::IntoRawFd;
    let path = string(&mut env, &path);
    std::panic::set_hook(Box::new(|info| {
        log(6, &format!("panic: {info}"));
        eprintln!("panic: {info}");
    }));
    match std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
    {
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
    let phase = if phase == 0 {
        Phase::Loading
    } else {
        Phase::Transcribing
    };
    let hardware = if hardware == 0 {
        Hardware::Gpu
    } else {
        Hardware::Cpu
    };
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
    threads: jint,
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
    let threads = usize::try_from(threads).ok().filter(|&threads| threads > 0);
    let load_crispasr = || {
        CrispAsr::load(runtime_path, model_path, use_gpu != 0, &language, threads)
            .map(Engine::CrispAsr)
    };
    let loaded = if smalltalkai::models::is_earlybird(model_path) {
        reader_core::processor::stay_on_fast_cores();
        Earlybird::load(model_path).map(|engine| Engine::Earlybird(Box::new(engine)))
    } else if parakeet != 0 {
        // Without this, Parakeet starts eight threads. They wait for the slowest core and for
        // each other, and live text then falls far behind. The library reads it when it loads.
        let threads = threads.unwrap_or_else(|| reader_core::processor::fast_cores().min(4));
        std::env::set_var("PARAKEET_THREADS", threads.to_string());
        reader_core::processor::stay_on_fast_cores();
        ParakeetNative::load(runtime_path, model_path).map(Engine::Parakeet)
    } else {
        load_crispasr()
    };
    match loaded {
        Ok(loaded) => {
            *engine = Some(loaded);
            subtitles::prepare(smalltalkai::models::streams(model_path));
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
    if len == samples.len() {
        0
    } else {
        len as jint
    }
}

/// Whether the speaker has clearly finished, judged by the end of the recording.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_speechHasEnded(
    env: JNIEnv,
    _class: JClass,
    pcm: JShortArray,
) -> jboolean {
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
pub extern "system" fn Java_ai_smalltalk_android_Native_excerpt(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) -> jstring {
    let text = string(&mut env, &text);
    new_string(&mut env, &recording_excerpt(&text))
}

/// How much of the file is done, in percent.
static DONE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_done(_env: JNIEnv, _class: JClass) -> jint {
    DONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// A whole recording with the times of its words, as JSON.
fn transcribe_timed(engine: &Engine, samples: &[i16], one_shot: bool) -> anyhow::Result<String> {
    let done = |part: usize| {
        let percent = part as u64 * 100 / samples.len().max(1) as u64;
        DONE.store(percent as i32, std::sync::atomic::Ordering::Relaxed);
    };
    done(0);
    let mut whole = Transcript::default();
    let mut start = 0;
    while start < samples.len() {
        let rest = &samples[start..];
        let count = if one_shot {
            rest.len()
        } else {
            next_pcm_chunk_len(rest, start as u64)
        };
        let pcm: Vec<f32> = rest[..count]
            .iter()
            .map(|&s| f32::from(s) / 32768.0)
            .collect();
        let part = match engine {
            Engine::CrispAsr(engine) => engine.transcribe(&pcm, true)?,
            Engine::Parakeet(engine) => engine.transcribe_timed(&pcm)?,
            Engine::Earlybird(engine) => engine.transcribe_timed(&pcm),
        };
        let seconds = |at: usize| at as f64 / 16_000.0;
        whole.append(part, seconds(start), seconds(start + count));
        start += count;
        done(start);
    }
    Ok(serde_json::to_string(&whole)?)
}

fn transcribe_from(
    samples: &[i16],
    start: u64,
    transcribe: impl FnMut(&[i16]) -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    if start == 0 {
        return transcribe_pcm_chunks(samples, transcribe);
    }
    let mut transcript = String::new();
    transcribe_remaining(samples, start, &mut transcript, transcribe)?;
    Ok(transcript)
}

/// Transcribes a file of 16 kHz mono PCM, the part of a recording after `start` samples. Returns
/// the text, or with `timed` a [`Transcript`] as JSON, or "\u{1}error" on failure.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_transcribe(
    mut env: JNIEnv,
    _class: JClass,
    pcm: JString,
    language: JString,
    one_shot: jboolean,
    start: jlong,
    timed: jboolean,
) -> jstring {
    let start = start.max(0) as u64;
    let language = string(&mut env, &language);
    let path = string(&mut env, &pcm);
    let Ok(bytes) = std::fs::read(&path) else {
        return new_string(&mut env, "\u{1}could not read the recording");
    };
    let samples: Vec<i16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    drop(bytes);
    let mut engine = ENGINE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(engine) = engine.as_mut() else {
        return new_string(&mut env, "\u{1}model is not loaded");
    };
    if timed != 0 {
        let ready = match engine {
            Engine::CrispAsr(engine) => engine.set_language(&language),
            Engine::Parakeet(_) | Engine::Earlybird(_) => Ok(()),
        };
        let said = ready.and_then(|()| transcribe_timed(engine, &samples, one_shot != 0));
        return new_string(
            &mut env,
            &said.unwrap_or_else(|error| format!("\u{1}{error:#}")),
        );
    }
    let result = match engine {
        Engine::CrispAsr(engine) => engine.set_language(&language).and_then(|()| {
            if one_shot != 0 {
                engine.transcribe_pcm16_16k(&samples)
            } else {
                transcribe_from(&samples, start, |chunk| engine.transcribe_pcm16_16k(chunk))
            }
        }),
        engine if one_shot != 0 => engine.transcribe(&samples),
        engine => transcribe_from(&samples, start, |chunk| engine.transcribe(chunk)),
    };
    match result {
        Ok(text) => new_string(&mut env, &text),
        Err(error) => new_string(&mut env, &format!("\u{1}{error:#}")),
    }
}

/// Runs one round of silence through the loaded model. Returns whether another one helps.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_warmUp(
    _env: JNIEnv,
    _class: JClass,
    round: jint,
) -> jboolean {
    let engine = ENGINE.lock().unwrap_or_else(|poison| poison.into_inner());
    let round = round.max(0) as usize;
    let more = match engine.as_ref() {
        Some(engine) => warm_up(round, |silence| engine.transcribe(silence)),
        None => Ok(false),
    };
    jboolean::from(more.unwrap_or(false))
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_unload(_env: JNIEnv, _class: JClass) {
    *ENGINE.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_resampler(
    _env: JNIEnv,
    _class: JClass,
    from: jint,
    to: jint,
) -> jlong {
    let [from, to] = [from, to].map(|rate| rate.max(1) as u32);
    Box::into_raw(Box::new(Resampler::new(from, to))) as jlong
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_resample(
    env: JNIEnv,
    _class: JClass,
    resampler: jlong,
    sound: JFloatArray,
    last: jboolean,
) -> jshortArray {
    // SAFETY: Resampler.kt made this above and uses it on one thread until it frees it.
    let resampler = unsafe { &mut *(resampler as *mut Resampler) };
    let mut made = || {
        let mut input = vec![0.0; env.get_array_length(&sound)? as usize];
        env.get_float_array_region(&sound, 0, &mut input)?;
        let mut output = resampler.process(&input);
        if last != 0 {
            output.extend(resampler.finish());
        }
        let output: Vec<i16> = output.into_iter().map(wav::sample).collect();
        let array = env.new_short_array(output.len() as jint)?;
        env.set_short_array_region(&array, 0, &output)?;
        Ok::<_, jni::errors::Error>(array.into_raw())
    };
    // Java throws what went wrong as soon as this returns.
    made().unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_freeResampler(
    _env: JNIEnv,
    _class: JClass,
    resampler: jlong,
) {
    if resampler != 0 {
        // SAFETY: Resampler.kt frees it once and forgets it.
        drop(unsafe { Box::from_raw(resampler as *mut Resampler) });
    }
}
