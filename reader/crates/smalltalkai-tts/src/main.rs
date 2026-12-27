//! Speaks what the app asks for: one program that stays while a voice is loaded, and talks
//! through its input and output.
use anyhow::{bail, Result};
use clap::Parser;
use local::EngineState;
use reader_core::wire::{
    read_json_frame, write_json_frame, write_pcm_frame, PcmHeader, WorkerEvent, WorkerRequest,
};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use tracing_subscriber::EnvFilter;

const WARM_UP_AFTER: std::time::Duration = std::time::Duration::from_millis(30);

#[derive(Debug, Clone, Parser)]
#[command(name = "smalltalkai-tts", about = "Disposable native speech worker")]
struct Args {
    #[arg(long)]
    model_dir: PathBuf,
    /// The folder holds a voice somebody added, whose kind is read from its files.
    #[arg(long)]
    own_voice: bool,
    #[arg(long)]
    runtime_dir: PathBuf,
    #[arg(long, default_value = "cpu", value_parser = ["cpu", "gpu"])]
    device: String,
    /// Defaults to a share of the processor that leaves other programs responsive.
    #[arg(long, default_value_t = default_threads())]
    threads: i32,
    #[arg(long)]
    library: Option<PathBuf>,
    #[arg(long)]
    webgpu: bool,
    #[arg(long, default_value = "local_kokoro")]
    provider: String,
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    remote_voice: Option<String>,
    #[arg(long, default_value = "wav")]
    format: String,
    #[arg(long, default_value_t = false, action = clap::ArgAction::Set)]
    fallback_to_local: bool,
    #[arg(long, default_value = "local_kokoro")]
    fallback_provider: String,
    #[arg(long, default_value_t = 3)]
    request_connect_timeout_secs: u64,
    #[arg(long, default_value_t = 30)]
    request_queue_timeout_secs: u64,
    #[arg(long, default_value_t = 180)]
    request_cold_model_load_timeout_secs: u64,
    #[arg(long, default_value_t = 30)]
    request_warm_model_load_timeout_secs: u64,
    #[arg(long, default_value_t = 60)]
    request_warm_inference_timeout_secs: u64,
    #[arg(long, default_value_t = 60)]
    request_stream_inactivity_timeout_secs: u64,
    #[arg(long, default_value_t = 300)]
    request_total_timeout_secs: u64,
}

fn default_threads() -> i32 {
    let cores = reader_core::processor::fast_cores();
    #[cfg(target_os = "linux")]
    if let Some(cores) = reader_core::processor::physical_cores() {
        return cores.clamp(2, 6) as i32;
    }
    let threads = if cfg!(target_os = "android") {
        cores.clamp(2, 4)
    } else {
        (cores * 3 / 8).clamp(2, 6)
    };
    threads as i32
}

fn request_budgets(args: &Args) -> reader_core::request_budget::RequestBudgets {
    use std::time::Duration;
    reader_core::request_budget::RequestBudgets {
        connect: Duration::from_secs(args.request_connect_timeout_secs),
        queue: Duration::from_secs(args.request_queue_timeout_secs),
        cold_model_load: Duration::from_secs(args.request_cold_model_load_timeout_secs),
        warm_model_load: Duration::from_secs(args.request_warm_model_load_timeout_secs),
        warm_inference: Duration::from_secs(args.request_warm_inference_timeout_secs),
        stream_inactivity: Duration::from_secs(args.request_stream_inactivity_timeout_secs),
        total: Duration::from_secs(args.request_total_timeout_secs),
    }
}

fn emit(event: &WorkerEvent) -> Result<()> {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    write_json_frame(&mut lock, event)
}

/// The request that sound and events belong to.
struct Job<'a> {
    id: &'a str,
    generation: u64,
    sentence: u32,
    unit: u32,
    cancelled: &'a AtomicBool,
}
impl Job<'_> {
    /// `offset` counts the samples of this job before these.
    fn send(&self, samples: &[i16], rate: u32, offset: u64, last: bool) -> Result<()> {
        let stdout = std::io::stdout();
        let header = PcmHeader {
            job_id: self.id.into(),
            generation: self.generation,
            sentence: self.sentence,
            unit: self.unit,
            sample_rate: rate,
            sample_offset: offset,
            final_chunk: last,
            sample_count: samples.len() as u32,
        };
        write_pcm_frame(&mut stdout.lock(), &header, samples)
    }
}

fn process_request(
    args: &Args,
    client: &reqwest::blocking::Client,
    state: &mut EngineState,
    cancelled: &AtomicBool,
    request: WorkerRequest,
) -> Result<bool> {
    match request {
        WorkerRequest::Shutdown => Ok(true),
        WorkerRequest::Hello {
            protocol,
            incarnation,
        } => {
            anyhow::ensure!(protocol == 1, "unsupported controller protocol {protocol}");
            emit(&WorkerEvent::Ready {
                incarnation,
                engine: local::label(args, None).into(),
                device: "Worker ready; model loading is deferred until requested".into(),
            })?;
            Ok(false)
        }
        WorkerRequest::Prepare { device, voice } => {
            if let Err(error) = state.prepare(args, &device, &voice) {
                emit(&WorkerEvent::Error {
                    job_id: None,
                    generation: None,
                    code: "tts_failed".into(),
                    message: format!("{error:#}"),
                })?;
            }
            Ok(false)
        }
        WorkerRequest::Synthesize {
            job_id,
            generation,
            sentence,
            unit,
            text,
            voice,
            steps,
            language,
            speed,
            device,
        } => {
            let job = Job {
                id: &job_id,
                generation,
                sentence,
                unit,
                cancelled,
            };
            let request = local::Request {
                text: &text,
                voice: &voice,
                language: &language,
                speed,
                steps,
                device: &device,
            };
            let said = if local::speaks(&args.provider) {
                let said = state.speak(args, &request, &job, None);
                if said.is_err() && !cancelled.load(Ordering::Acquire) {
                    *state = EngineState::default();
                }
                said.map_err(|error| ("tts_failed", error))
            } else {
                remote::speak_or_fall_back(args, client, state, &request, &job)
            };
            match said {
                _ if cancelled.load(Ordering::Acquire) => {
                    emit(&WorkerEvent::Cancelled { job_id, generation })?;
                    return Ok(false);
                }
                Ok(()) => {}
                Err((code, error)) => {
                    emit(&WorkerEvent::Error {
                        job_id: Some(job_id),
                        generation: Some(generation),
                        code: code.into(),
                        message: format!("{error:#}"),
                    })?;
                    return Ok(false);
                }
            }
            emit(&WorkerEvent::Finished { job_id, generation })?;
            Ok(false)
        }
        WorkerRequest::Cancel { .. } => Ok(false),
        WorkerRequest::Recognize { .. } => {
            emit(&WorkerEvent::Error {
                job_id: None,
                generation: None,
                code: "wrong_worker".into(),
                message: "OCR requests must be sent to smalltalkai-ocr".into(),
            })?;
            Ok(false)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct JobKey {
    id: String,
    generation: u64,
}

#[derive(Default)]
struct WorkerControl {
    active: Option<JobKey>,
    queued: HashSet<JobKey>,
    canceled: HashSet<JobKey>,
    completed: HashSet<JobKey>,
    completed_order: VecDeque<JobKey>,
}

enum InputMessage {
    Request(WorkerRequest),
    Error(String),
}

fn request_job_key(request: &WorkerRequest) -> Option<JobKey> {
    match request {
        WorkerRequest::Synthesize {
            job_id, generation, ..
        } => Some(JobKey {
            id: job_id.clone(),
            generation: *generation,
        }),
        _ => None,
    }
}

fn start_control_reader(
    control: Arc<Mutex<WorkerControl>>,
    cancelled: Arc<AtomicBool>,
) -> Receiver<InputMessage> {
    let (sender, receiver) = sync_channel(8);
    std::thread::spawn(move || read_control_input(sender, control, cancelled));
    receiver
}

fn read_control_input(
    sender: SyncSender<InputMessage>,
    control: Arc<Mutex<WorkerControl>>,
    cancelled: Arc<AtomicBool>,
) {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    loop {
        let request = match read_json_frame::<WorkerRequest>(&mut reader) {
            Ok(request) => request,
            Err(error) if error.to_string().contains("failed to fill whole buffer") => break,
            Err(error) => {
                let _ = sender.send(InputMessage::Error(error.to_string()));
                break;
            }
        };
        match request {
            WorkerRequest::Cancel { job_id, generation } => {
                let key = JobKey {
                    id: job_id,
                    generation,
                };
                let mut state = control
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                record_cancel(key, &mut state, &cancelled);
            }
            request => {
                if let Some(key) = request_job_key(&request) {
                    control
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .queued
                        .insert(key);
                }
                if sender.send(InputMessage::Request(request)).is_err() {
                    break;
                }
            }
        }
    }
}

fn record_cancel(key: JobKey, state: &mut WorkerControl, cancelled: &AtomicBool) {
    if state.active.as_ref() == Some(&key) {
        cancelled.store(true, Ordering::Release);
    } else if state.queued.contains(&key) || !state.completed.contains(&key) {
        state.canceled.insert(key);
        while state.canceled.len() > 256 {
            let Some(oldest) = state.canceled.iter().next().cloned() else {
                break;
            };
            state.canceled.remove(&oldest);
        }
    }
}

fn activate_request(
    request: &WorkerRequest,
    control: &Mutex<WorkerControl>,
    cancelled: &AtomicBool,
) {
    let Some(key) = request_job_key(request) else {
        return;
    };
    let mut state = control
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.queued.remove(&key);
    let was_canceled = state.canceled.remove(&key);
    state.completed.remove(&key);
    state.completed_order.retain(|completed| completed != &key);
    state.active = Some(key);
    cancelled.store(was_canceled, Ordering::Release);
}

fn finish_request(request: &WorkerRequest, control: &Mutex<WorkerControl>, cancelled: &AtomicBool) {
    let Some(key) = request_job_key(request) else {
        return;
    };
    let mut state = control
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.active.as_ref() == Some(&key) {
        state.active = None;
    }
    state.completed.insert(key.clone());
    state.completed_order.push_back(key);
    while state.completed_order.len() > 256 {
        if let Some(expired) = state.completed_order.pop_front() {
            state.completed.remove(&expired);
        }
    }
    cancelled.store(false, Ordering::Release);
}

fn main() -> Result<()> {
    // ONNX Runtime reports usage to Microsoft unless told not to before it loads.
    std::env::set_var("ORT_DISABLE_TELEMETRY", "1");
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let budgets = request_budgets(&args);
    let client = web_client::new(&args.provider, budgets.connect)?;
    let mut state = EngineState::default();
    let control = Arc::new(Mutex::new(WorkerControl::default()));
    let cancelled = Arc::new(AtomicBool::new(false));
    let input = start_control_reader(Arc::clone(&control), Arc::clone(&cancelled));
    let mut waiting = None;
    while let Some(message) = waiting.take().or_else(|| input.recv().ok()) {
        let request = match message {
            InputMessage::Request(request) => request,
            InputMessage::Error(error) => bail!("reading worker request: {error}"),
        };
        let cold = matches!(request, WorkerRequest::Prepare { .. }) && !state.loaded();
        activate_request(&request, &control, &cancelled);
        let stop = process_request(&args, &client, &mut state, &cancelled, request.clone());
        finish_request(&request, &control, &cancelled);
        if stop? {
            break;
        }
        if cold {
            // Text that is already there compiles the same programs, and must not wait for this.
            waiting = input.recv_timeout(WARM_UP_AFTER).ok();
            if waiting.is_none() {
                if let Err(error) = state.warm_up() {
                    tracing::warn!("preparing the graphics programs failed: {error:#}");
                }
            }
        }
    }
    Ok(())
}

mod local;
mod phonon;
mod remote;
mod sherpa;
mod stretch;
#[path = "../../smalltalkai-ocr/src/web_client.rs"]
mod web_client;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_before_queued_synthesis_is_consumed_but_late_cancel_is_ignored() {
        let control = Mutex::new(WorkerControl::default());
        let canceled = AtomicBool::new(false);
        let key = JobKey {
            id: "request-a".into(),
            generation: 7,
        };
        {
            let mut state = control.lock().unwrap();
            record_cancel(key.clone(), &mut state, &canceled);
            assert!(state.canceled.contains(&key));
        }
        let request = WorkerRequest::Synthesize {
            job_id: key.id.clone(),
            generation: key.generation,
            sentence: 0,
            unit: 0,
            text: "hello".into(),
            voice: "af_heart".into(),
            steps: None,
            language: "en-us".into(),
            speed: 1.0,
            device: "cpu".into(),
        };
        activate_request(&request, &control, &canceled);
        assert!(canceled.load(Ordering::Acquire));
        finish_request(&request, &control, &canceled);
        assert!(!canceled.load(Ordering::Acquire));
        {
            let mut state = control.lock().unwrap();
            record_cancel(key.clone(), &mut state, &canceled);
            assert!(!state.canceled.contains(&key));
        }
        activate_request(&request, &control, &canceled);
        assert!(!canceled.load(Ordering::Acquire));
    }
}
