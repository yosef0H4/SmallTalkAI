//! Calls in both directions: Rust asks Kotlin for what only Android can do, and Kotlin asks Rust
//! for everything the platforms share. Both speak JSON, answered as `{"ok":…}` or `{"error":"…"}`.
use crate::string;
use anyhow::{Context, Result};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jint, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use smalltalkai_settings::arrivals::{bring, Arrival};
use std::path::PathBuf;

fn ask_kotlin(vm: &JavaVM, host: &GlobalRef, operation: &str, body: &Value) -> Result<Value> {
    let mut env = vm.attach_current_thread()?;
    let answer = env.with_local_frame(8, |env| -> Result<String> {
        let (operation, body) = (
            env.new_string(operation)?,
            env.new_string(body.to_string())?,
        );
        let signature = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
        let answer = env.call_method(
            host,
            "call",
            signature,
            &[JValue::Object(&operation), JValue::Object(&body)],
        );
        if env.exception_check()? {
            env.exception_describe()?;
            env.exception_clear()?;
        }
        let answer = JString::from(answer?.l()?);
        let answer = env.get_string(&answer)?.into();
        Ok(answer)
    })?;
    let mut answer: Value = serde_json::from_str(&answer)?;
    match answer["error"].as_str() {
        Some(error) => anyhow::bail!("{error}"),
        None => Ok(answer["ok"].take()),
    }
}

/// Called once, before anything else in the app's own process.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_attach(
    mut env: JNIEnv,
    _class: JClass,
    home: JString,
    native: JString,
    log: JString,
    host: JObject,
) {
    let (home, native) = (
        PathBuf::from(string(&mut env, &home)),
        PathBuf::from(string(&mut env, &native)),
    );
    let log = string(&mut env, &log);
    if let Ok(file) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(log)
    {
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_env_filter("warn")
            .with_writer(std::sync::Mutex::new(file))
            .try_init();
    }
    let (Ok(vm), Ok(host)) = (env.get_java_vm(), env.new_global_ref(host)) else {
        return;
    };
    reader_core::phone::attach(reader_core::phone::Phone {
        home,
        native,
        call: Box::new(move |operation, body| {
            ask_kotlin(&vm, &host, operation, body).with_context(|| operation.to_owned())
        }),
    });
}

#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_ask(
    mut env: JNIEnv,
    _class: JClass,
    operation: JString,
    body: JString,
) -> jstring {
    let (operation, body) = (string(&mut env, &operation), string(&mut env, &body));
    let body = serde_json::from_str(&body).unwrap_or(Value::Null);
    let answer = match smalltalkai::phone::ask(&operation, &body) {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": format!("{error:#}") }),
    };
    crate::new_string(&mut env, &answer.to_string())
}

/// Something for the Settings window. `aloud`: 0 no, 1 yes, anything else as the setting says.
#[no_mangle]
pub extern "system" fn Java_ai_smalltalk_android_Native_bring(
    mut env: JNIEnv,
    _class: JClass,
    what: JString,
    name: JString,
    text: JString,
    aloud: jint,
) {
    let (what, name, text) = (
        string(&mut env, &what),
        string(&mut env, &name),
        string(&mut env, &text),
    );
    bring(match what.as_str() {
        "show" => Arrival::Show,
        "keyboard" => Arrival::Keyboard,
        "models" => Arrival::Models(0),
        "voices" => Arrival::Models(1),
        "talk" => Arrival::Talk,
        "sentences" => Arrival::Sentences,
        "ocr-models" => Arrival::Models(2),
        "opening" => Arrival::Opening,
        "progress" => Arrival::Progress(text.parse().unwrap_or(0)),
        "text" | "transcript" => Arrival::Text {
            name,
            said: match what.as_str() {
                "text" => text.into(),
                _ => serde_json::from_str(&text).unwrap_or_default(),
            },
            aloud: match aloud {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
        },
        "problem" => Arrival::Problem(text),
        _ => Arrival::Changed,
    });
}
