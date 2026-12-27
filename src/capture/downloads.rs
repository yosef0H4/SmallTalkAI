//! Downloads of dictation models: two at a time, the rest wait.
use super::events::{message, notice, EventBuffer};
use crate::common::shell_protocol::{NoticeLevel, ServiceEvent, ShellResponse};
use crate::config::AppConfig;
use crate::models::DownloadCancellation;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

const AT_ONCE: usize = 2;

#[derive(Debug)]
pub enum News {
    Progress {
        filename: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Finished {
        filename: String,
        result: Result<PathBuf, String>,
        cancelled: bool,
    },
}
/// Brings news from the download threads to whoever owns the [`Downloads`].
pub type Tell = Arc<dyn Fn(News) + Send + Sync>;

struct Job {
    config: AppConfig,
    cancellation: Arc<DownloadCancellation>,
    running: bool,
}
pub struct Downloads {
    jobs: HashMap<String, Job>,
    queue: VecDeque<String>,
    running: usize,
    tell: Tell,
}

fn event(step: &str, filename: String) -> ServiceEvent {
    let mut event = ServiceEvent::simple(format!("model_download_{step}"));
    event.values.insert("filename".into(), filename);
    event
}

impl Downloads {
    pub fn new(tell: Tell) -> Self {
        Self {
            jobs: HashMap::new(),
            queue: VecDeque::new(),
            running: 0,
            tell,
        }
    }

    pub fn start(
        &mut self,
        config: &AppConfig,
        filename: String,
        events: &mut EventBuffer,
    ) -> ShellResponse {
        if let Err(error) = crate::config::validate_model_filename(&filename) {
            return ShellResponse::error(error.to_string());
        }
        if !self.jobs.contains_key(&filename) {
            let job = Job {
                config: config.clone(),
                cancellation: Arc::default(),
                running: false,
            };
            self.jobs.insert(filename.clone(), job);
            self.queue.push_back(filename.clone());
            events.push(event("queued", filename));
            self.next();
        }
        message(true, "capture.downloadQueued")
    }

    pub fn cancel(&mut self, filename: String, events: &mut EventBuffer) -> ShellResponse {
        let Some(job) = self.jobs.get(&filename) else {
            return ShellResponse::error("download is not active");
        };
        if !job.cancellation.cancel() {
            return ShellResponse::error("download already finished");
        }
        if !job.running {
            self.jobs.remove(&filename);
            self.queue.retain(|queued| queued != &filename);
            events.push(event("cancelled", filename));
        }
        ShellResponse::ok("download cancellation requested")
    }

    pub fn remove_model(&self, filename: &str) -> Result<AppConfig, ShellResponse> {
        if self.jobs.contains_key(filename) {
            return Err(ShellResponse::error("Wait for the download to finish"));
        }
        crate::models::remove_model(filename)
            .map_err(|error| ShellResponse::error(error.to_string()))
    }

    /// Asks all of them to stop. Returns whether there were any.
    pub fn cancel_all(&self) -> bool {
        for job in self.jobs.values() {
            job.cancellation.cancel();
        }
        !self.jobs.is_empty()
    }

    /// Returns whether the finished model was chosen for something, so settings changed.
    pub fn news(&mut self, news: News, events: &mut EventBuffer) -> bool {
        let (filename, result, cancelled) = match news {
            News::Progress {
                filename,
                downloaded,
                total,
            } => {
                let mut event = event("progress", filename);
                event
                    .values
                    .insert("downloaded".into(), downloaded.to_string());
                if let Some(total) = total {
                    event.values.insert("total".into(), total.to_string());
                }
                events.push(event);
                return false;
            }
            News::Finished {
                filename,
                result,
                cancelled,
            } => (filename, result, cancelled),
        };
        self.jobs.remove(&filename);
        self.running = self.running.saturating_sub(1);
        self.next();
        match result {
            _ if cancelled => events.push(event("cancelled", filename)),
            Ok(path) => {
                let chosen = crate::modules::persist_auto_select(&filename);
                let mut event = event("complete", filename);
                event
                    .values
                    .insert("path".into(), path.display().to_string());
                events.push(event);
                match chosen {
                    Ok(changes) => return changes.stt,
                    Err(error) => {
                        tracing::warn!(%error, "automatic selection after download failed")
                    }
                }
            }
            Err(error) => {
                let known = crate::localization::contains(&error);
                let text = if known {
                    &error
                } else {
                    "notice.downloadFailed"
                };
                let mut event = notice(NoticeLevel::Error, text);
                event.kind = "model_download_failed".into();
                event.values.insert("filename".into(), filename);
                events.push(event);
            }
        }
        false
    }

    fn next(&mut self) {
        while self.running < AT_ONCE {
            let Some(filename) = self.queue.pop_front() else {
                break;
            };
            let Some(job) = self.jobs.get_mut(&filename) else {
                continue;
            };
            job.running = true;
            self.running += 1;
            let (config, cancellation) = (job.config.clone(), Arc::clone(&job.cancellation));
            let tell = Arc::clone(&self.tell);
            std::thread::spawn(move || {
                let mut told = None;
                let result = crate::models::download_model_cancellable(
                    &config,
                    &filename,
                    &cancellation,
                    |downloaded, total| {
                        // Every piece of a fast download would be thousands of events.
                        let now = std::time::Instant::now();
                        if total != Some(downloaded)
                            && told.is_some_and(|last| {
                                now - last < std::time::Duration::from_millis(150)
                            })
                        {
                            return;
                        }
                        told = Some(now);
                        tell(News::Progress {
                            filename: filename.clone(),
                            downloaded,
                            total,
                        });
                    },
                )
                .map_err(|error| {
                    tracing::error!(error = %format!("{error:#}"), "model download failed");
                    crate::download::reason(&error)
                });
                let cancelled = cancellation.finish();
                tell(News::Finished {
                    filename,
                    result,
                    cancelled,
                });
            });
        }
    }
}
