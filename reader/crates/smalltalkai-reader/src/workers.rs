//! The voice programs: starting, sharing, resting and ending them.
use super::*;

pub(crate) struct WorkerSupervisor {
    pub(crate) worker: Mutex<Option<WorkerHandle>>,
    pub(crate) active_request: Mutex<Option<(String, String)>>,
    pub(crate) request_watchers: Arc<Mutex<HashSet<String>>>,
    pub(crate) kill: Mutex<Option<ChildKill>>,
    pub(crate) cancel_writer: Mutex<Option<CancelWriter>>,
    pub(crate) speculation: Mutex<Option<(u64, String, String)>>,
    pub(crate) idle_workers: Arc<(Mutex<Vec<IdleWorker>>, Condvar, AtomicBool)>,
    /// The program whose window needs the voice. Nothing is unloaded for being idle while it runs.
    pub(crate) window: Arc<AtomicU32>,
    pub(crate) retiring: Arc<AtomicBool>,
    pub(crate) published_device: Arc<RwLock<Option<String>>>,
    pub(crate) model_lifecycle: Arc<RwLock<ModelLifecycle>>,
    pub(crate) events: model_events::ModelEvents,
    pub(crate) residency: RwLock<Option<reader_core::residency::Estimate>>,
    pub(crate) desktop_priority_waiters: AtomicUsize,
}

pub(crate) struct DesktopTtsPriority<'a>(pub(crate) &'a AtomicUsize);

impl Drop for DesktopTtsPriority<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) struct OwnedWorkerRequest<'a> {
    pub(crate) supervisor: &'a WorkerSupervisor,
    pub(crate) request_id: String,
    pub(crate) incarnation: String,
}

impl Drop for OwnedWorkerRequest<'_> {
    fn drop(&mut self) {
        let mut active = self
            .supervisor
            .active_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.as_ref().is_some_and(|(id, incarnation)| {
            id == &self.request_id && incarnation == &self.incarnation
        }) {
            *active = None;
        }
    }
}

pub(crate) struct IdleWorker {
    pub(crate) worker: WorkerHandle,
    pub(crate) kill: ChildKill,
    pub(crate) deadline: Instant,
}

pub(crate) fn terminate_idle(mut idle: IdleWorker) {
    if let Err(error) = terminate_child(&idle.kill) {
        tracing::warn!(%error, "could not terminate cached speech worker");
        // Avoid waiting forever on an unsignalled child.
        let _ = idle.worker.child.kill();
    }
    let _ = idle.worker.child.wait();
}

#[derive(Debug, Clone)]
pub(crate) struct ModelLifecycle {
    pub(crate) status: String,
    pub(crate) revision: u64,
}

impl ModelLifecycle {
    pub(crate) fn transition(&mut self, status: &str) {
        if self.status != status {
            self.status = status.to_owned();
            self.revision = self.revision.saturating_add(1);
        }
    }
}

pub(crate) struct WorkerHandle {
    pub(crate) child: Child,
    pub(crate) stdin: ChildStdin,
    pub(crate) cancel_stdin: File,
    pub(crate) stdin_write_gate: Arc<Mutex<()>>,
    pub(crate) stdout: BufReader<ChildStdout>,
    pub(crate) fingerprint: String,
    pub(crate) keep_warm_seconds: u16,
    pub(crate) last_used: Instant,
    pub(crate) device: String,
    pub(crate) incarnation: String,
    pub(crate) retiring: Arc<AtomicBool>,
    pub(crate) model_lifecycle: Arc<RwLock<ModelLifecycle>>,
    pub(crate) events: model_events::ModelEvents,
    pub(crate) model_id: String,
    pub(crate) runtime_id: String,
    pub(crate) language: String,
    pub(crate) native: bool,
    pub(crate) loading: bool,
    pub(crate) loaded: bool,
}

pub(crate) struct CancelWriter {
    pub(crate) incarnation: String,
    pub(crate) stdin: File,
    pub(crate) write_gate: Arc<Mutex<()>>,
}

impl WorkerHandle {
    pub(crate) fn write_request(&mut self, request: &WorkerRequest) -> Result<()> {
        let _gate = self
            .stdin_write_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.native
            && !self.loading
            && matches!(
                request,
                WorkerRequest::Prepare { .. } | WorkerRequest::Synthesize { .. }
            )
        {
            self.events.record(
                "tts",
                &self.model_id,
                &self.runtime_id,
                &self.language,
                "loading",
            );
            self.loading = true;
        }
        write_json_frame(&mut self.stdin, request)
    }
    pub(crate) fn mark_loaded(&mut self) {
        if self.native && !self.loaded {
            self.loaded = true;
            self.events.record(
                "tts",
                &self.model_id,
                &self.runtime_id,
                &self.language,
                "loaded",
            );
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        let exited = terminate_and_reap_child(&mut self.child);
        if self.native && self.loading && exited {
            self.events.record(
                "tts",
                &self.model_id,
                &self.runtime_id,
                &self.language,
                if self.loaded {
                    "unloaded"
                } else {
                    "loading_canceled"
                },
            );
        }
    }
}

#[cfg(unix)]
pub(crate) fn duplicate_child_stdin(stdin: &ChildStdin) -> Result<File> {
    use std::os::fd::AsFd;
    Ok(File::from(stdin.as_fd().try_clone_to_owned()?))
}

#[cfg(windows)]
pub(crate) fn duplicate_child_stdin(stdin: &ChildStdin) -> Result<File> {
    use std::os::windows::io::AsHandle;
    Ok(File::from(stdin.as_handle().try_clone_to_owned()?))
}

#[cfg(target_os = "linux")]
pub(crate) struct ChildKill {
    pub(crate) incarnation: String,
    pub(crate) pidfd: std::os::fd::OwnedFd,
}

#[cfg(windows)]
pub(crate) struct ChildKill {
    pub(crate) incarnation: String,
    pub(crate) process: std::os::windows::io::OwnedHandle,
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) struct ChildKill {
    pub(crate) incarnation: String,
}

pub(crate) fn speculation_mismatch(
    marker: &(u64, String, String),
    generation: u64,
    expected: &str,
) -> bool {
    marker.0 == generation && marker.2 != expected
}

/// How soon a voice that was kept for an open window is looked at again.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

fn window_is_open(window: &AtomicU32) -> bool {
    let pid = window.load(Ordering::Acquire);
    let open = pid != 0 && reader_core::residency::runs(pid);
    if pid != 0 && !open {
        window.store(0, Ordering::Release);
    }
    open
}

impl WorkerSupervisor {
    /// How long to wait before looking again, while a window needs the voice.
    pub(crate) fn kept_for_window(&self) -> Option<Duration> {
        window_is_open(&self.window).then_some(LOOK_AGAIN)
    }
    pub(crate) fn new(events: model_events::ModelEvents) -> Self {
        let idle_workers = Arc::new((
            Mutex::new(Vec::<IdleWorker>::new()),
            Condvar::new(),
            AtomicBool::new(false),
        ));
        let weak = Arc::downgrade(&idle_workers);
        let window = Arc::new(AtomicU32::new(0));
        let needed = Arc::clone(&window);
        std::thread::spawn(move || {
            let Some(cache) = weak.upgrade() else { return };
            let (lock, changed, closed) = &*cache;
            let mut entries = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if closed.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                if let Some(index) = entries.iter().position(|entry| entry.deadline <= now) {
                    if window_is_open(&needed) {
                        entries[index].deadline = now + LOOK_AGAIN;
                        continue;
                    }
                    let entry = entries.remove(index);
                    drop(entries);
                    terminate_idle(entry);
                    entries = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    continue;
                }
                entries = if let Some(deadline) = entries.iter().map(|entry| entry.deadline).min() {
                    changed
                        .wait_timeout(entries, deadline.saturating_duration_since(now))
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0
                } else {
                    changed
                        .wait(entries)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                };
            }
        });
        Self {
            worker: Mutex::new(None),
            active_request: Mutex::new(None),
            request_watchers: Arc::new(Mutex::new(HashSet::new())),
            kill: Mutex::new(None),
            cancel_writer: Mutex::new(None),
            speculation: Mutex::new(None),
            events,
            residency: RwLock::new(None),
            idle_workers,
            window,
            retiring: Arc::new(AtomicBool::new(false)),
            published_device: Arc::new(RwLock::new(None)),
            desktop_priority_waiters: AtomicUsize::new(0),
            model_lifecycle: Arc::new(RwLock::new(ModelLifecycle {
                status: "Unloaded".into(),
                revision: 0,
            })),
        }
    }

    pub(crate) fn own_request(
        &self,
        request_id: &str,
        incarnation: &str,
    ) -> OwnedWorkerRequest<'_> {
        *self
            .active_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((request_id.to_owned(), incarnation.to_owned()));
        OwnedWorkerRequest {
            supervisor: self,
            request_id: request_id.to_owned(),
            incarnation: incarnation.to_owned(),
        }
    }

    pub(crate) fn terminate_if_request_owner(
        &self,
        request_id: &str,
        expected_incarnation: &str,
    ) -> Result<bool> {
        let active = self
            .active_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some((owner, incarnation)) = active.as_ref() else {
            return Ok(false);
        };
        if owner != request_id || incarnation != expected_incarnation {
            return Ok(false);
        }
        self.terminate_if_incarnation(incarnation)
    }
    pub(crate) fn start_request_watcher(
        self: &Arc<Self>,
        request_id: &str,
        lifetime: &request_lifetime::RequestLifetime,
        incarnation: &str,
    ) {
        let inserted = self
            .request_watchers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request_id.to_owned());
        if !inserted {
            return;
        }
        let supervisor = Arc::clone(self);
        let watchers = Arc::clone(&self.request_watchers);
        let lifetime = lifetime.clone();
        let request_id = request_id.to_owned();
        let incarnation = incarnation.to_owned();
        std::thread::spawn(move || {
            let hard_deadline = lifetime.hard_deadline();
            loop {
                if lifetime.stage() == reader_core::request_budget::RequestStage::Finished {
                    break;
                }
                if Instant::now() >= hard_deadline || lifetime.check().is_err() {
                    let _ = supervisor.terminate_if_request_owner(&request_id, &incarnation);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            watchers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&request_id);
        });
    }
    // Called only with the active worker mutex held. Cancellation always targets
    // the active kill handle; cache entries are never visible to that path.
    pub(crate) fn select_worker(
        &self,
        slot: &mut Option<WorkerHandle>,
        config: &AppConfig,
    ) -> Result<()> {
        // A settings change applies to cached models too. Their lifetime starts
        // at completed work, rather than extending each time another model wins.
        let (lock, changed, _) = &*self.idle_workers;
        let mut entries = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in entries.iter_mut() {
            entry.deadline = entry.worker.last_used
                + Duration::from_secs(u64::from(config.playback.keep_warm_seconds));
        }
        changed.notify_one();
        drop(entries);
        let expected = fingerprint(config);
        if slot
            .as_ref()
            .is_some_and(|worker| worker.fingerprint == expected)
        {
            let worker = slot.as_mut().unwrap();
            worker.keep_warm_seconds = config.playback.keep_warm_seconds;
            worker.language.clone_from(&config.speech.language);
            return Ok(());
        }
        let (lock, changed, _) = &*self.idle_workers;
        let mut cache = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let restored = cache
            .iter()
            .position(|entry| {
                entry.worker.fingerprint == expected && entry.deadline > Instant::now()
            })
            .map(|index| cache.remove(index));
        let mut evicted = Vec::new();
        for index in (0..cache.len()).rev() {
            if cache[index].deadline <= Instant::now() {
                evicted.push(cache.remove(index));
            }
        }
        if let Some(current) = slot.take() {
            let identity = self
                .kill
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            *self
                .cancel_writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            if let Some(identity) = identity {
                if identity.incarnation != current.incarnation {
                    *slot = Some(current);
                    *self
                        .kill
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(identity);
                    if let Some(entry) = restored {
                        cache.push(entry);
                    }
                    cache.append(&mut evicted);
                    bail!("speech worker identity mismatch during cache switch");
                }
                let deadline =
                    current.last_used + Duration::from_secs(current.keep_warm_seconds as u64);
                let entry = IdleWorker {
                    worker: current,
                    kill: identity,
                    deadline,
                };
                if entry.deadline > Instant::now() {
                    cache.push(entry);
                } else {
                    evicted.push(entry);
                }
            } else {
                let mut old = Some(current);
                discard_worker(&mut old);
            }
        }
        changed.notify_one();
        drop(cache);
        for entry in evicted {
            terminate_idle(entry);
        }
        if let Some(mut entry) = restored {
            if matches!(entry.worker.child.try_wait(), Ok(None)) {
                self.retiring.store(false, Ordering::Release);
                if let Err(error) = self.install_cancel_writer(&entry.worker) {
                    terminate_idle(entry);
                    return Err(error);
                }
                *self
                    .kill
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(entry.kill);
                entry.worker.keep_warm_seconds = config.playback.keep_warm_seconds;
                entry.worker.language.clone_from(&config.speech.language);
                *slot = Some(entry.worker);
            } else {
                let _ = entry.worker.child.wait();
            }
        }
        Ok(())
    }
    pub(crate) fn clear_idle_workers(&self) {
        let (lock, changed, _) = &*self.idle_workers;
        let entries = std::mem::take(
            &mut *lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        changed.notify_one();
        for entry in entries {
            terminate_idle(entry);
        }
    }
    pub(crate) fn set_model_status(&self, status: &str) {
        self.model_lifecycle
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .transition(status);
    }
    pub(crate) fn mark_model_loading(&self) {
        let mut lifecycle = self
            .model_lifecycle
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        lifecycle.transition("Loading");
    }
    pub(crate) fn model_lifecycle(&self) -> ModelLifecycle {
        self.model_lifecycle
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    pub(crate) fn set_published_device(&self, device: Option<String>) {
        *self
            .published_device
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = device;
    }
    pub(crate) fn published_device(&self) -> Option<String> {
        self.published_device
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    pub(crate) fn incarnation(&self) -> Option<String> {
        self.kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|identity| identity.incarnation.clone())
    }
    pub(crate) fn idle_incarnation(&self) -> Option<String> {
        let worker = match self.worker.try_lock() {
            Ok(worker) => worker,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        worker
            .as_ref()
            .filter(|current| !current.retiring.load(Ordering::Acquire))
            .map(|current| current.incarnation.clone())
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn try_incarnation(&self) -> Option<String> {
        let identity = match self.kill.try_lock() {
            Ok(identity) => identity,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        identity
            .as_ref()
            .map(|identity| identity.incarnation.clone())
    }
    pub(crate) fn retire_if(
        &self,
        expected_incarnation: Option<&str>,
        eligible: impl FnOnce() -> bool,
    ) -> Result<bool> {
        // Holding the worker guard across the predicate and retirement prevents
        // delayed cleanup from crossing into a later worker incarnation.
        let mut worker = match self.worker.try_lock() {
            Ok(worker) => worker,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
        };
        let Some(current) = worker.as_ref() else {
            return Ok(false);
        };
        if expected_incarnation.is_some_and(|expected| current.incarnation != expected)
            || !eligible()
        {
            return Ok(false);
        }
        let mut killer = self
            .kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(identity) = killer.as_ref() {
            if identity.incarnation != current.incarnation {
                return Ok(false);
            }
            current.retiring.store(true, Ordering::Release);
            terminate_child(identity)?;
            *killer = None;
        } else if current.retiring.load(Ordering::Acquire) {
            // An explicit cancellation already signalled this exact child.
            // Finish reaping it while the worker guard still excludes reuse.
        } else {
            return Ok(false);
        }
        self.set_published_device(None);
        if let Some(mut retired) = worker.take() {
            let _ = retired.child.wait();
            retired
                .model_lifecycle
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .transition("Unloaded");
        }
        Ok(true)
    }
    pub(crate) fn terminate_if_incarnation(&self, expected: &str) -> Result<bool> {
        let mut killer = self
            .kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(identity) = killer.as_ref() else {
            return Ok(false);
        };
        if identity.incarnation != expected {
            return Ok(false);
        }
        self.retiring.store(true, Ordering::Release);
        terminate_child(identity)?;
        *killer = None;
        self.set_published_device(None);
        Ok(true)
    }
    pub(crate) fn kill_current(&self) -> Result<()> {
        self.set_published_device(None);
        let mut killer = self
            .kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(identity) = killer.as_ref() {
            self.retiring.store(true, Ordering::Release);
            identity.terminate("speech worker")?;
        }
        *killer = None;
        Ok(())
    }
    pub(crate) fn shutdown(&self) -> Result<()> {
        self.clear_idle_workers();
        self.kill_current()?;
        if let Some(mut worker) = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            terminate_and_reap_child(&mut worker.child);
            worker
                .model_lifecycle
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .transition("Unloaded");
        }
        Ok(())
    }
    pub(crate) fn reap_retiring(&self) -> bool {
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if worker
            .as_ref()
            .is_some_and(|current| current.retiring.load(Ordering::Acquire))
        {
            discard_worker(&mut worker);
            self.set_published_device(None);
            true
        } else {
            false
        }
    }

    pub(crate) fn cancel_job(
        &self,
        job_id: Option<&str>,
        generation: u64,
        force_terminate: bool,
    ) -> Result<bool> {
        let mut worker = match self.worker.try_lock() {
            Ok(worker) => worker,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                if !force_terminate {
                    let Some(job_id) = job_id else {
                        return Ok(false);
                    };
                    let mut cancel = self
                        .cancel_writer
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(cancel) = cancel.as_mut() {
                        let current_incarnation = self
                            .kill
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .as_ref()
                            .map(|identity| identity.incarnation.clone());
                        if current_incarnation.as_deref() != Some(cancel.incarnation.as_str()) {
                            return Ok(false);
                        }
                        let _gate = cancel
                            .write_gate
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        write_json_frame(
                            &mut cancel.stdin,
                            &WorkerRequest::Cancel {
                                job_id: job_id.to_owned(),
                                generation,
                            },
                        )?;
                        return Ok(false);
                    }
                    return Ok(false);
                }
                self.kill_current()?;
                return Ok(true);
            }
        };
        if worker
            .as_ref()
            .is_some_and(|current| current.retiring.load(Ordering::Acquire))
        {
            discard_worker(&mut worker);
            self.set_published_device(None);
            return Ok(true);
        }
        if !worker_alive(&mut worker) {
            self.set_published_device(None);
        }
        Ok(false)
    }

    pub(crate) fn install_cancel_writer(&self, worker: &WorkerHandle) -> Result<()> {
        *self
            .cancel_writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CancelWriter {
            incarnation: worker.incarnation.clone(),
            stdin: worker
                .cancel_stdin
                .try_clone()
                .context("duplicating worker cancellation pipe")?,
            write_gate: Arc::clone(&worker.stdin_write_gate),
        });
        Ok(())
    }
    // Caller holds the intent gate: a stale guess cannot claim a later job.
    pub(crate) fn resolve_speculation(&self, generation: u64, config: &AppConfig) -> Result<()> {
        let mut marker = self
            .speculation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if marker
            .as_ref()
            .is_some_and(|(owner, _, _)| *owner == generation)
        {
            let terminate =
                speculation_mismatch(marker.as_ref().unwrap(), generation, &fingerprint(config));
            let (_, incarnation, _) = marker.take().unwrap();
            if terminate {
                self.terminate_if_incarnation(&incarnation)?;
            }
        }
        Ok(())
    }
    pub(crate) fn prepare(&self, config: &AppConfig) -> Result<()> {
        self.prepare_with_cancel(config, None, None, || true)
    }
    pub(crate) fn prepare_with_cancel(
        &self,
        config: &AppConfig,
        cancel_gate: Option<&Mutex<()>>,
        speculative_generation: Option<u64>,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        let mut guard = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let intent = cancel_gate.map(|gate| {
            gate.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        if !current() {
            bail!("speech preparation was canceled");
        }
        if guard
            .as_ref()
            .is_some_and(|w| w.retiring.load(Ordering::Acquire))
        {
            discard_worker(&mut guard)
        }
        self.select_worker(&mut guard, config)?;
        let cold = !worker_alive(&mut guard);
        if cold {
            self.spawn_into(&mut guard, config)?
        }
        if matches!(
            config.speech.provider,
            SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
        ) {
            if cold {
                self.mark_model_loading();
            } else {
                self.set_model_status("Loaded");
            }
        } else {
            self.set_model_status("Remote service");
        }
        let worker = guard.as_mut().unwrap();
        if let Some(generation) = speculative_generation {
            *self
                .speculation
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
                generation,
                worker.incarnation.clone(),
                worker.fingerprint.clone(),
            ));
        }
        worker.write_request(&WorkerRequest::Prepare {
            device: worker.device.clone(),
            voice: config.speech.voice.clone(),
        })?;
        drop(intent);
        let prepared = loop {
            match read_worker_frame::<WorkerEvent>(&mut worker.stdout) {
                Ok(WorkerFrame::Control(WorkerEvent::Ready { device, .. })) => break Ok(device),
                Ok(WorkerFrame::Control(WorkerEvent::Error { message, .. })) => {
                    break Err(anyhow::anyhow!("speech preparation failed: {message}"));
                }
                Ok(WorkerFrame::Pcm { .. }) => {
                    break Err(anyhow::anyhow!("unexpected PCM during model preparation"));
                }
                Ok(_) => {}
                Err(error) => break Err(error),
            }
        };
        match prepared {
            Ok(device) => {
                guard.as_mut().unwrap().mark_loaded();
                self.set_published_device(Some(device.clone()));
                self.set_model_status(
                    if matches!(
                        config.speech.provider,
                        SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
                    ) {
                        "Loaded"
                    } else {
                        "Remote service"
                    },
                );
                write_device_report(&device, device.contains("CUDA verified"));
                Ok(())
            }
            Err(error) => {
                // A worker may have emitted an error while its process is still alive.
                // Keep the lifecycle state until that exact child is actually reaped.
                Err(error)
            }
        }
    }
    /// The sound of one planned part of a text.
    pub(crate) fn collect(
        self: &Arc<Self>,
        config: &AppConfig,
        text: &str,
        options: SynthesisOptions<'_>,
    ) -> Result<(Vec<i16>, u32)> {
        let SynthesisOptions {
            priority,
            starts_in_code,
            voice,
            speed,
            request_id,
            lifetime,
            current,
        } = options;
        let _priority = priority.then(|| {
            self.desktop_priority_waiters.fetch_add(1, Ordering::AcqRel);
            DesktopTtsPriority(&self.desktop_priority_waiters)
        });
        // The caller has planned the text; planning a part again would lose where its code begins.
        let units = [SpeechUnit {
            sentence_index: 0,
            unit_index: 0,
            text: text.to_owned(),
            starts_in_code,
        }];
        let mut result = Vec::new();
        let mut rate = 24_000u32;
        let generation = 1;
        let job = request_id
            .map(str::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        for unit in units {
            anyhow::ensure!(current(), "server job was cancelled");
            if let Some(lifetime) = lifetime {
                lifetime.check()?;
            }
            // API synthesis yields at each unit boundary. Desktop playback
            // gets a bounded first window to take the shared worker.
            let priority_deadline = Instant::now() + Duration::from_millis(350);
            while !priority
                && self.desktop_priority_waiters.load(Ordering::Acquire) > 0
                && Instant::now() < priority_deadline
                && current()
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut guard = loop {
                if let Some(lifetime) = lifetime {
                    lifetime.check()?;
                }
                match self.worker.try_lock() {
                    Ok(guard) => break guard,
                    Err(std::sync::TryLockError::Poisoned(error)) => break error.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            };
            if guard
                .as_ref()
                .is_some_and(|w| w.retiring.load(Ordering::Acquire))
            {
                discard_worker(&mut guard)
            }
            self.select_worker(&mut guard, config)?;
            let cold_start = !worker_alive(&mut guard);
            if let Some(lifetime) = lifetime {
                if matches!(
                    lifetime.stage(),
                    reader_core::request_budget::RequestStage::Connecting
                        | reader_core::request_budget::RequestStage::Queued
                ) {
                    lifetime.set_stage(if cold_start {
                        reader_core::request_budget::RequestStage::LoadingModel
                    } else {
                        reader_core::request_budget::RequestStage::Inference
                    });
                }
            }
            if !worker_alive(&mut guard) {
                self.spawn_into(&mut guard, config)?;
            }
            anyhow::ensure!(current(), "server job was cancelled");
            let worker = guard.as_mut().unwrap();
            let _active_request = request_id.map(|id| self.own_request(id, &worker.incarnation));
            if let (Some(request_id), Some(lifetime)) = (request_id, lifetime) {
                self.start_request_watcher(request_id, lifetime, &worker.incarnation);
            }
            if let Some(lifetime) = lifetime {
                lifetime.check()?;
            }
            worker.write_request(&WorkerRequest::Synthesize {
                job_id: job.clone(),
                generation,
                sentence: unit.sentence_index as u32,
                unit: unit.unit_index as u32,
                text: reader_core::launch::prepare_speech_text(
                    config,
                    &unit.text,
                    unit.starts_in_code,
                ),
                voice: voice.into(),
                steps: config.speech.selection.single.steps,
                language: config.speech.language.clone(),
                speed,
                device: worker.device.clone(),
            })?;
            let mut offset = 0u64;
            let mut saw_final = false;
            loop {
                let frame = read_worker_frame::<WorkerEvent>(&mut worker.stdout)?;
                match frame {
                    WorkerFrame::Pcm { header, samples } => {
                        anyhow::ensure!(
                            header.job_id == job
                                && header.generation == generation
                                && header.sentence == unit.sentence_index as u32
                                && header.unit == unit.unit_index as u32
                                && header.sample_offset == offset
                                && header.sample_count as usize == samples.len()
                                && !saw_final,
                            "speech worker returned an unexpected PCM timeline"
                        );
                        rate = header.sample_rate;
                        offset += samples.len() as u64;
                        saw_final = header.final_chunk;
                        result.extend(samples);
                        anyhow::ensure!(
                            result.len() <= rate as usize * 300,
                            "server audio exceeds the five-minute output cap"
                        );
                    }
                    WorkerFrame::Control(WorkerEvent::Ready { device, .. }) => {
                        worker.mark_loaded();
                        if let Some(lifetime) = lifetime.filter(|lifetime| {
                            lifetime.stage()
                                == reader_core::request_budget::RequestStage::LoadingModel
                        }) {
                            lifetime
                                .set_stage(reader_core::request_budget::RequestStage::Inference);
                        }
                        self.set_published_device(Some(device.clone()));
                        write_device_report(&device, device.contains("CUDA verified"))
                    }
                    WorkerFrame::Control(WorkerEvent::Finished {
                        job_id,
                        generation: g,
                    }) if job_id == job && g == generation => {
                        worker.last_used = Instant::now();
                        anyhow::ensure!(
                            saw_final,
                            "speech worker finished without a final PCM packet"
                        );
                        break;
                    }
                    WorkerFrame::Control(WorkerEvent::Error {
                        job_id: Some(job_id),
                        generation: Some(g),
                        message,
                        ..
                    }) if job_id == job && g == generation => {
                        bail!("speech worker failed: {message}")
                    }
                    _ => {}
                }
                if let Some(lifetime) = lifetime {
                    lifetime.check()?;
                }
            }
        }
        Ok((result, rate))
    }
    pub(crate) fn synthesize(
        &self,
        app: &App,
        config: &AppConfig,
        session: &Session,
        unit: &SpeechUnit,
        mut made: impl FnMut(&[i16], u32),
    ) -> Result<()> {
        if !app.inner.generation.accepts(session.generation) {
            return Ok(());
        }
        let mut guard = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .as_ref()
            .is_some_and(|w| w.retiring.load(Ordering::Acquire))
        {
            discard_worker(&mut guard)
        }
        let sentence = unit.sentence_index as u32;
        let unit_id = unit.unit_index as u32;
        let intent = app
            .inner
            .intent_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !app.inner.generation.accepts(session.generation) {
            return Ok(());
        }
        self.select_worker(&mut guard, config)?;
        let cold = !worker_alive(&mut guard);
        if cold {
            self.spawn_into(&mut guard, config)?;
        }
        if !app.inner.generation.accepts(session.generation) {
            return Ok(());
        }
        if matches!(
            config.speech.provider,
            SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
        ) {
            if cold {
                self.mark_model_loading();
                let mut activity = app.inner.activity.lock().unwrap();
                if activity.generation == session.generation {
                    activity.state = "loading";
                    activity.set(session.generation, "loading_voice");
                }
            } else {
                self.set_model_status("Loaded");
                let mut activity = app.inner.activity.lock().unwrap();
                if activity.generation == session.generation {
                    activity.state = "ready";
                }
            }
        } else {
            self.set_model_status("Remote service");
        }
        {
            let worker = guard.as_mut().unwrap();
            let prepared_text =
                reader_core::launch::prepare_speech_text(config, &unit.text, unit.starts_in_code);
            worker.write_request(&WorkerRequest::Synthesize {
                job_id: session.job_id.clone(),
                generation: session.generation,
                sentence,
                unit: unit_id,
                text: prepared_text.clone(),
                voice: config.speech.voice.clone(),
                steps: config.speech.selection.single.steps,
                language: config.speech.language.clone(),
                speed: config.speech.speed,
                device: worker.device.clone(),
            })?;
            app.inner
                .activity
                .lock()
                .unwrap()
                .set_prepared_text(session.generation, prepared_text);
        }
        drop(intent);
        let mut sample_offset = 0u64;
        let mut saw_final = false;
        // The rest of the answer is still read, or the next text would get it.
        let mut unplayed = None;
        loop {
            let frame = {
                let worker = guard.as_mut().unwrap();
                read_worker_frame::<WorkerEvent>(&mut worker.stdout)
            };
            let frame = match frame {
                Ok(frame) => frame,
                Err(_error) if !app.inner.generation.accepts(session.generation) => {
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            match frame {
                WorkerFrame::Pcm { header, samples } => {
                    if !app.inner.generation.accepts(session.generation) {
                        continue;
                    }
                    anyhow::ensure!(
                        header.job_id == session.job_id
                            && header.generation == session.generation
                            && header.sentence == sentence
                            && header.unit == unit_id
                            && header.sample_offset == sample_offset
                            && header.sample_count as usize == samples.len()
                            && !saw_final,
                        "speech worker returned an unexpected PCM timeline"
                    );
                    sample_offset += samples.len() as u64;
                    saw_final = header.final_chunk;
                    made(&samples, header.sample_rate);
                    if unplayed.is_none() {
                        let rate = header.sample_rate;
                        unplayed = app
                            .play_samples(config, session, unit, &samples, rate)
                            .err();
                    }
                }
                WorkerFrame::Control(WorkerEvent::Ready { device, engine, .. }) => {
                    guard.as_mut().unwrap().mark_loaded();
                    {
                        let mut activity = app.inner.activity.lock().unwrap();
                        if activity.generation == session.generation {
                            activity.state = "ready";
                            if activity.phase == "loading_voice" {
                                activity.set(session.generation, "synthesizing");
                            }
                        }
                    }
                    app.inner.tts.set_published_device(Some(device.clone()));
                    if matches!(
                        config.speech.provider,
                        SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
                    ) {
                        app.inner.tts.set_model_status("Loaded");
                    } else {
                        app.inner.tts.set_model_status("Remote service");
                    }
                    let proven = device.contains("CUDA verified");
                    write_device_report(&device, proven);
                    tracing::info!(%engine,%device,"speech worker route is ready");
                }
                WorkerFrame::Control(WorkerEvent::Finished { job_id, generation })
                    if job_id == session.job_id && generation == session.generation =>
                {
                    if let Some(worker) = guard.as_mut() {
                        worker.last_used = Instant::now();
                    }
                    if !app.inner.generation.accepts(session.generation) {
                        return Ok(());
                    }
                    anyhow::ensure!(
                        saw_final,
                        "speech worker finished without a final PCM packet"
                    );
                    return unplayed.map_or(Ok(()), Err);
                }
                WorkerFrame::Control(WorkerEvent::Cancelled { job_id, generation })
                    if job_id == session.job_id && generation == session.generation =>
                {
                    return Ok(());
                }
                WorkerFrame::Control(WorkerEvent::Error {
                    job_id: Some(job_id),
                    generation: Some(generation),
                    message,
                    ..
                }) if job_id == session.job_id && generation == session.generation => {
                    bail!("speech worker failed: {message}")
                }
                _ => {}
            }
        }
    }
    pub(crate) fn spawn_into(
        &self,
        slot: &mut Option<WorkerHandle>,
        config: &AppConfig,
    ) -> Result<()> {
        let (mut worker, kill) = spawn_tts(
            config,
            Arc::clone(&self.retiring),
            Arc::clone(&self.model_lifecycle),
            self.events.clone(),
        )?;
        self.retiring.store(false, Ordering::Release);
        if let Err(error) = self.install_cancel_writer(&worker) {
            terminate_and_reap_child(&mut worker.child);
            return Err(error);
        }
        *self
            .kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(kill);
        *slot = Some(worker);
        Ok(())
    }
}

impl Drop for WorkerSupervisor {
    fn drop(&mut self) {
        self.clear_idle_workers();
        let (lock, changed, closed) = &*self.idle_workers;
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        closed.store(true, Ordering::Release);
        changed.notify_one();
    }
}

pub(crate) fn terminate_child(identity: &ChildKill) -> Result<()> {
    identity.terminate("speech worker")
}

pub(crate) fn paused_release_is_current(inner: &AppInner, generation: u64, lease: u64) -> bool {
    inner.pause_lease_epoch.load(Ordering::Acquire) == lease
        && inner.generation.accepts(generation)
        && inner.paused_restart_generation.load(Ordering::Acquire) == generation
        && audio_is_paused(&inner.audio)
        && inner
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|session| session.generation == generation)
}

pub(crate) fn release_paused_worker(
    inner: Arc<AppInner>,
    incarnation: String,
    generation: u64,
    lease: u64,
) {
    for _ in 0..40 {
        match inner.tts.retire_if(Some(&incarnation), || {
            paused_release_is_current(&inner, generation, lease)
        }) {
            Ok(true) => {
                write_device_report("Stopped · long pause released the voice worker", false);
                App {
                    inner: Arc::clone(&inner),
                }
                .show_hud();
                return;
            }
            Ok(false) if paused_release_is_current(&inner, generation, lease) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(%error,"long-pause worker cleanup failed");
                return;
            }
        }
    }
    // Generation/lease invalidation uses this same short gate. Holding it
    // closes the check-to-kill race without waiting on the worker mutex.
    let lifecycle = inner
        .pause_lifecycle_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !paused_release_is_current(&inner, generation, lease) {
        return;
    }
    let termination = inner.tts.terminate_if_incarnation(&incarnation);
    drop(lifecycle);
    match termination {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            tracing::warn!(%error,"could not terminate a stalled paused voice worker");
            return;
        }
    }
    for _ in 0..80 {
        match inner.tts.retire_if(Some(&incarnation), || {
            paused_release_is_current(&inner, generation, lease)
        }) {
            Ok(true) => {
                write_device_report("Stopped · long pause released the voice worker", false);
                App {
                    inner: Arc::clone(&inner),
                }
                .show_hud();
                return;
            }
            Ok(false) if paused_release_is_current(&inner, generation, lease) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(%error,"long-pause worker reap failed");
                return;
            }
        }
    }
    tracing::warn!("paused speech worker did not release after targeted termination");
}

pub(crate) fn spawn_tts(
    config: &AppConfig,
    retiring: Arc<AtomicBool>,
    model_lifecycle: Arc<RwLock<ModelLifecycle>>,
    events: model_events::ModelEvents,
) -> Result<(WorkerHandle, ChildKill)> {
    let executable = sibling("smalltalkai-tts")?;
    let mut command = Command::new(executable);
    command.args(reader_core::launch::speech_args(config));
    if config.speech.selection.single.runtime.as_deref() == Some("sherpa-webgpu") {
        configure_webgpu_worker(&mut command, &config.speech.selection.single);
    }
    if let reader_core::SpeechProvider::OpenAiCompatible { instructions, .. } =
        &config.speech.provider
    {
        command.env(reader_core::provider_prompts::SPEECH_ENV, instructions);
        command.env(
            "SMALLTALKAI_SPEECH_API_KEY",
            if let Some(slot) = &config.speech.key_slot {
                reader_core::secrets::connection_key(slot)?
            } else if config.speech.use_feature_key {
                reader_core::secrets::speech_key()?
            } else {
                None
            }
            .unwrap_or_default(),
        );
    }
    reader_core::native_paths::configure_worker_libraries(
        &mut command,
        &config.speech.runtime_dir,
    )?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = command.spawn().context("starting native speech worker")?;
    let incarnation = WorkerIncarnation::fresh().0.to_string();
    let (stdin, cancel_stdin, stdout, kill) =
        start_tts_transport(&mut child, &incarnation, Duration::from_secs(5))?;
    let worker = WorkerHandle {
        child,
        stdin,
        cancel_stdin,
        stdin_write_gate: Arc::new(Mutex::new(())),
        stdout,
        fingerprint: fingerprint(config),
        keep_warm_seconds: config.playback.keep_warm_seconds,
        last_used: Instant::now(),
        device: config.speech.device.as_str().into(),
        incarnation: incarnation.clone(),
        retiring,
        model_lifecycle,
        events,
        model_id: model_events::identity(&config.speech.model_dir),
        runtime_id: model_events::identity(&config.speech.runtime_dir),
        language: config.speech.language.clone(),
        native: matches!(
            config.speech.provider,
            SpeechProvider::LocalKokoro | SpeechProvider::LocalSupertonic
        ),
        loading: false,
        loaded: false,
    };
    Ok((worker, kill))
}

pub(crate) fn start_tts_transport(
    child: &mut Child,
    incarnation: &str,
    timeout: Duration,
) -> Result<(ChildStdin, File, BufReader<ChildStdout>, ChildKill)> {
    let started = open_tts_transport(child, incarnation, timeout);
    if started.is_err() {
        terminate_and_reap_child(child);
    }
    started
}

pub(crate) fn open_tts_transport(
    child: &mut Child,
    incarnation: &str,
    timeout: Duration,
) -> Result<(ChildStdin, File, BufReader<ChildStdout>, ChildKill)> {
    let mut stdin = child.stdin.take().context("speech worker stdin missing")?;
    let cancel_stdin = duplicate_child_stdin(&stdin)?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .context("speech worker stdout missing")?,
    );
    let kill = ChildKill::new(child, incarnation.to_owned())?;
    // Hello confirms protocol compatibility before the worker allocates a model.
    write_json_frame(
        &mut stdin,
        &WorkerRequest::Hello {
            protocol: 1,
            incarnation: incarnation.to_owned(),
        },
    )?;
    let expected_incarnation = incarnation.to_owned();
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("speech-worker-hello".into())
        .spawn(move || {
            let response = match read_worker_frame::<WorkerEvent>(&mut stdout) {
                Ok(WorkerFrame::Control(WorkerEvent::Ready { incarnation, .. }))
                    if incarnation == expected_incarnation =>
                {
                    Ok(stdout)
                }
                Ok(_) => Err(anyhow::anyhow!("speech worker handshake failed")),
                Err(error) => Err(error.context("reading speech worker Hello response")),
            };
            let _ = send.send(response);
        })?;
    let stdout = receive
        .recv_timeout(timeout)
        .context("waiting for the speech worker Hello response")??;
    Ok((stdin, cancel_stdin, stdout, kill))
}

pub(crate) fn terminate_and_reap_child(child: &mut Child) -> bool {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return true;
    }
    if child.kill().is_ok() {
        return child.wait().is_ok();
    }
    // A child can exit between try_wait and kill.
    matches!(child.try_wait(), Ok(Some(_)))
}

pub(crate) fn discard_worker(worker: &mut Option<WorkerHandle>) {
    if let Some(mut process) = worker.take() {
        terminate_and_reap_child(&mut process.child);
        process
            .model_lifecycle
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .transition("Unloaded");
    }
}

pub(crate) fn worker_alive(worker: &mut Option<WorkerHandle>) -> bool {
    let Some(process) = worker.as_mut() else {
        return false;
    };
    match process.child.try_wait() {
        Ok(None) => true,
        _ => {
            if let Some(process) = worker.take() {
                process
                    .model_lifecycle
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .transition("Unloaded");
            }
            false
        }
    }
}

#[cfg(target_os = "linux")]
impl ChildKill {
    pub(crate) fn new(child: &Child, incarnation: String) -> Result<Self> {
        let pid = child.id();
        use std::os::fd::FromRawFd;
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) } as i32;
        if fd < 0 {
            bail!("pidfd_open failed; safe speech-worker cancellation is unavailable")
        };
        Ok(Self {
            incarnation,
            pidfd: unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) },
        })
    }
    pub(crate) fn terminate(&self, label: &str) -> Result<()> {
        unsafe {
            let result = libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.pidfd.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
            if result < 0 && *libc::__errno_location() != libc::ESRCH {
                bail!("could not terminate {label} through pidfd")
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
impl ChildKill {
    pub(crate) fn new(child: &Child, incarnation: String) -> Result<Self> {
        use std::os::windows::io::AsHandle;
        let process = child
            .as_handle()
            .try_clone_to_owned()
            .context("retaining a stable Windows worker process handle")?;
        Ok(Self {
            incarnation,
            process,
        })
    }
    pub(crate) fn terminate(&self, label: &str) -> Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{TerminateProcess, WaitForSingleObject};
        let handle = self.process.as_raw_handle();
        // A worker can exit normally just before it receives a stop request.
        if unsafe { TerminateProcess(handle, 1) == 0 && WaitForSingleObject(handle, 0) != 0 } {
            bail!("could not terminate {label} process");
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl ChildKill {
    pub(crate) fn new(_child: &Child, incarnation: String) -> Result<Self> {
        Ok(Self { incarnation })
    }
    pub(crate) fn terminate(&self, label: &str) -> Result<()> {
        let _ = (self, label);
        bail!("safe process termination is unsupported on this OS")
    }
}

#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;

pub(crate) fn sibling(name: &str) -> Result<PathBuf> {
    let current = std::env::current_exe().context("locating controller executable")?;
    let parent = current
        .parent()
        .context("controller executable has no parent")?;
    #[cfg(test)]
    let parent = if parent.file_name().is_some_and(|name| name == "deps") {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };
    Ok(parent.join(format!("{name}{}", if cfg!(windows) { ".exe" } else { "" })))
}

pub(crate) fn configure_webgpu_worker(
    command: &mut Command,
    binding: &reader_core::routing::Binding,
) {
    command.arg("--webgpu");
    let key = reader_core::routing::WEBGPU_ADAPTER_ENV;
    if let Some(index) = binding.webgpu_adapter_index() {
        command.env(key, index.to_string());
    } else {
        command.env_remove(key);
    }
}

pub(crate) fn fingerprint(config: &AppConfig) -> String {
    let credentials = if matches!(
        config.speech.provider,
        SpeechProvider::OpenAiCompatible { .. }
    ) {
        format!(
            "{:?}|{}",
            config.speech.key_slot,
            reader_core::secrets::credential_revision()
        )
    } else {
        String::new()
    };
    format!(
        "{}|{}|{}|{:?}|{}|{:?}",
        config.speech.model_dir.display(),
        config.speech.runtime_dir.display(),
        config.speech.device.as_str(),
        config.speech.provider,
        credentials,
        config.speech.selection.single.webgpu_adapter_index()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatch_only_targets_the_owning_generation() {
        let marker = (7, "pid-identity".to_owned(), "model-a".to_owned());
        assert!(speculation_mismatch(&marker, 7, "model-b"));
        assert!(!speculation_mismatch(&marker, 7, "model-a"));
        assert!(!speculation_mismatch(&marker, 8, "model-b"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_tts_start_reaps_the_exact_child() {
        for (script, expected) in [
            (
                "exec sleep 10",
                "waiting for the speech worker Hello response",
            ),
            (
                "printf '\\001\\000\\000\\000?'; exec sleep 10",
                "reading speech worker Hello response",
            ),
        ] {
            let mut child = Command::new("sh")
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let pid = child.id();
            let error = start_tts_transport(&mut child, "test", Duration::from_millis(750))
                .err()
                .expect("fixture did not send a valid Hello");
            assert!(error.to_string().contains(expected), "{error:#}");
            assert!(
                !Path::new(&format!("/proc/{pid}")).exists(),
                "speech worker survived startup failure"
            );
        }
    }
}
