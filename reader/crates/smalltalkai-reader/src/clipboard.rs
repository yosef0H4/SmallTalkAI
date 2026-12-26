//! What is on the clipboard, and reading it aloud when it changes.
use super::*;

pub(crate) enum ClipboardPayload {
    Text(String),
    Image {
        bytes: Vec<u8>,
        extension: &'static str,
    },
}

pub(crate) struct ClipboardSnapshot {
    pub(crate) fingerprint: u64,
    pub(crate) payload: Option<ClipboardPayload>,
}

pub(crate) const MAX_CLIPBOARD_IMAGE_BYTES: usize = 12 * 1024 * 1024;

/// A Windows bitmap is not compressed: 20 megapixels of 4 bytes, and its header.
#[cfg(windows)]
pub(crate) const MAX_CLIPBOARD_BITMAP_BYTES: usize = 80_000_000 + 4096;

/// Marks a transcript that Paste mode holds on the clipboard for a moment. It is never read aloud.
#[cfg(windows)]
pub(crate) const OWN_PASTE_FORMAT: &str = "SmallTalkAI Paste";

#[cfg(target_os = "linux")]
pub(crate) const OWN_PASTE_FORMAT: &str = "x-smalltalkai-paste";

#[cfg(target_os = "linux")]
pub(crate) const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn unix_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

pub(crate) fn clipboard_fingerprint(kind: &[u8], bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut hasher);
    bytes.hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn empty_clipboard_snapshot() -> ClipboardSnapshot {
    ClipboardSnapshot {
        fingerprint: clipboard_fingerprint(b"empty", b""),
        payload: None,
    }
}

/// A transcript Paste mode holds on the clipboard for a moment.
pub(crate) fn own_paste_snapshot() -> ClipboardSnapshot {
    ClipboardSnapshot {
        fingerprint: clipboard_fingerprint(b"own paste", b""),
        payload: None,
    }
}

pub(crate) fn clipboard_snapshot_from_bytes(
    kind: &'static str,
    bytes: Vec<u8>,
    extension: Option<&'static str>,
) -> ClipboardSnapshot {
    let fingerprint = clipboard_fingerprint(kind.as_bytes(), &bytes);
    let payload = if let Some(extension) = extension {
        (!bytes.is_empty() && bytes.len() <= MAX_CLIPBOARD_IMAGE_BYTES)
            .then_some(ClipboardPayload::Image { bytes, extension })
    } else {
        String::from_utf8(bytes).ok().and_then(|text| {
            (!text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES)
                .then_some(ClipboardPayload::Text(text))
        })
    };
    ClipboardSnapshot {
        fingerprint,
        payload,
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn clipboard_has_format(types: &str, name: &str) -> bool {
    types
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case(name))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn clipboard_kde_hint_is_secret(value: &[u8]) -> bool {
    let value = value.trim_ascii();
    let value = value.strip_suffix(&[0]).unwrap_or(value).trim_ascii();
    value.eq_ignore_ascii_case(b"secret")
}

#[cfg(any(windows, test))]
pub(crate) fn clipboard_dword_disallows(value: &[u8]) -> bool {
    value.len() >= 4 && value[..4] == [0, 0, 0, 0]
}

#[cfg(target_os = "linux")]
pub(crate) fn clipboard_command_bytes(mut command: Command, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read as _;
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().context("starting clipboard reader")?;
    let stdout = child
        .stdout
        .take()
        .context("clipboard reader has no output")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout
            .take(limit.saturating_add(1) as u64)
            .read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + CLIPBOARD_READ_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().context("waiting for clipboard reader")? {
            let bytes = reader
                .join()
                .map_err(|_| anyhow::anyhow!("clipboard reader thread failed"))?;
            anyhow::ensure!(status.success(), "clipboard data is unavailable");
            anyhow::ensure!(
                bytes.len() <= limit,
                "clipboard data exceeds its size limit"
            );
            return Ok(bytes);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            bail!("clipboard read timed out");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn read_clipboard_snapshot(private: bool) -> Result<ClipboardSnapshot> {
    let wayland = !reader_core::clipboard_route::through_x11();
    let types = if wayland {
        let mut command = Command::new("wl-paste");
        command.arg("--list-types");
        clipboard_command_bytes(command, 16 * 1024).unwrap_or_default()
    } else {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard", "-o", "-target", "TARGETS"]);
        clipboard_command_bytes(command, 16 * 1024).unwrap_or_default()
    };
    let listed_types = String::from_utf8_lossy(&types);
    if clipboard_has_format(&listed_types, OWN_PASTE_FORMAT) {
        return Ok(own_paste_snapshot());
    }
    if !private && clipboard_has_format(&listed_types, "x-kde-passwordManagerHint") {
        let hint_type = listed_types
            .lines()
            .map(str::trim)
            .find(|name| name.eq_ignore_ascii_case("x-kde-passwordManagerHint"))
            .unwrap_or("x-kde-passwordManagerHint");
        let mut command = Command::new(if wayland { "wl-paste" } else { "xclip" });
        if wayland {
            command.args(["--no-newline", "--type", hint_type]);
        } else {
            command.args(["-selection", "clipboard", "-o", "-target", hint_type]);
        }
        // If the advertised hint cannot be read, avoid requesting content.
        let hint = clipboard_command_bytes(command, 128)?;
        if clipboard_kde_hint_is_secret(&hint) {
            return Ok(empty_clipboard_snapshot());
        }
    }
    let type_list = String::from_utf8_lossy(&types).to_ascii_lowercase();
    for (mime, extension) in [
        ("image/png", "png"),
        ("image/jpeg", "jpg"),
        ("image/webp", "webp"),
    ] {
        if type_list.contains(mime) {
            let command = if wayland {
                let mut command = Command::new("wl-paste");
                command.args(["--no-newline", "--type", mime]);
                command
            } else {
                let mut command = Command::new("xclip");
                command.args(["-selection", "clipboard", "-o", "-target", mime]);
                command
            };
            let bytes = clipboard_command_bytes(command, MAX_CLIPBOARD_IMAGE_BYTES)?;
            return Ok(clipboard_snapshot_from_bytes(mime, bytes, Some(extension)));
        }
    }
    let text_type = [
        ("text/plain;charset=utf-8", "text/plain;charset=utf-8"),
        ("text/plain", "text/plain"),
        ("UTF8_STRING", "utf8_string"),
        ("STRING", "string"),
    ]
    .into_iter()
    .find(|(_, candidate)| type_list.contains(candidate))
    .map(|(request_name, _)| request_name);
    if let Some(text_type) = text_type {
        let command = if wayland {
            let mut command = Command::new("wl-paste");
            command.args(["--no-newline", "--type", text_type]);
            command
        } else {
            let mut command = Command::new("xclip");
            command.args(["-selection", "clipboard", "-o", "-target", text_type]);
            command
        };
        let bytes = clipboard_command_bytes(command, MAX_TEXT_BYTES)?;
        return Ok(clipboard_snapshot_from_bytes(text_type, bytes, None));
    }
    Ok(empty_clipboard_snapshot())
}

#[cfg(windows)]
pub(crate) fn read_clipboard_snapshot(private: bool) -> Result<ClipboardSnapshot> {
    read_windows_clipboard(None, private)
}

#[cfg(windows)]
pub(crate) fn read_windows_clipboard(
    expected_sequence: Option<u32>,
    private: bool,
) -> Result<ClipboardSnapshot> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
        OpenClipboard, RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_DIB: u32 = 8;
    const CF_DIBV5: u32 = 17;
    const CF_UNICODETEXT: u32 = 13;
    // Every clipboard program looks at a new copy at the same moment.
    let mut attempts = 0;
    while unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        attempts += 1;
        anyhow::ensure!(attempts < 50, "clipboard is busy");
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = (|| {
        anyhow::ensure!(
            expected_sequence
                .is_none_or(|sequence| sequence == unsafe { GetClipboardSequenceNumber() }),
            "clipboard changed before the selection could be read"
        );
        // Check explicit privacy formats before requesting the text or image.
        for (name, presence_only) in [
            (OWN_PASTE_FORMAT, true),
            ("Clipboard Viewer Ignore", true),
            ("ExcludeClipboardContentFromMonitorProcessing", true),
            ("CanIncludeInClipboardHistory", false),
            ("CanUploadToCloudClipboard", false),
        ] {
            if private && name != OWN_PASTE_FORMAT {
                continue;
            }
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let format = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
            if format == 0 || unsafe { IsClipboardFormatAvailable(format) } == 0 {
                continue;
            }
            if name == OWN_PASTE_FORMAT {
                return Ok(own_paste_snapshot());
            }
            if presence_only {
                return Ok(empty_clipboard_snapshot());
            }
            let handle = unsafe { GetClipboardData(format) };
            // Fail closed on malformed or unavailable privacy hints.
            if handle.is_null() || unsafe { GlobalSize(handle) } < 4 {
                return Ok(empty_clipboard_snapshot());
            }
            let ptr = unsafe { GlobalLock(handle) }.cast::<u8>();
            if ptr.is_null() {
                return Ok(empty_clipboard_snapshot());
            }
            let disallows =
                clipboard_dword_disallows(unsafe { std::slice::from_raw_parts(ptr, 4) });
            unsafe { GlobalUnlock(handle) };
            if disallows {
                return Ok(empty_clipboard_snapshot());
            }
        }
        if expected_sequence.is_none()
            && (unsafe { IsClipboardFormatAvailable(CF_DIBV5) } != 0
                || unsafe { IsClipboardFormatAvailable(CF_DIB) } != 0)
        {
            let format = if unsafe { IsClipboardFormatAvailable(CF_DIBV5) } != 0 {
                CF_DIBV5
            } else {
                CF_DIB
            };
            let handle = unsafe { GetClipboardData(format) };
            if handle.is_null() {
                return Ok(empty_clipboard_snapshot());
            }
            let size = unsafe { GlobalSize(handle) };
            anyhow::ensure!(
                size > 0 && size <= MAX_CLIPBOARD_BITMAP_BYTES,
                "clipboard image exceeds its size limit"
            );
            let ptr = unsafe { GlobalLock(handle) }.cast::<u8>();
            anyhow::ensure!(!ptr.is_null(), "clipboard image could not be read");
            let dib = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
            unsafe { GlobalUnlock(handle) };
            anyhow::ensure!(dib.len() >= 40, "clipboard bitmap header is incomplete");
            let header_size = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
            anyhow::ensure!(
                header_size >= 40 && header_size <= dib.len(),
                "clipboard bitmap header is unsupported"
            );
            let width = i32::from_le_bytes(dib[4..8].try_into().unwrap()).unsigned_abs();
            let height = i32::from_le_bytes(dib[8..12].try_into().unwrap()).unsigned_abs();
            anyhow::ensure!(
                width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 20_000_000,
                "clipboard bitmap exceeds the 20 megapixel limit"
            );
            let mut bitmap = Vec::with_capacity(dib.len() + 14);
            bitmap.extend_from_slice(b"BM");
            bitmap.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
            bitmap.extend_from_slice(&[0; 4]);
            bitmap.extend_from_slice(&14u32.to_le_bytes());
            bitmap.extend_from_slice(&dib);
            let decoded = image::load_from_memory_with_format(&bitmap, image::ImageFormat::Bmp)
                .context("clipboard bitmap could not be decoded")?;
            let mut png = std::io::Cursor::new(Vec::new());
            decoded.write_to(&mut png, image::ImageFormat::Png)?;
            let bytes = png.into_inner();
            anyhow::ensure!(
                bytes.len() <= MAX_CLIPBOARD_IMAGE_BYTES,
                "clipboard image is too large"
            );
            return Ok(clipboard_snapshot_from_bytes(
                "image/png",
                bytes,
                Some("png"),
            ));
        }
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0 {
            let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
            if handle.is_null() {
                return Ok(empty_clipboard_snapshot());
            }
            let size = unsafe { GlobalSize(handle) };
            anyhow::ensure!(
                size > 0 && size <= MAX_TEXT_BYTES * 2 + 2,
                "clipboard text is too large"
            );
            let ptr = unsafe { GlobalLock(handle) }.cast::<u16>();
            anyhow::ensure!(!ptr.is_null(), "clipboard text could not be read");
            let units = unsafe { std::slice::from_raw_parts(ptr, size / 2) };
            let end = units
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(units.len());
            let decoded = String::from_utf16(&units[..end]);
            unsafe { GlobalUnlock(handle) };
            let text = decoded.context("clipboard text is invalid UTF-16")?;
            return Ok(clipboard_snapshot_from_bytes(
                "text/plain",
                text.into_bytes(),
                None,
            ));
        }
        Ok(empty_clipboard_snapshot())
    })();
    unsafe { CloseClipboard() };
    result
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn read_clipboard_snapshot(_private: bool) -> Result<ClipboardSnapshot> {
    bail!("clipboard listening is not available on this platform")
}

#[cfg(target_os = "linux")]
pub(crate) fn start_clipboard_listener(app: App, epoch: u64) -> Result<()> {
    if !reader_core::clipboard_route::through_x11() {
        let executable = sibling("smalltalkai-readerctl")?;
        let mut child = Command::new("wl-paste")
            .arg("--watch")
            .arg(executable)
            .arg("clipboard-changed")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("starting Wayland clipboard watcher (install wl-clipboard)")?;
        let identity = match ChildKill::new(&child, Uuid::new_v4().to_string()) {
            Ok(identity) => identity,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let incarnation = identity.incarnation.clone();
        *app.inner
            .clipboard_watch_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(identity);
        std::thread::spawn(move || {
            let status = child.wait();
            let mut watcher = app
                .inner
                .clipboard_watch_kill
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if watcher
                .as_ref()
                .is_some_and(|identity| identity.incarnation == incarnation)
            {
                *watcher = None;
                if app.inner.clipboard_listener_epoch.load(Ordering::Acquire) == epoch
                    && app.inner.clipboard_listening.swap(false, Ordering::AcqRel)
                {
                    app.refresh_tray();
                    app.set_notice(
                        format!(
                            "Clipboard listener stopped{}",
                            status
                                .ok()
                                .filter(|status| !status.success())
                                .map(|_| " after a helper error")
                                .unwrap_or_default()
                        ),
                        Duration::from_secs(4),
                    );
                    app.show_hud();
                }
            }
        });
        return Ok(());
    }
    std::thread::spawn(move || {
        if let Err(error) = x11_clipboard_listener_loop(&app, epoch) {
            if app.inner.clipboard_listener_epoch.load(Ordering::Acquire) == epoch
                && app.inner.clipboard_listening.swap(false, Ordering::AcqRel)
            {
                app.refresh_tray();
                app.set_notice(
                    format!("Clipboard listener stopped: {error}"),
                    Duration::from_secs(4),
                );
                app.show_hud();
            }
        }
    });
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn x11_clipboard_listener_loop(app: &App, epoch: u64) -> Result<()> {
    use std::os::fd::AsFd;
    use x11rb::connection::Connection;
    use x11rb::protocol::xfixes::{self, SelectionEventMask};
    use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};
    let (connection, screen_index) = x11rb::connect(None).context("connecting to X11 clipboard")?;
    xfixes::query_version(&connection, 5, 0)?.reply()?;
    let screen = &connection.setup().roots[screen_index];
    let window = connection.generate_id()?;
    connection.create_window(
        0,
        window,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )?;
    let clipboard = connection.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    xfixes::select_selection_input(
        &connection,
        window,
        clipboard,
        SelectionEventMask::SET_SELECTION_OWNER,
    )?;
    connection.flush()?;
    while app.inner.clipboard_listening.load(Ordering::Acquire)
        && app.inner.clipboard_listener_epoch.load(Ordering::Acquire) == epoch
    {
        if let Some(event) = connection.poll_for_event()? {
            if let x11rb::protocol::Event::XfixesSelectionNotify(event) = event {
                if event.selection == clipboard
                    && event.subtype == x11rb::protocol::xfixes::SelectionEvent::SET_SELECTION_OWNER
                {
                    app.request_clipboard_scan();
                }
            }
        } else {
            // Each copy arrives as an event. The timeout only notices that listening stopped.
            reader_core::wait::readable(
                &[connection.stream().as_fd()],
                Some(Duration::from_secs(1)),
            );
        }
    }
    let _ = connection.destroy_window(window);
    let _ = connection.flush();
    Ok(())
}

/// Windows announces each copy, so nothing runs between two of them.
#[cfg(windows)]
pub(crate) fn start_clipboard_listener(app: App, epoch: u64) -> Result<()> {
    use windows_sys::Win32::System::DataExchange::{
        AddClipboardFormatListener, RemoveClipboardFormatListener,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
        WM_CLIPBOARDUPDATE,
    };
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if window.is_null() || AddClipboardFormatListener(window) == 0 {
            let error = std::io::Error::last_os_error();
            if !window.is_null() {
                DestroyWindow(window);
            }
            let _ = ready_tx.send(Err(error));
            return;
        }
        *app.inner
            .clipboard_listener_thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            windows_sys::Win32::System::Threading::GetCurrentThreadId();
        let _ = ready_tx.send(Ok(()));
        let current = || {
            app.inner.clipboard_listening.load(Ordering::Acquire)
                && app.inner.clipboard_listener_epoch.load(Ordering::Acquire) == epoch
        };
        let mut message: MSG = std::mem::zeroed();
        // Stopping posts WM_QUIT, which ends GetMessageW.
        while current() && GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            if message.message == WM_CLIPBOARDUPDATE && current() {
                app.request_clipboard_scan();
            }
            DispatchMessageW(&message);
        }
        RemoveClipboardFormatListener(window);
        DestroyWindow(window);
    });
    ready_rx
        .recv()
        .context("clipboard listener stopped")?
        .context("listening for copies")
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn start_clipboard_listener(_app: App, _epoch: u64) -> Result<()> {
    bail!("clipboard listening is not available on this platform")
}

pub(crate) fn store_clipboard_image(bytes: &[u8], extension: &str) -> Result<PathBuf> {
    anyhow::ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_CLIPBOARD_IMAGE_BYTES,
        "clipboard image exceeds its size limit"
    );
    let extension = match extension {
        "png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "png",
        "jpg" if bytes.starts_with(&[0xff, 0xd8, 0xff]) => "jpg",
        "webp" if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" => "webp",
        _ => bail!("clipboard image format does not match its data"),
    };
    let directory = data_dir().join("capture");
    std::fs::create_dir_all(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    let path = directory.join(format!("clipboard-{}.{}", Uuid::new_v4(), extension));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(&path)?.write_all(bytes)?;
    Ok(path)
}

impl App {
    pub(crate) fn action_toggle_clipboard_listening(&self) -> Result<String> {
        let enabled = !self.inner.clipboard_listening.load(Ordering::Acquire);
        self.set_clipboard_listening(enabled)?;
        Ok(if enabled {
            "Clipboard listening enabled".into()
        } else {
            "Clipboard listening disabled".into()
        })
    }
    /// Password managers and private browser windows mark their copies the same way.
    pub(crate) fn reads_private_copies(&self) -> bool {
        self.inner
            .store
            .load()
            .is_ok_and(|config| config.privacy.read_private_copies)
    }
    pub(crate) fn set_clipboard_listening(&self, enabled: bool) -> Result<()> {
        let gate = self
            .inner
            .clipboard_change_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let was_enabled = self.inner.clipboard_listening.load(Ordering::Acquire);
        if was_enabled == enabled {
            return Ok(());
        }
        let epoch = self
            .inner
            .clipboard_listener_epoch
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        if enabled {
            *self
                .inner
                .clipboard_baseline
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                read_clipboard_snapshot(self.reads_private_copies())
                    .ok()
                    .map(|snapshot| snapshot.fingerprint);
            self.inner
                .clipboard_listening
                .store(true, Ordering::Release);
            drop(gate);
            if let Err(error) = start_clipboard_listener(self.clone(), epoch) {
                self.inner
                    .clipboard_listening
                    .store(false, Ordering::Release);
                self.inner
                    .clipboard_listener_epoch
                    .fetch_add(1, Ordering::AcqRel);
                self.stop_clipboard_listener();
                return Err(error);
            }
            self.set_notice("Clipboard listening enabled".into(), Duration::from_secs(2));
            self.refresh_tray();
            self.show_hud();
            return Ok(());
        }
        self.inner
            .clipboard_listening
            .store(false, Ordering::Release);
        *self
            .inner
            .clipboard_baseline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let watched_generation = self
            .inner
            .clipboard_read_generation
            .swap(0, Ordering::AcqRel);
        drop(gate);
        self.stop_clipboard_listener();
        if watched_generation != 0 {
            let _ = self.begin_read_intent_if_generation(false, Some(watched_generation));
        }
        self.set_notice(
            "Clipboard listening disabled".into(),
            Duration::from_secs(2),
        );
        self.refresh_tray();
        self.show_hud();
        Ok(())
    }
    pub(crate) fn stop_clipboard_listener(&self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
            let thread = std::mem::take(
                &mut *self
                    .inner
                    .clipboard_listener_thread
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            if thread != 0 {
                unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(identity) = self
            .inner
            .clipboard_watch_kill
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            if let Err(error) = identity.terminate("clipboard watcher") {
                tracing::debug!(%error, "clipboard watcher already exited");
            }
        }
    }
    pub(crate) fn request_clipboard_scan(&self) {
        if !self.inner.clipboard_listening.load(Ordering::Acquire) {
            return;
        }
        self.inner
            .clipboard_change_pending
            .store(true, Ordering::Release);
        if self
            .inner
            .clipboard_change_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let app = self.clone();
        std::thread::spawn(move || loop {
            app.inner
                .clipboard_change_pending
                .store(false, Ordering::Release);
            if app.inner.clipboard_listening.load(Ordering::Acquire) {
                if let Err(error) = app.handle_clipboard_change() {
                    tracing::warn!(%error, "clipboard change could not be read");
                }
            }
            if app
                .inner
                .clipboard_change_pending
                .swap(false, Ordering::AcqRel)
            {
                continue;
            }
            app.inner
                .clipboard_change_running
                .store(false, Ordering::Release);
            if app.inner.clipboard_change_pending.load(Ordering::Acquire)
                && app
                    .inner
                    .clipboard_change_running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                continue;
            }
            break;
        });
    }
    pub(crate) fn rebaseline_clipboard(&self) {
        if !self.inner.clipboard_listening.load(Ordering::Acquire) {
            return;
        }
        let _gate = self
            .inner
            .clipboard_change_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Ok(snapshot) = read_clipboard_snapshot(self.reads_private_copies()) {
            *self
                .inner
                .clipboard_baseline
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot.fingerprint);
        }
    }
    pub(crate) fn clear_clipboard_read_generation(&self, generation: u64) {
        let _ = self.inner.clipboard_read_generation.compare_exchange(
            generation,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    pub(crate) fn handle_clipboard_change(&self) -> Result<()> {
        if !self.inner.clipboard_listening.load(Ordering::Acquire) {
            return Ok(());
        }
        let gate = self
            .inner
            .clipboard_change_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.inner.clipboard_listening.load(Ordering::Acquire) {
            return Ok(());
        }
        let observed_generation = self.inner.generation.current();
        let snapshot = match read_clipboard_snapshot(self.reads_private_copies()) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::debug!(%error, "clipboard change has no supported content");
                return Ok(());
            }
        };
        // The copy that a paste puts back afterwards must still count as already seen.
        if snapshot.fingerprint == own_paste_snapshot().fingerprint {
            return Ok(());
        }
        let previous = self
            .inner
            .clipboard_baseline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(snapshot.fingerprint);
        if previous == Some(snapshot.fingerprint)
            || self.inner.clipboard_suppression.load(Ordering::Acquire) > 0
        {
            return Ok(());
        }
        let Some(payload) = snapshot.payload else {
            return Ok(());
        };
        let generation = match self.begin_read_intent_if_generation(true, Some(observed_generation))
        {
            Ok(generation) => generation,
            Err(_) => return Ok(()),
        };
        self.inner
            .clipboard_read_generation
            .store(generation, Ordering::Release);
        drop(gate);
        let result = match payload {
            ClipboardPayload::Text(text) => {
                self.start_text_at("clipboard".into(), text, generation)
            }
            ClipboardPayload::Image { bytes, extension } => {
                // The voice loads while the picture is recognized.
                let _ = start_region_prewarm(self, generation);
                let image = match store_clipboard_image(&bytes, extension) {
                    Ok(image) => image,
                    Err(error) => {
                        self.report_intent_failure(
                            generation,
                            "Clipboard image failed",
                            &error,
                            false,
                        );
                        self.clear_clipboard_read_generation(generation);
                        return Err(error);
                    }
                };
                let app = self.clone();
                std::thread::spawn(move || {
                    let result = app.read_image_at_source(&image, generation, "clipboard image");
                    let _ = std::fs::remove_file(image);
                    if let Err(error) = result {
                        app.report_intent_failure(
                            generation,
                            "Clipboard image failed",
                            &error,
                            false,
                        );
                        app.clear_clipboard_read_generation(generation);
                    }
                });
                Ok("Clipboard image OCR started".into())
            }
        };
        if let Err(error) = &result {
            self.report_intent_failure(generation, "Clipboard read failed", error, false);
            self.clear_clipboard_read_generation(generation);
        }
        result.map(|_| ())
    }
}
