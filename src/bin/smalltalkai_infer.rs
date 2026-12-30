use anyhow::{Context, Result};
use clap::Parser;
use smalltalkai::config::{InferenceDevice, LogLevel};
use smalltalkai::infer::chunks::{transcribe_pcm_chunks, warm_up, SAMPLE_RATE};
use smalltalkai::infer::crispasr::CrispAsr;
use smalltalkai::infer::earlybird::Earlybird;
use smalltalkai::infer::parakeet_native::ParakeetNative;
use smalltalkai::infer::protocol::{read_frame, write_frame, Frame, MessageType};
use smalltalkai::transcript::Transcript;
use std::io::{stdin, stdout, BufReader};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "smalltalkai-infer",
    about = "Disposable SmallTalkAI inference worker"
)]
struct Args {
    #[arg(long)]
    runtime_dir: PathBuf,
    #[arg(long)]
    model_path: PathBuf,
    #[arg(long)]
    log_path: PathBuf,
    #[arg(long, value_enum, default_value = "normal")]
    log_level: LogLevel,
    #[arg(long, value_enum, default_value = "cpu")]
    inference_device: InferenceDevice,
    #[arg(long, default_value = "auto")]
    language: String,
    #[arg(long, default_value_t = 180)]
    idle_timeout_secs: u64,
    #[arg(long)]
    threads: Option<usize>,
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    smalltalkai::logging::init_component("infer", &args.log_path, &args.log_level)?;
    apply_inference_device(&args.inference_device);
    tracing::info!(pid = std::process::id(), model = %args.model_path.display(), inference_device = args.inference_device.as_str(), language = args.language.as_str(), "disposable inference worker started");
    let mut input = BufReader::new(stdin());
    let mut output = stdout();
    let mut engine: Option<Engine> = None;
    // The capture supervisor owns the idle policy. Keeping a second timer in
    // this child can unload the model during a long recording, before PCM is
    // sent for transcription.
    loop {
        let frame = match read_frame(&mut input) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(%error, "worker input stream closed");
                break;
            }
        };
        match frame.kind {
            MessageType::Hello => write_frame(&mut output, &Frame::empty(MessageType::HelloAck))?,
            MessageType::Ping => write_frame(&mut output, &Frame::empty(MessageType::Pong))?,
            MessageType::SetLanguage => {
                let language = frame.body_as_text()?;
                if let Some(Engine::CrispAsr(engine)) = engine.as_mut() {
                    engine.set_language(&language)?;
                }
                args.language = language;
                write_frame(&mut output, &Frame::empty(MessageType::SetLanguageAck))?;
            }
            MessageType::WarmUp => {
                ensure_engine(&mut engine, &args)?;
                write_frame(&mut output, &Frame::empty(MessageType::ModelLoaded))?;
                tracing::info!("model warm-up begin");
                let engine = engine.as_ref().unwrap();
                let _more = warm_up(0, |silence| engine.transcribe_pcm16_16k(silence))?;
                tracing::info!("model warm-up end");
                write_frame(&mut output, &Frame::empty(MessageType::WarmUpAck))?;
                // The rest gives way to the next request.
                #[cfg(target_os = "linux")]
                {
                    use std::os::fd::AsFd;
                    let mut more = _more;
                    let mut round = 1;
                    while more
                        && input.buffer().is_empty()
                        && !reader_core::wait::readable(
                            &[stdin().as_fd()],
                            Some(std::time::Duration::ZERO),
                        )
                    {
                        more = warm_up(round, |silence| engine.transcribe_pcm16_16k(silence))
                            .unwrap_or(false);
                        round += 1;
                    }
                }
            }
            MessageType::Shutdown => {
                tracing::info!("worker graceful shutdown requested");
                let _ = write_frame(&mut output, &Frame::empty(MessageType::ShutdownAck));
                break;
            }
            MessageType::TranscribePcm | MessageType::TranscribePcmOneShot => {
                let session_id = frame.session_id;
                let response = (|| -> Result<String> {
                    let (sample_rate, samples) = frame.decode_pcm()?;
                    anyhow::ensure!(
                        sample_rate == SAMPLE_RATE,
                        "expected 16 kHz PCM, got {sample_rate}"
                    );
                    ensure_engine(&mut engine, &args)?;
                    tracing::info!(session_id, samples = samples.len(), "inference begin");
                    let started = std::time::Instant::now();
                    let engine = engine.as_ref().unwrap();
                    let transcript = if frame.kind == MessageType::TranscribePcmOneShot {
                        engine.transcribe_pcm16_16k(&samples)?
                    } else {
                        transcribe_pcm_chunks(&samples, |chunk| engine.transcribe_pcm16_16k(chunk))?
                    };
                    tracing::info!(target: "smalltalkai_privacy", session_id, audio_ms = samples.len() / 16, elapsed_ms = started.elapsed().as_millis(), "inference timing");
                    tracing::info!(
                        session_id,
                        transcript_chars = transcript.chars().count(),
                        "inference end"
                    );
                    Ok(transcript)
                })();
                write_result(&mut output, session_id, response)?;
            }
            MessageType::StreamPcm | MessageType::StreamPcmEnd => {
                let ends = frame.kind == MessageType::StreamPcmEnd;
                let response = (|| -> Result<String> {
                    let (_, samples) = frame.decode_pcm()?;
                    ensure_engine(&mut engine, &args)?;
                    let started = std::time::Instant::now();
                    let text = match engine.as_mut() {
                        Some(Engine::Parakeet(engine)) => {
                            engine.stream_pcm16_16k(&samples, ends, &args.language)?
                        }
                        Some(Engine::Earlybird(engine)) => engine.stream_pcm16_16k(&samples, ends),
                        _ => anyhow::bail!("this model cannot stream"),
                    };
                    tracing::debug!(
                        audio_ms = samples.len() / 16,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        ends,
                        "stream piece"
                    );
                    Ok(text)
                })();
                write_result(&mut output, frame.session_id, response)?;
            }
            MessageType::TranscribeWav => {
                let session_id = frame.session_id;
                let response = (|| -> Result<Transcript> {
                    let path = PathBuf::from(frame.body_as_text()?);
                    ensure_engine(&mut engine, &args)?;
                    tracing::info!(session_id, audio = %path.display(), "file begin");
                    let transcript = engine.as_ref().unwrap().transcribe_wav(&path)?;
                    tracing::info!(
                        session_id,
                        transcript_chars = transcript.text.chars().count(),
                        "file end"
                    );
                    Ok(transcript)
                })();
                let response = response.and_then(|said| Ok(serde_json::to_string(&said)?));
                write_result(&mut output, session_id, response)?;
            }
            other => write_frame(
                &mut output,
                &Frame::text(
                    MessageType::Error,
                    frame.session_id,
                    format!("unexpected worker request: {other:?}"),
                ),
            )?,
        }
    }
    // Windows takes the memory back at once, without the native teardown that can hold up the
    // next worker.
    #[cfg(windows)]
    std::mem::forget(engine);
    #[cfg(not(windows))]
    drop(engine);
    tracing::info!(
        pid = std::process::id(),
        "inference worker exiting; process exit is the memory cleanup guarantee"
    );
    #[cfg(target_os = "linux")]
    unsafe {
        // The per-model context is already freed above. Exit directly so the
        // kernel reclaims any remaining process-global native backend state
        // without depending on C++ static destructor ordering.
        libc::_exit(0);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    #[cfg(not(target_os = "linux"))]
    return Ok(());
}

fn apply_inference_device(device: &InferenceDevice) {
    match device {
        InferenceDevice::Cpu => std::env::set_var("PARAKEET_DEVICE", "cpu"),
        InferenceDevice::Gpu => std::env::set_var("PARAKEET_DEVICE", "Vulkan0"),
    }
}

enum Engine {
    Parakeet(ParakeetNative),
    CrispAsr(CrispAsr),
    Earlybird(Box<Earlybird>),
}

impl Engine {
    fn transcribe_pcm16_16k(&self, samples: &[i16]) -> Result<String> {
        match self {
            Self::Parakeet(engine) => engine.transcribe_pcm16_16k(samples),
            Self::CrispAsr(engine) => engine.transcribe_pcm16_16k(samples),
            Self::Earlybird(engine) => Ok(engine.transcribe_pcm16_16k(samples)),
        }
    }

    /// A file, with the times of what was said.
    fn transcribe_wav(&self, path: &std::path::Path) -> Result<Transcript> {
        let pcm = smalltalkai::infer::crispasr::read_wav(path)?;
        match self {
            Self::Parakeet(engine) => engine.transcribe_timed(&pcm),
            Self::CrispAsr(engine) => engine.transcribe(&pcm, true),
            Self::Earlybird(engine) => Ok(engine.transcribe_timed(&pcm)),
        }
    }
}

fn ensure_engine(engine: &mut Option<Engine>, args: &Args) -> Result<()> {
    if engine.is_none() {
        tracing::info!(runtime = %args.runtime_dir.display(), model = %args.model_path.display(), "model load begin");
        if smalltalkai::models::is_earlybird(&args.model_path) {
            let loaded = Earlybird::load(&args.model_path)?;
            *engine = Some(Engine::Earlybird(Box::new(loaded)));
            tracing::info!(model = %args.model_path.display(), "model load end");
            return Ok(());
        }
        // Whoever started this chose the engine for the model already.
        let crispasr = smalltalkai::infer::crispasr::library_path(&args.runtime_dir).is_file();
        *engine = Some(match crispasr {
            true => Engine::CrispAsr(
                CrispAsr::load(
                    &args.runtime_dir,
                    &args.model_path,
                    args.inference_device != InferenceDevice::Cpu,
                    &args.language,
                    args.threads,
                )
                .context("loading CrispASR model")?,
            ),
            false => {
                // Parakeet always starts a thread for every core. Live subtitles run all the
                // time, and are as quick on two cores for a tenth of the work, or quicker: on
                // Linux the threads of many cores took twice as long.
                #[cfg(any(windows, target_os = "linux"))]
                if let Some(cores) = args
                    .threads
                    .filter(|_| args.inference_device == InferenceDevice::Cpu)
                {
                    #[cfg(target_os = "linux")]
                    use reader_core::processor::stay_on_cores;
                    stay_on_cores(cores);
                }
                Engine::Parakeet(
                    ParakeetNative::load(&args.runtime_dir, &args.model_path)
                        .context("loading Parakeet model")?,
                )
            }
        });
        tracing::info!(model = %args.model_path.display(), "model load end");
    }
    Ok(())
}
/// Keeps this process on a few of the fastest cores. The last ones, as Windows itself likes the first.
#[cfg(windows)]
fn stay_on_cores(count: usize) {
    use windows_sys::Win32::System::SystemInformation::{
        GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessAffinityMask};
    const SIZE: usize = std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>();
    // SAFETY: the list holds as many bytes as Windows is told, and only whole entries are read.
    unsafe {
        let mut bytes = 0;
        GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0);
        let mut list =
            vec![std::mem::zeroed::<SYSTEM_CPU_SET_INFORMATION>(); bytes as usize / SIZE];
        let room = (list.len() * SIZE) as u32;
        if GetSystemCpuSetInformation(list.as_mut_ptr(), room, &mut bytes, GetCurrentProcess(), 0)
            == 0
        {
            return;
        }
        let mut cores: Vec<(u8, u8, u8)> = list
            .iter()
            .map(|entry| entry.Anonymous.CpuSet)
            .filter(|cpu| cpu.Group == 0)
            .map(|cpu| {
                (
                    cpu.EfficiencyClass,
                    cpu.CoreIndex,
                    cpu.LogicalProcessorIndex,
                )
            })
            .collect();
        cores.sort_unstable();
        cores.dedup_by_key(|core| core.1);
        let mask = cores
            .iter()
            .rev()
            .take(count)
            .fold(0, |mask, core| mask | 1_usize << core.2);
        if mask != 0 {
            SetProcessAffinityMask(GetCurrentProcess(), mask);
        }
    }
}
fn write_result(
    output: &mut impl std::io::Write,
    session_id: u64,
    response: Result<String>,
) -> Result<()> {
    match response {
        Ok(text) => write_frame(
            output,
            &Frame::text(MessageType::Transcript, session_id, text),
        ),
        Err(error) => {
            tracing::error!(session_id, error = %format!("{error:#}"), "inference request failed");
            write_frame(
                output,
                &Frame::text(MessageType::Error, session_id, format!("{error:#}")),
            )
        }
    }
}
