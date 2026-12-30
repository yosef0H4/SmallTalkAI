//! The shared subtitle engine (src/subtitles/live.rs) for the phone's subtitles process.
use crate::{new_string, Engine, ENGINE};
use jni::objects::{JClass, JObject, JShortArray, JString, JValue};
use jni::sys::{jboolean, jint, jstring};
use jni::JNIEnv;
use smalltalkai::subtitles::live::{Caption, Live};
use smalltalkai::subtitles::rows::Rows;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

static LIVE: Mutex<Option<(Live, Caption)>> = Mutex::new(None);

fn with<T>(work: impl FnOnce(&mut Live, &mut Caption) -> T) -> T {
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let (live, shown) = live.get_or_insert_default();
    work(live, shown)
}

/// Tells how the model that was just loaded works. The words that it was loaded for are waiting
/// already, so they stay unless the way changes.
pub fn prepare(streams: bool) {
    with(|live, _| {
        if live.streams() != streams {
            *live = Live::new(streams);
        }
    });
}

/// Adds sound. Answers whether anybody talks, so that the model is needed.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_subtitlesHear(
    env: JNIEnv,
    _class: JClass,
    pcm: JShortArray,
    count: jint,
) -> jboolean {
    let mut samples = vec![0; count.max(0) as usize];
    let read = env.get_short_array_region(&pcm, 0, &mut samples).is_ok();
    jboolean::from(with(|live, _| {
        if read {
            live.push(&samples);
        }
        live.pending()
    }))
}

/// Runs the model if it is time to. Returns the new text as settled words, "\u{1}" and words that
/// may still change; "\u{2}" and an error; or null when nothing changed.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_subtitlesText(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let changed = with(|live, shown| {
        if live.streams() {
            while let Some((pcm, ends)) = live.take_piece() {
                let mut engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
                let text = match engine.as_mut() {
                    Some(Engine::Parakeet(engine)) => engine.stream_pcm16_16k(&pcm, ends, "auto"),
                    Some(Engine::Earlybird(engine)) => Ok(engine.stream_pcm16_16k(&pcm, ends)),
                    _ => Err(anyhow::anyhow!("the model is not loaded")),
                };
                match text {
                    Ok(text) => live.wrote(&text),
                    Err(error) => {
                        live.failed();
                        return Some(format!("\u{2}{error:#}"));
                    }
                }
            }
        } else if let Some(pcm) = live.take_pass() {
            let started = Instant::now();
            let engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
            let text = match engine.as_ref() {
                Some(engine) => engine.transcribe(&pcm),
                None => Err(anyhow::anyhow!("the model is not loaded")),
            };
            match text {
                Ok(text) => live.heard(&text, started.elapsed()),
                Err(error) => {
                    live.failed();
                    return Some(format!("\u{2}{error:#}"));
                }
            }
        }
        let caption = live.caption();
        (caption != *shown).then(|| {
            let text = format!("{}\u{1}{}", caption.settled, caption.unsure);
            *shown = caption;
            text
        })
    });
    match changed {
        Some(text) => new_string(&mut env, &text),
        None => std::ptr::null_mut(),
    }
}

static ROWS: Mutex<Option<Rows>> = Mutex::new(None);

/// Puts the words into lines no wider than `room`. `letters` measures a text. Answers by how many
/// lines the text goes up, the settled words and the others, with "\u{1}" between them. One line
/// more than `most` is there, for the one that leaves.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_subtitlesLines(
    mut env: JNIEnv,
    _class: JClass,
    settled: JString,
    unsure: JString,
    room: jint,
    most: jint,
    letters: JObject,
) -> jstring {
    let mut text = |text: &JString| env.get_string(text).map(String::from).unwrap_or_default();
    let caption = Caption {
        settled: text(&settled),
        unsure: text(&unsure),
    };
    let most = most.max(1) as usize;
    let mut rows = ROWS.lock().unwrap_or_else(PoisonError::into_inner);
    let rows = rows.get_or_insert_default();
    let up = rows.update(&caption, room, most, |text| {
        let measured = env.with_local_frame(4, |env| {
            let text = env.new_string(text)?;
            let text = [JValue::Object(&text)];
            env.call_method(&letters, "wide", "(Ljava/lang/String;)I", &text)?
                .i()
        });
        measured.unwrap_or(0)
    });
    let [settled, unsure] = rows.broken(most + 1);
    new_string(&mut env, &format!("{up}\u{1}{settled}\u{1}{unsure}"))
}

/// Whether the model was too slow since the last call.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_subtitlesBehind(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    jboolean::from(with(|live, _| live.take_behind()))
}
