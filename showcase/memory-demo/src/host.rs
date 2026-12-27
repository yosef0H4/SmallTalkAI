//! The measured process. It does with the model what the app does, one step at a time.
//!
//! "SmallTalk" uses the app's own supervisor and worker program. "Baseline" loads the same engine
//! into this process, as an app without a worker would.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use smalltalkai::capture::inference_supervisor::{WorkerConfig, WorkerSupervisor};
use smalltalkai::config::{AppConfig, InferenceDevice, ModelSelectionMode};
use smalltalkai::infer::{chunks, crispasr::CrispAsr};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The engine's library prints to the same output, so our lines are marked.
const MARK: &str = "MEMDEMO\t";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    Load,
    Run,
    Unload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub gpu: bool,
    pub baseline: bool,
}

#[derive(Serialize, Deserialize)]
enum Event {
    Worker(u32),
    Done(String),
    Failed(String),
}

pub fn sound() -> PathBuf {
    smalltalkai::models::smoke_audio_path()
}

/// The runtime the app has for this model on the chosen device.
pub fn runtime(gpu: bool) -> Result<reader_core::routing::Runtime> {
    let backend = if gpu { "vulkan" } else { "cpu" };
    reader_core::routing::registry()
        .runtimes
        .into_iter()
        .find(|runtime| {
            runtime.feature == reader_core::routing::Feature::Stt
                && runtime.engine == "crispasr"
                && runtime.backend == backend
        })
        .context("This computer has no runtime for the model")
}

/// The app's own worker settings, with the model and device of the demo.
pub fn worker(gpu: bool) -> Result<WorkerConfig> {
    let mut config = AppConfig::load()?;
    let asset = runtime(gpu)?.asset.context("The runtime has no files")?;
    config.speech.selection_mode = ModelSelectionMode::SingleModel;
    config.speech.runtime_dir = smalltalkai::assets::directory(&asset)
        .to_string_lossy()
        .into_owned();
    config.speech.inference_device = if gpu {
        InferenceDevice::Gpu
    } else {
        InferenceDevice::Cpu
    };
    // Nothing unloads by itself between two steps.
    config.speech.idle_worker_timeout_secs = 3600;
    let model = config.model_dir_path().join(crate::MODEL);
    WorkerConfig::for_model(&config, "single", model)
}

fn say(event: &Event) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{MARK}{}", serde_json::to_string(event)?)?;
    Ok(out.flush()?)
}

/// The `--host` side.
pub fn run(setup: Setup) -> Result<()> {
    let config = worker(setup.gpu)?;
    let sound = sound();
    let mut supervisor = None;
    let mut engine = None;
    if !setup.baseline {
        let own = WorkerSupervisor::new(config.clone());
        let pid = own.pid_tracker();
        std::thread::spawn(move || {
            let mut last = 0;
            loop {
                let now = pid.load(Ordering::SeqCst);
                if now != last && say(&Event::Worker(now)).is_err() {
                    return;
                }
                last = now;
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        supervisor = Some(own);
    }
    for line in std::io::stdin().lock().lines() {
        let step: Step = serde_json::from_str(&line?)?;
        let result = match &mut supervisor {
            Some(worker) => with_worker(worker, step, &sound),
            None => in_process(&mut engine, &config, step, &sound),
        };
        say(&match result {
            Ok(text) => Event::Done(text),
            Err(error) => Event::Failed(format!("{error:#}")),
        })?;
    }
    if let Some(mut worker) = supervisor {
        worker.shutdown_now()?;
    }
    Ok(())
}

fn with_worker(worker: &mut WorkerSupervisor, step: Step, sound: &Path) -> Result<String> {
    match step {
        Step::Load => worker.warm_up(|| {}).map(|()| String::new()),
        Step::Run => worker.transcribe_wav(1, sound).map(|said| said.text),
        Step::Unload => worker.shutdown_now().map(|()| String::new()),
    }
}

fn in_process(
    engine: &mut Option<CrispAsr>,
    config: &WorkerConfig,
    step: Step,
    sound: &Path,
) -> Result<String> {
    match step {
        Step::Load => {
            let gpu = config.inference_device == InferenceDevice::Gpu;
            let loaded = CrispAsr::load(
                &config.runtime_dir,
                &config.model_path,
                gpu,
                &config.transcription_language,
                None,
            )?;
            chunks::warm_up(0, |silence| loaded.transcribe_pcm16_16k(silence))?;
            *engine = Some(loaded);
        }
        Step::Run => {
            let engine = engine.as_ref().context("Load the model first")?;
            let sound = smalltalkai::infer::crispasr::read_wav(sound)?;
            return Ok(engine.transcribe(&sound, false)?.text);
        }
        Step::Unload => *engine = None,
    }
    Ok(String::new())
}

/// The window's side of a running host.
pub struct Host {
    child: Child,
    output: BufReader<std::process::ChildStdout>,
    worker: Arc<AtomicU32>,
    // Ends the worker too if the window goes away.
    #[cfg(windows)]
    _job: reader_core::windows_job::Job,
}

impl Host {
    pub fn start(setup: Setup, worker_pid: Arc<AtomicU32>) -> Result<Self> {
        let config = worker(setup.gpu)?;
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("--host")
            .args(setup.gpu.then_some("--gpu"))
            .args(setup.baseline.then_some("--baseline"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        reader_core::native_paths::configure_worker_libraries(&mut command, &config.runtime_dir)?;
        if let Some(adapter) = &config.vulkan_adapter {
            command.env("SMALLTALKAI_VULKAN_ADAPTER", adapter);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .context("Could not start the measured process")?;
        #[cfg(windows)]
        let job = match reader_core::windows_job::Job::attach(&child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                return Err(error.into());
            }
        };
        let output = BufReader::new(
            child
                .stdout
                .take()
                .context("No output from the measured process")?,
        );
        Ok(Self {
            child,
            output,
            worker: worker_pid,
            #[cfg(windows)]
            _job: job,
        })
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    pub fn step(&mut self, step: Step) -> Result<String> {
        let input = self
            .child
            .stdin
            .as_mut()
            .context("The measured process has ended")?;
        writeln!(input, "{}", serde_json::to_string(&step)?)?;
        input.flush()?;
        let mut line = Vec::new();
        loop {
            line.clear();
            if self.output.read_until(b'\n', &mut line)? == 0 {
                anyhow::bail!("The measured process ended");
            }
            let text = String::from_utf8_lossy(&line);
            let Some(event) = text.strip_prefix(MARK) else {
                continue;
            };
            match serde_json::from_str(event)? {
                Event::Worker(pid) => self.worker.store(pid, Ordering::SeqCst),
                Event::Done(text) => return Ok(text),
                Event::Failed(error) => anyhow::bail!(error),
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The host closes its worker when its input ends.
        drop(self.child.stdin.take());
        for _ in 0..60 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
