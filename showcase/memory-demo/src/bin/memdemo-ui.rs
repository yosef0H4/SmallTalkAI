#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#[path = "../discover.rs"]
mod discover;

use anyhow::{Context, Result};
use memory_demo::{
    process::{self, ChildLink, Event},
    telemetry::{self, Reading, Target},
    Backend, Mode, Options,
};
use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Ready,
    Loaded,
    Transcribed,
    Cleaned,
}

#[derive(Serialize)]
struct Status {
    phase: Option<Phase>,
    transcript: Option<String>,
}

struct Session {
    options: Options,
    phase: Phase,
    host: ChildLink,
}

#[derive(Clone)]
struct Targets {
    backend: Backend,
    host: Target,
    worker: Option<Target>,
}

#[derive(Default)]
struct Demo {
    session: Mutex<Option<Session>>,
    targets: Mutex<Option<Targets>>,
}

impl Demo {
    fn perform(&self, action: &str, options: Option<Options>) -> Result<Status> {
        let mut session = self.session.lock().unwrap();
        if action == "start" {
            anyhow::ensure!(session.is_none(), "End the current session first");
            let options = options
                .context("Choose the demo inputs first")?
                .validated()?;
            let host = ChildLink::spawn(&process::sibling("memdemo-host")?, &options, true)?;
            *self.targets.lock().unwrap() = Some(Targets {
                backend: options.backend,
                host: Target {
                    name: "memdemo-host",
                    pid: host.pid(),
                    can_use_gpu: false,
                },
                worker: None,
            });
            *session = Some(Session {
                options,
                phase: Phase::Ready,
                host,
            });
            return Ok(Status {
                phase: Some(Phase::Ready),
                transcript: None,
            });
        }
        if action == "end" {
            let stopped = session.take().map(|mut session| session.host.finish());
            *self.targets.lock().unwrap() = None;
            stopped.transpose()?;
            return Ok(Status {
                phase: None,
                transcript: None,
            });
        }
        let session = session.as_mut().context("Start a session first")?;
        match (action, session.phase) {
            ("load", Phase::Ready | Phase::Cleaned) => {
                if session.options.mode == Mode::Single {
                    if let Some(targets) = self.targets.lock().unwrap().as_mut() {
                        targets.host.can_use_gpu = true;
                    }
                }
            }
            ("transcribe" | "cleanup", Phase::Loaded | Phase::Transcribed) => {}
            _ => anyhow::bail!("That step is unavailable in the current phase"),
        }

        session.host.send(action)?;
        let (phase, transcript) = loop {
            match session.host.receive()? {
                Event::Worker { pid } => {
                    if let Some(targets) = self.targets.lock().unwrap().as_mut() {
                        targets.worker = pid.map(|pid| Target {
                            name: "memdemo-worker",
                            pid,
                            can_use_gpu: true,
                        });
                    }
                }
                Event::Loaded => break (Phase::Loaded, None),
                Event::Transcribed { text } => break (Phase::Transcribed, Some(text)),
                Event::Cleaned => break (Phase::Cleaned, None),
                _ => anyhow::bail!("Unexpected response from the demo process"),
            }
        };
        session.phase = phase;
        Ok(Status {
            phase: Some(phase),
            transcript,
        })
    }
}

#[tauri::command]
fn default_paths() -> discover::Defaults {
    discover::find()
}

#[tauri::command]
async fn step(
    demo: tauri::State<'_, Arc<Demo>>,
    action: String,
    options: Option<Options>,
) -> Result<Status, String> {
    let demo = Arc::clone(demo.inner());
    tauri::async_runtime::spawn_blocking(move || demo.perform(&action, options))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn readings(demo: tauri::State<'_, Arc<Demo>>) -> Result<Vec<Reading>, String> {
    let targets = demo.targets.lock().unwrap().clone();
    let Some(targets) = targets else {
        return Ok(Vec::new());
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut processes = vec![targets.host];
        processes.extend(targets.worker);
        telemetry::sample(&processes, targets.backend)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn window_action(window: tauri::WebviewWindow, action: &str) -> Result<bool, String> {
    match action {
        "drag" => window.start_dragging(),
        "minimize" => window.minimize(),
        "maximize" => window.is_maximized().and_then(|maximized| {
            if maximized {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }),
        "close" => {
            return window
                .close()
                .map(|()| false)
                .map_err(|error| error.to_string())
        }
        "state" => Ok(()),
        _ => return Err("Unknown window action".into()),
    }
    .and_then(|()| window.is_maximized())
    .map_err(|error| error.to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(Arc::new(Demo::default()))
        .invoke_handler(tauri::generate_handler![
            default_paths,
            step,
            readings,
            window_action
        ])
        .run(tauri::generate_context!())
        .expect("Cannot start Inference Memory Demo");
}
