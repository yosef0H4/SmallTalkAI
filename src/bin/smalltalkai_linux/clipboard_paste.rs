//! Pasting without losing what was on the clipboard.
use super::*;

#[cfg(target_os = "linux")]
pub(crate) fn clipboard_transaction_owner(primary: bool) -> Result<()> {
    if reader_core::clipboard_route::through_x11() {
        return smalltalkai::common::private_clipboard::serve_paste(primary);
    }
    if !primary
        && smalltalkai::common::wayland_clipboard::proxy_stdio(primary, &clipboard_cache_socket())?
    {
        return Ok(());
    }
    smalltalkai::common::wayland_clipboard::serve(primary)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clipboard_transaction_owner(_: bool) -> Result<()> {
    bail!("Wayland clipboard transactions are Linux-only")
}

pub(crate) struct ClipboardTransaction {
    pub(crate) child: Option<std::process::Child>,
    pub(crate) input: std::process::ChildStdin,
    pub(crate) replies: std::sync::mpsc::Receiver<String>,
    pub(crate) stderr: std::sync::mpsc::Receiver<String>,
    pub(crate) finished: bool,
}

impl ClipboardTransaction {
    pub(crate) fn start(text: &str, primary: bool, slow: &impl Fn()) -> Result<Self> {
        let mut command = ProcessCommand::new(std::env::current_exe()?);
        command.arg("clipboard-transaction");
        if primary {
            command.arg("--primary");
        }
        Self::start_process(text, command, slow)
    }

    /// `slow` is told when another program keeps the clipboard waiting.
    pub(crate) fn start_process(
        text: &str,
        mut command: ProcessCommand,
        slow: &impl Fn(),
    ) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().context("clipboard transaction input")?;
        let output = child
            .stdout
            .take()
            .context("clipboard transaction output")?;
        let error_output = child
            .stderr
            .take()
            .context("clipboard transaction error output")?;
        let (sender, replies) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(output)
                .lines()
                .take(3)
                .map_while(Result::ok)
            {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let (stderr_sender, stderr) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Read;
            const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;
            let mut reader = std::io::BufReader::new(error_output);
            let mut captured = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        let remaining = MAX_DIAGNOSTIC_BYTES.saturating_sub(captured.len());
                        captured.extend_from_slice(&chunk[..count.min(remaining)]);
                    }
                }
            }
            let _ = stderr_sender.send(String::from_utf8_lossy(&captured).trim().to_owned());
        });
        let mut transaction = Self {
            child: Some(child),
            input,
            replies,
            stderr,
            finished: false,
        };
        writeln!(transaction.input, "{}", serde_json::to_string(text)?)?;
        #[cfg(target_os = "linux")]
        let startup_limit =
            smalltalkai::common::wayland_clipboard::BACKUP_LIMIT + Duration::from_secs(5);
        #[cfg(not(target_os = "linux"))]
        let startup_limit = Duration::from_secs(50);
        let first = match transaction.replies.recv_timeout(EXPLAIN) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // The program that owns the clipboard takes its time to hand it over.
                slow();
                transaction.replies.recv_timeout(startup_limit)
            }
            first => first,
        };
        let ready = match first {
            Ok(reply) => reply,
            Err(error) => {
                // The output can close just before the process counts as exited.
                #[cfg(target_os = "linux")]
                if let Some(child) = &transaction.child {
                    if let Some(exit) = wait::exit_of(child) {
                        wait::wait_for_exit(Some(&exit), Duration::from_millis(100));
                    }
                }
                let status = transaction
                    .child
                    .as_mut()
                    .and_then(|child| child.try_wait().ok().flatten())
                    .map(|status| status.to_string())
                    .unwrap_or_else(|| "still running".to_owned());
                let stderr = transaction
                    .stderr
                    .recv_timeout(Duration::from_millis(250))
                    .ok()
                    .filter(|stderr| !stderr.is_empty())
                    .map(|stderr| format!("; child stderr: {stderr}"))
                    .unwrap_or_default();
                bail!("clipboard backup unavailable: {error}; child exit status: {status}{stderr}");
            }
        };
        if ready != "ready" {
            bail!("clipboard transaction could not back up the original selection");
        }
        Ok(transaction)
    }
    pub(crate) fn arm(&mut self) -> Result<()> {
        writeln!(self.input, "arm")?;
        if self.replies.recv_timeout(Duration::from_secs(1))? != "armed" {
            bail!("clipboard changed before paste shortcut");
        }
        Ok(())
    }
    pub(crate) fn poll(&mut self) -> Option<String> {
        let result = self.replies.try_recv().ok()?;
        self.finished = true;
        Some(result)
    }
}

impl Drop for ClipboardTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = writeln!(self.input, "abort");
            // The child restores its backup and remains the original owner.
            // Killing it here would discard that clipboard after restoration.
            let _ = self.replies.recv_timeout(Duration::from_secs(2));
        }
        // Reap later too: the restored owner lives until the next copy. A daemon
        // must not accumulate zombies when those short-lived owners exit.
        if let Some(mut child) = self.child.take() {
            let _ = std::thread::Builder::new()
                .name("clipboard-owner-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

/// The user is told why it takes longer than this.
const EXPLAIN: Duration = Duration::from_secs(1);

pub(crate) fn preserving_paste(
    text: &str,
    key: PasteKey,
    is_current: &impl Fn() -> bool,
    session_id: u64,
) -> Result<&'static str> {
    let preparation = Instant::now();
    let slow = || delivery_progress(session_id, DeliveryPhase::ClipboardBusy);
    delivery_progress(session_id, DeliveryPhase::PreparingClipboard);
    eprintln!("[{APP}] paste stage=clipboard-preparation");
    let mut transactions = vec![ClipboardTransaction::start(text, false, &slow)?];
    eprintln!(
        "[{APP}] paste stage=clipboard-ready elapsed_ms={}",
        preparation.elapsed().as_millis()
    );
    if key == PasteKey::ShiftInsert {
        transactions.push(ClipboardTransaction::start(text, true, &slow)?);
    }
    if !is_current() {
        bail!("dictation superseded before paste");
    }
    for transaction in &mut transactions {
        transaction.arm()?;
    }
    delivery_progress(session_id, DeliveryPhase::Pasting);
    eprintln!("[{APP}] paste stage=shortcut-send key={key:?}");
    if !is_current() {
        bail!(
            "paste shortcut unavailable; original clipboard restored and dictation kept for Retry"
        );
    }
    send_paste_key(key, is_current)?;
    for transaction in &mut transactions {
        writeln!(transaction.input, "sent")?;
    }
    delivery_progress(session_id, DeliveryPhase::WaitingForPaste);
    eprintln!("[{APP}] paste stage=waiting-for-read");
    let sent = Instant::now();
    let deadline = sent + Duration::from_secs(10);
    let mut explained = false;
    loop {
        if !explained && sent.elapsed() >= EXPLAIN {
            explained = true;
            delivery_progress(session_id, DeliveryPhase::AppNotReady);
        }
        for transaction in &mut transactions {
            if let Some(reply) = transaction.poll() {
                if reply == "restored" {
                    return Ok("paste read (clipboard restored)");
                }
                if reply == "replaced" {
                    bail!("clipboard replaced during paste; newer copy kept and dictation kept for Retry");
                }
            }
        }
        if !is_current() || Instant::now() >= deadline || transactions.iter().all(|t| t.finished) {
            bail!("paste read was not confirmed; original clipboard restored and dictation kept for Retry");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn private_clipboard_owner(primary: bool) -> Result<()> {
    smalltalkai::common::private_clipboard::serve_x11(primary)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn private_clipboard_owner(_primary: bool) -> Result<()> {
    bail!("X11 clipboard owner is Linux-only")
}

pub(crate) fn acquire_clipboard_lock(is_current: &impl Fn() -> bool) -> Result<fs::File> {
    let path = AppConfig::state_dir().join("clipboard-delivery.lock");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if !is_current() {
            bail!("dictation superseded before clipboard delivery");
        }
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => bail!("clipboard delivery is busy: {error}"),
        }
    }
}

pub(crate) fn clipboard_tools() -> Result<smalltalkai::common::clipboard::ClipboardTools> {
    use smalltalkai::common::clipboard::{ClipboardKind, ClipboardTools};
    #[cfg(target_os = "linux")]
    let wayland = !reader_core::clipboard_route::through_x11();
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    if wayland {
        if let (Some(publisher), Some(reader)) =
            (which_like("wl-copy", ""), which_like("wl-paste", ""))
        {
            return Ok(ClipboardTools {
                kind: ClipboardKind::Wayland,
                publisher,
                reader,
            });
        }
        bail!("Install wl-clipboard to publish and verify the Wayland clipboard");
    }
    for (name, kind) in [
        ("xclip", ClipboardKind::Xclip),
        ("xsel", ClipboardKind::Xsel),
    ] {
        if let Some(path) = which_like(name, "") {
            return Ok(ClipboardTools {
                kind,
                publisher: path.clone(),
                reader: path,
            });
        }
    }
    bail!("Install xclip or xsel to publish and verify the X11 clipboard")
}

pub(crate) fn publish_clipboard(
    text: &str,
    primary: bool,
    is_current: &impl Fn() -> bool,
) -> Result<smalltalkai::common::clipboard::PublishedClipboard> {
    clipboard_tools()?.publish(text, primary, is_current, Duration::from_secs(3))
}
