//! Runs real sound through a real model at the speed it would be heard, without a window.
//!
//! SUBTITLES_MODEL=model.gguf SUBTITLES_RUNTIME=folder SUBTITLES_WAV=16khz-mono.wav \
//!     cargo test --release --test subtitles_live -- --ignored --nocapture
use smalltalkai::capture::inference_supervisor::{WorkerConfig, WorkerSupervisor};
use smalltalkai::config::{AppConfig, InferenceDevice};
use smalltalkai::subtitles::live::Live;
use std::time::{Duration, Instant};

#[test]
#[ignore = "needs a downloaded model"]
fn a_model_keeps_up() {
    let variable = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let mut worker = WorkerConfig::for_model(
        &AppConfig::default(),
        "en",
        variable("SUBTITLES_MODEL").into(),
    )
    .unwrap();
    worker.executable = env!("CARGO_BIN_EXE_smalltalkai-infer").into();
    worker.runtime_dir = variable("SUBTITLES_RUNTIME").into();
    worker.inference_device = match std::env::var("SUBTITLES_DEVICE").as_deref() {
        Ok("gpu") => InferenceDevice::Gpu,
        _ => InferenceDevice::Cpu,
    };
    worker.threads = std::env::var("SUBTITLES_THREADS")
        .ok()
        .map(|count| count.parse().unwrap());
    let mut worker = WorkerSupervisor::new(worker);
    let loading = Instant::now();
    worker.warm_up(|| {}).unwrap();
    println!("loaded in {:.2?}", loading.elapsed());

    let sound: Vec<i16> = hound::WavReader::open(variable("SUBTITLES_WAV"))
        .unwrap()
        .into_samples()
        .map(Result::unwrap)
        .collect();
    let mut live = Live::default();
    let (mut at, mut busy, mut passes) = (0, Duration::ZERO, 0);
    let mut shown = Default::default();
    // Time stands still while nothing runs, and moves on by as long as each pass took.
    while at < sound.len() + 16_000 * 6 {
        let step = 1_600;
        let packet: Vec<i16> = (at..at + step)
            .map(|index| sound.get(index).copied().unwrap_or(0))
            .collect();
        live.push(&packet);
        at += step;
        if let Some(pcm) = live.take_pass() {
            let started = Instant::now();
            let text = worker.transcribe_pcm(passes, &pcm).unwrap();
            let took = started.elapsed();
            (busy, passes) = (busy + took, passes + 1);
            let during = took.as_millis() as usize * 16;
            let packet: Vec<i16> = (at..at + during)
                .map(|index| sound.get(index).copied().unwrap_or(0))
                .collect();
            live.push(&packet);
            at += during;
            live.heard(&text, took);
        }
        let caption = live.caption();
        if caption != shown {
            println!(
                "{:6.1}s  {}\x1b[2m{}\x1b[0m",
                at as f32 / 16_000.0,
                caption.settled.replace('\n', " / "),
                caption.unsure
            );
            shown = caption;
        }
    }
    let seconds = sound.len() as f64 / 16_000.0;
    println!(
        "{passes} passes, busy {:.0}% of {seconds:.0}s",
        busy.as_secs_f64() / seconds * 100.0
    );
    assert!(!live.take_behind());
    assert!(live.caption().is_empty() && !live.pending());
    worker.shutdown_now().unwrap();
}
