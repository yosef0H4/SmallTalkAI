//! A private stdin/stdout protocol between the demo's native executables.
use crate::{model::Engine, Mode, Options};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const PREFIX: &str = "MEMDEMO\t";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Ready,
    Worker { pid: Option<u32> },
    Loaded,
    Transcribed { text: String },
    Cleaned,
    Error { message: String },
}

pub fn sibling(name: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .context("Cannot resolve the executable directory")?;
    Ok(dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

pub struct ChildLink {
    process: Child,
    input: Option<ChildStdin>,
    events: mpsc::Receiver<Event>,
    errors: Arc<Mutex<VecDeque<String>>>,
    #[cfg(windows)]
    job: Option<WindowsJob>,
}

impl ChildLink {
    pub fn spawn(executable: &Path, options: &Options, is_host: bool) -> Result<Self> {
        let mut command = Command::new(executable);
        command
            .arg(serde_json::to_string(options)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            let mut dirs = crate::model::library_dirs(&options.runtime);
            if let Some(paths) = std::env::var_os("LD_LIBRARY_PATH") {
                dirs.extend(std::env::split_paths(&paths));
            }
            command.env("LD_LIBRARY_PATH", std::env::join_paths(dirs)?);
            // The worker's parent is the host's main thread. The UI spawns the
            // host from a thread pool, so host shutdown uses its stdin pipe.
            if !is_host {
                let parent = std::process::id() as libc::pid_t;
                unsafe {
                    command.pre_exec(move || {
                        if libc::prctl(
                            libc::PR_SET_PDEATHSIG,
                            libc::SIGKILL as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                        ) != 0
                        {
                            return Err(io::Error::last_os_error());
                        }
                        if libc::getppid() != parent {
                            return Err(io::Error::other(
                                "The parent exited before the demo process started",
                            ));
                        }
                        Ok(())
                    });
                }
            }
        }
        let mut process = command
            .spawn()
            .with_context(|| format!("Cannot launch {}", executable.display()))?;
        #[cfg(windows)]
        let job = if is_host {
            match WindowsJob::attach(&process) {
                Ok(job) => Some(job),
                Err(error) => {
                    let _ = process.kill();
                    let _ = process.wait();
                    return Err(error);
                }
            }
        } else {
            None
        };
        #[cfg(not(windows))]
        let _ = is_host;
        let input = process.stdin.take();
        let output = process.stdout.take().expect("piped stdout");
        let stderr = process.stderr.take().expect("piped stderr");
        let (sender, events) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Some(payload) = line.strip_prefix(PREFIX) {
                    if let Ok(event) = serde_json::from_str(payload) {
                        if sender.send(event).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let recent = errors.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut log) = recent.lock() {
                    if log.len() == 8 {
                        log.pop_front();
                    }
                    log.push_back(line.chars().take(350).collect());
                }
            }
        });
        let mut link = Self {
            process,
            input,
            events,
            errors,
            #[cfg(windows)]
            job,
        };
        anyhow::ensure!(
            matches!(link.receive()?, Event::Ready),
            "Expected a ready message"
        );
        Ok(link)
    }

    pub fn pid(&self) -> u32 {
        self.process.id()
    }

    pub fn send(&mut self, action: &str) -> Result<()> {
        let input = self
            .input
            .as_mut()
            .context("The process input pipe is closed")?;
        writeln!(input, "{action}")?;
        input.flush()?;
        Ok(())
    }

    pub fn receive(&mut self) -> Result<Event> {
        match self.events.recv_timeout(Duration::from_secs(120)) {
            Ok(Event::Error { message }) => anyhow::bail!("{message}{}", self.error_tail()),
            Ok(event) => Ok(event),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                anyhow::bail!("The demo process timed out{}", self.error_tail())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = self.process.try_wait()?;
                anyhow::bail!(
                    "The demo process closed its output: {status:?}{}",
                    self.error_tail()
                );
            }
        }
    }

    pub fn finish(&mut self) -> Result<()> {
        // These demo processes only read inputs. Use OS teardown at the
        // process boundary instead of running the runtime's DLL destructors.
        if self.process.try_wait()?.is_none() {
            self.process.kill()?;
            self.process.wait()?;
        }
        self.input.take();
        Ok(())
    }

    fn error_tail(&self) -> String {
        self.errors
            .lock()
            .ok()
            .filter(|lines| !lines.is_empty())
            .map(|lines| format!("\n{}", lines.iter().cloned().collect::<Vec<_>>().join("\n")))
            .unwrap_or_default()
    }
}

impl Drop for ChildLink {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let _ = self.finish();
        }
        #[cfg(windows)]
        self.job.take();
    }
}

fn emit(event: Event) -> Result<()> {
    let mut output = io::stdout().lock();
    writeln!(output, "{PREFIX}{}", serde_json::to_string(&event)?)?;
    output.flush()?;
    Ok(())
}

pub fn run_child(worker_process: bool) -> Result<()> {
    let args = std::env::args()
        .nth(1)
        .context("Expected demo options as JSON")?;
    let options: Options = serde_json::from_str(&args)?;
    let isolated = !worker_process && options.mode == Mode::Isolated;
    let mut engine = Engine::default();
    let mut worker = None;
    emit(Event::Ready)?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line == "exit" {
            break;
        }
        let reply = if isolated {
            worker_action(&options, &mut worker, &line)
        } else {
            native_action(&options, &mut engine, &line)
        };
        emit(reply.unwrap_or_else(|error| Event::Error {
            message: format!("{error:#}"),
        }))?;
    }
    if let Some(mut worker) = worker {
        worker.finish()?;
    }
    Ok(())
}

fn native_action(options: &Options, engine: &mut Engine, action: &str) -> Result<Event> {
    match action {
        "load" => {
            engine.load(options)?;
            Ok(Event::Loaded)
        }
        "transcribe" => Ok(Event::Transcribed {
            text: engine.transcribe(&options.audio)?,
        }),
        "cleanup" => {
            engine.unload_model();
            Ok(Event::Cleaned)
        }
        _ => anyhow::bail!("Unknown demo step"),
    }
}

fn worker_action(options: &Options, worker: &mut Option<ChildLink>, action: &str) -> Result<Event> {
    match action {
        "load" => {
            anyhow::ensure!(worker.is_none(), "Close the current worker first");
            let mut child = ChildLink::spawn(&sibling("memdemo-worker")?, options, false)?;
            emit(Event::Worker {
                pid: Some(child.pid()),
            })?;
            let result = child.send("load").and_then(|()| child.receive());
            if result.is_ok() {
                *worker = Some(child);
            } else {
                drop(child);
                emit(Event::Worker { pid: None })?;
            }
            result
        }
        "transcribe" => {
            let child = worker.as_mut().context("Load the model first")?;
            child.send("transcribe")?;
            child.receive()
        }
        "cleanup" => {
            let mut child = worker.take().context("Load the model first")?;
            let result = child.finish();
            emit(Event::Worker { pid: None })?;
            result?;
            Ok(Event::Cleaned)
        }
        _ => anyhow::bail!("Unknown demo step"),
    }
}

#[cfg(windows)]
struct WindowsJob(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl WindowsJob {
    fn attach(process: &Child) -> Result<Self> {
        use std::{os::windows::io::AsRawHandle, ptr::null};
        use windows_sys::Win32::System::JobObjects::*;
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error()).context("Cannot create the demo's process job");
        }
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error())
                .context("Cannot configure the demo's process job");
        }
        if unsafe { AssignProcessToJobObject(handle, process.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error())
                .context("Cannot supervise the demo's external processes");
        }
        Ok(job)
    }
}

#[cfg(windows)]
// A job's handle may be closed from any thread. It is never aliased.
unsafe impl Send for WindowsJob {}

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}
