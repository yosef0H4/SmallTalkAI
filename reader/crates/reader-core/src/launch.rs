//! How a speech or OCR worker is started for one resolved route, and a complete
//! reading plan for hosts that run the workers without the desktop controller.
use crate::{
    config::OcrApi, language, routing::Feature, text, text_prep, AppConfig, DevicePreference,
    OcrProvider, SpeechProvider,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;

fn request_args(config: &AppConfig, fallback: bool) -> Vec<OsString> {
    let budgets = config.request_budgets;
    let mut args = vec!["--fallback-to-local".into(), fallback.to_string().into()];
    for (name, duration) in [
        ("connect", budgets.connect),
        ("queue", budgets.queue),
        ("cold-model-load", budgets.cold_model_load),
        ("warm-model-load", budgets.warm_model_load),
        ("warm-inference", budgets.warm_inference),
        ("stream-inactivity", budgets.stream_inactivity),
        ("total", budgets.total),
    ] {
        args.push(format!("--request-{name}-timeout-secs").into());
        args.push(duration.as_secs().to_string().into());
    }
    args
}

pub fn speech_device(device: DevicePreference) -> &'static str {
    match device {
        DevicePreference::Auto => "auto",
        DevicePreference::Cpu => "cpu",
        DevicePreference::Cuda => "cuda",
    }
}

pub fn ocr_device(device: DevicePreference) -> &'static str {
    match device {
        DevicePreference::Auto => "auto",
        DevicePreference::Cpu => "cpu",
        DevicePreference::Cuda => "gpu",
    }
}

/// Arguments for `smalltalkai-tts`, from a config that is already routed.
pub fn speech_args(config: &AppConfig) -> Vec<OsString> {
    let speech = &config.speech;
    let supertonic = speech.selection.single.model.as_deref() == Some("supertonic3")
        || speech
            .model_dir
            .file_name()
            .is_some_and(|name| name == "supertonic3");
    let mut args = request_args(config, speech.fallback_to_local);
    args.extend([
        "--fallback-provider".into(),
        if supertonic {
            "local_supertonic"
        } else {
            "local_kokoro"
        }
        .into(),
        "--model-dir".into(),
        speech.model_dir.clone().into(),
        "--runtime-dir".into(),
        speech.runtime_dir.clone().into(),
        "--device".into(),
        speech_device(speech.device).into(),
    ]);
    match &speech.provider {
        SpeechProvider::LocalKokoro => {}
        SpeechProvider::LocalSupertonic => {
            args.extend(["--provider".into(), "local_supertonic".into()]);
        }
        SpeechProvider::OpenAiCompatible {
            base_url,
            model,
            voice,
            format,
            ..
        } => args.extend(
            [
                "--provider",
                "openai_compatible",
                "--base-url",
                base_url,
                "--model",
                model,
                "--remote-voice",
                voice,
                "--format",
                format,
            ]
            .map(OsString::from),
        ),
    }
    if let Some(library) = &speech.worker_library {
        args.extend(["--library".into(), library.clone().into()]);
    }
    args
}

/// Arguments for `smalltalkai-ocr`, from a config that is already routed.
pub fn ocr_args(config: &AppConfig, max_image_pixels: u32) -> Vec<OsString> {
    let ocr = &config.ocr;
    let mut args = request_args(config, ocr.fallback_to_local);
    args.extend([
        "--provider".into(),
        match ocr.provider {
            OcrProvider::LocalPaddle => "local_paddle",
            OcrProvider::OpenAiCompatible { .. } => "openai_compatible",
        }
        .into(),
        "--model-dir".into(),
        ocr.model_dir.clone().into(),
        "--runtime-dir".into(),
        ocr.runtime_dir.clone().into(),
        "--device".into(),
        ocr_device(ocr.device).into(),
        "--max-image-pixels".into(),
        max_image_pixels.to_string().into(),
    ]);
    if let OcrProvider::OpenAiCompatible {
        base_url,
        model,
        api,
        ..
    } = &ocr.provider
    {
        let api = if *api == OcrApi::Responses {
            "responses"
        } else {
            "chat_completions"
        };
        args.extend(["--base-url", base_url, "--model", model, "--api", api].map(OsString::from));
    }
    if let Some(library) = &ocr.worker_library {
        args.extend(["--library".into(), library.clone().into()]);
    }
    args
}

/// The words to speak: exclusions, symbols and currency as this route's settings ask.
pub fn prepare_speech_text(config: &AppConfig, text: &str, starts_in_code: bool) -> String {
    let binding = &config.speech.selection.single;
    let model = match config.speech.provider {
        SpeechProvider::LocalKokoro => binding.model.as_deref().unwrap_or(""),
        SpeechProvider::LocalSupertonic => "supertonic3",
        SpeechProvider::OpenAiCompatible { .. } => "",
    };
    text_prep::normalize_with_context(
        &text_prep::exclude_words(text, &config.speech.excluded_words),
        model,
        &config.speech.language,
        binding,
        starts_in_code,
    )
}

#[derive(Debug, Deserialize)]
pub struct PlanRequest {
    #[serde(default)]
    config: AppConfig,
    /// Absent for an OCR route.
    text: Option<String>,
    /// Only the voice worker to load now for text that comes later.
    #[serde(default)]
    warm_voice: bool,
    /// Language of the keyboard or picture, when the host knows it.
    language: Option<String>,
}

/// One worker process. Units that share it need no reload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Route {
    args: Vec<String>,
    /// Saved key to send, and the only server that may receive it.
    key_slot: Option<String>,
    base_url: String,
    prompt: String,
}

#[derive(Debug, Serialize)]
pub struct Unit {
    route: usize,
    sentence: usize,
    unit: usize,
    text: String,
    spoken: String,
    language: String,
    voice: String,
    steps: Option<u32>,
    speed: f32,
    device: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    routes: Vec<Route>,
    units: Vec<Unit>,
    sentence_gap_ms: u16,
    keep_warm_seconds: u16,
}

fn arabic(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0600..=0x06ff | 0x0750..=0x077f | 0x08a0..=0x08ff))
}

fn strings(args: Vec<OsString>) -> Vec<String> {
    args.into_iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect()
}

/// The worker opens Dawn only when told to.
fn with_webgpu(
    mut args: Vec<OsString>,
    local: bool,
    binding: &crate::routing::Binding,
) -> Vec<String> {
    if local
        && binding.device == crate::routing::Device::Gpu
        && matches!(
            binding.runtime.as_deref(),
            Some("sherpa-webgpu" | "paddle-webgpu")
        )
    {
        args.push("--webgpu".into());
    }
    strings(args)
}

fn speech_route(config: &AppConfig) -> Route {
    let mut route = Route {
        args: with_webgpu(
            speech_args(config),
            matches!(
                config.speech.provider,
                SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
            ),
            &config.speech.selection.single,
        ),
        key_slot: None,
        base_url: String::new(),
        prompt: String::new(),
    };
    if let SpeechProvider::OpenAiCompatible {
        base_url,
        instructions,
        ..
    } = &config.speech.provider
    {
        route.base_url.clone_from(base_url);
        route.prompt.clone_from(instructions);
        route.key_slot = config
            .speech
            .key_slot
            .clone()
            .or_else(|| config.speech.use_feature_key.then(|| "speech".into()));
    }
    route
}

/// Resolves everything a host must know before it starts reading or recognizing.
pub fn plan(request: PlanRequest) -> Result<Plan> {
    let config = request.config;
    let mut plan = Plan {
        routes: Vec::new(),
        units: Vec::new(),
        sentence_gap_ms: config.playback.sentence_gap_ms,
        keep_warm_seconds: config.playback.keep_warm_seconds,
    };
    if request.warm_voice {
        let config = config.prewarm_config(Feature::Tts, request.language.as_deref())?;
        plan.routes.push(speech_route(&config));
        return Ok(plan);
    }
    let Some(text) = request.text else {
        let config = config.routed(Feature::Ocr, request.language.as_deref())?;
        let mut route = Route {
            args: with_webgpu(
                ocr_args(&config, config.server.max_image_pixels),
                matches!(config.ocr.provider, OcrProvider::LocalPaddle),
                &config.ocr.selection.single,
            ),
            key_slot: None,
            base_url: String::new(),
            prompt: String::new(),
        };
        if let OcrProvider::OpenAiCompatible {
            base_url, prompt, ..
        } = &config.ocr.provider
        {
            route.base_url.clone_from(base_url);
            route.prompt.clone_from(prompt);
            route.key_slot = Some("ocr".into());
        }
        plan.keep_warm_seconds = config.ocr.idle_timeout_secs;
        plan.routes.push(route);
        return Ok(plan);
    };
    let main = request.language.unwrap_or_else(|| language::resolve(&text));
    let mut current = config.routed_guess(&text, &main)?;
    let main = current.speech.language.clone();
    let mut current_language = main.clone();
    for unit in text::plan_speech(&text, config.speech.processing_mode)? {
        // A short sentence that cannot be identified keeps the language of the text.
        let language = language::detect(&unit.text).unwrap_or_else(|| {
            if arabic(&unit.text) == arabic(&text) || arabic(&unit.text) && main == "ar" {
                main.clone()
            } else if arabic(&unit.text) {
                "ar".into()
            } else {
                "en".into()
            }
        });
        if language != current_language {
            // One foreign quote must not end the reading: the text's own voice reads it.
            current = config
                .routed(Feature::Tts, Some(&language))
                .or_else(|_| config.routed(Feature::Tts, Some(&main)))?;
            current_language = language;
        }
        let spoken = prepare_speech_text(&current, &unit.text, unit.starts_in_code);
        if spoken.trim().is_empty() {
            continue;
        }
        let route = speech_route(&current);
        let index = plan
            .routes
            .iter()
            .position(|known| *known == route)
            .unwrap_or_else(|| {
                plan.routes.push(route);
                plan.routes.len() - 1
            });
        plan.units.push(Unit {
            route: index,
            sentence: unit.sentence_index,
            unit: unit.unit_index,
            text: unit.text,
            spoken,
            language: current.speech.language.clone(),
            voice: current.speech.voice.clone(),
            steps: current.speech.selection.single.steps,
            speed: current.speech.speed,
            device: speech_device(current.speech.device),
        });
    }
    anyhow::ensure!(!plan.units.is_empty(), "there is no readable text");
    Ok(plan)
}

/// Reads one [`PlanRequest`] from standard input and prints the [`Plan`].
pub fn run_plan() -> Result<()> {
    let request = serde_json::from_reader(std::io::stdin().lock())?;
    let answer = match plan(request) {
        Ok(plan) => serde_json::to_value(plan)?,
        Err(error) => serde_json::json!({ "error": format!("{error:#}") }),
    };
    println!("{answer}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(mode: &str) -> PlanRequest {
        serde_json::from_value(serde_json::json!({
            "text": "Read this first. ثم اقرأ هذه الجملة العربية. $5 is enough.",
            "config": {"speech": {
                "provider": {"kind": "open_ai_compatible", "base_url": "http://server.example/v1",
                    "model": "tts-1", "voice": "alloy", "format": "wav", "instructions": "Slowly"},
                "fallback_to_local": false,
                "selection": {"mode": mode}
            }}
        }))
        .unwrap()
    }

    #[test]
    fn a_mixed_text_becomes_ordered_units_on_one_worker() {
        let plan = plan(remote("single_model")).unwrap();
        assert_eq!(plan.routes.len(), 1);
        assert_eq!(plan.units.len(), 3);
        assert_eq!(plan.units[1].language, "ar");
        assert_eq!(plan.units[2].language, "en");
        let route = &plan.routes[0];
        assert_eq!(route.key_slot.as_deref(), Some("speech"));
        assert_eq!(route.base_url, "http://server.example/v1");
        assert_eq!(route.prompt, "Slowly");
        assert!(route
            .args
            .windows(2)
            .any(|pair| pair == ["--remote-voice", "alloy"]));
    }

    #[test]
    fn a_warm_voice_is_the_worker_that_then_reads() {
        let mut request = remote("single_model");
        let read = plan(remote("single_model")).unwrap();
        request.text = None;
        request.warm_voice = true;
        let warm = plan(request).unwrap();
        assert_eq!(warm.routes, read.routes);
        assert!(warm.units.is_empty());
    }

    #[test]
    fn only_a_local_gpu_choice_opens_dawn() {
        let gpu = crate::routing::Binding {
            device: crate::routing::Device::Gpu,
            runtime: Some("sherpa-webgpu".into()),
            ..Default::default()
        };
        let cpu = crate::routing::Binding {
            device: crate::routing::Device::Cpu,
            ..gpu.clone()
        };
        assert_eq!(with_webgpu(Vec::new(), true, &gpu), ["--webgpu"]);
        assert!(with_webgpu(Vec::new(), false, &gpu).is_empty());
        assert!(with_webgpu(Vec::new(), true, &cpu).is_empty());
    }

    #[test]
    fn a_missing_voice_is_an_error_not_silence() {
        let request = serde_json::from_value(serde_json::json!({"text": "Hello."})).unwrap();
        assert!(plan(request)
            .unwrap_err()
            .to_string()
            .contains("model missing"));
    }
}
