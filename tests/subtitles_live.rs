//! Runs real sound through a real model at the speed it would be heard, without a window.
//!
//! With SUBTITLES_REAL_TIME set it takes as long as the sound, to see what waiting costs.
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
        &std::env::var("SUBTITLES_LANGUAGE").unwrap_or("en".into()),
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
    let mut live = Live::new(smalltalkai::models::streams(
        variable("SUBTITLES_MODEL")
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap(),
    ));
    if live.streams() {
        worker.stream_pcm(0, &[0; 32_000], true).unwrap();
    }
    let (mut at, mut busy, mut passes) = (0, Duration::ZERO, 0);
    let mut shown = Default::default();
    let real_time = std::env::var_os("SUBTITLES_REAL_TIME").is_some();
    let began = Instant::now();
    // Time stands still while nothing runs, and moves on by as long as each pass took.
    while at < sound.len() + 16_000 * 6 {
        let step = if real_time { 160 } else { 1_600 };
        let packet: Vec<i16> = (at..at + step)
            .map(|index| sound.get(index).copied().unwrap_or(0))
            .collect();
        live.push(&packet);
        at += step;
        if real_time {
            let due = Duration::from_millis(at as u64 / 16);
            std::thread::sleep(due.saturating_sub(began.elapsed()));
        }
        let piece = live.streams().then(|| live.take_piece()).flatten();
        let line = if live.streams() {
            None
        } else {
            live.take_pass()
        };
        if piece.is_some() || line.is_some() {
            let started = Instant::now();
            let text = match (&piece, &line) {
                (Some((pcm, ends)), _) => worker.stream_pcm(passes, pcm, *ends),
                (_, line) => worker.transcribe_pcm(passes, line.as_ref().unwrap()),
            }
            .unwrap();
            let took = started.elapsed();
            (busy, passes) = (busy + took, passes + 1);
            let during = took.as_millis() as usize * 16;
            let packet: Vec<i16> = (at..at + during)
                .map(|index| sound.get(index).copied().unwrap_or(0))
                .collect();
            if !real_time {
                live.push(&packet);
                at += during;
            }
            if piece.is_some() {
                live.wrote(&text);
            } else {
                live.heard(&text, took);
            }
        }
        let caption = live.caption();
        if caption != shown {
            println!(
                "{:6.2}s  {}\x1b[2m{}\x1b[0m",
                if real_time {
                    began.elapsed().as_secs_f32()
                } else {
                    at as f32 / 16_000.0
                },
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
