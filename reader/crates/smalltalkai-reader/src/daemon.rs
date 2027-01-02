//! Answers commands from the other programs of the app.
use super::*;

#[cfg(unix)]
pub(crate) fn serve_daemon(app: App, no_desktop: bool) -> Result<()> {
    let _processing = privacy::ProcessingLease::acquire(&data_dir())?;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    app.inner
        .desktop_enabled
        .store(!no_desktop, Ordering::Relaxed);
    let path = reader_core::local_ipc::address(&data_dir());
    std::fs::create_dir_all(data_dir())?;
    std::fs::set_permissions(data_dir(), std::fs::Permissions::from_mode(0o700))?;
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            bail!("SmallTalkAI Reader controller is already running")
        };
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path).context("binding local controller socket")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    eprintln!("SmallTalkAI Reader controller is ready");
    app.inner
        .desktop_enabled
        .store(!no_desktop, Ordering::Relaxed);
    if !no_desktop {
        start_desktop_integrations(app.clone());
    }
    if app.inner.store.load()?.server.enabled {
        if let Err(error) = app.start_server() {
            tracing::error!(%error,"configured headless server could not start");
            app.set_notice("reader.api_failed".into(), TOLD);
            app.show_hud();
        }
    }
    let signal_app = app.clone();
    ctrlc::set_handler(move || request_daemon_shutdown(&signal_app))?;
    let active = Arc::new(AtomicUsize::new(0));
    while !app.inner.shutdown.load(Ordering::Relaxed) {
        let (mut stream, _) = listener.accept()?;
        if active.load(Ordering::Relaxed) >= 16 {
            let _ = write_json_frame(
                &mut stream,
                &LocalReply::error("too many connected clients"),
            );
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let app = app.clone();
        let active = active.clone();
        let wake_path = path.clone();
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(90)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
            let request = read_json_frame::<LocalRequest>(&mut stream);
            let should_shutdown = request
                .as_ref()
                .is_ok_and(|value| matches!(value, LocalRequest::Shutdown));
            let result = request.and_then(|request| app.handle(request));
            let reply = result.unwrap_or_else(|e| LocalReply::error(format!("{e:#}")));
            let _ = write_json_frame(&mut stream, &reply);
            if should_shutdown {
                app.inner.shutdown.store(true, Ordering::Relaxed);
                let _ = UnixStream::connect(wake_path);
            }
            active.fetch_sub(1, Ordering::Relaxed);
        });
    }
    app.handle(LocalRequest::Shutdown)?;
    let _ = std::fs::remove_file(path);
    Ok(())
}

pub(crate) fn request_daemon_shutdown(app: &App) {
    app.inner.shutdown.store(true, Ordering::Release);
    #[cfg(unix)]
    wake_unix_socket();
    #[cfg(windows)]
    wake_pipe();
}

#[cfg(unix)]
pub(crate) fn wake_unix_socket() {
    if let Ok(stream) = reader_core::local_ipc::connect(&data_dir()) {
        drop(stream);
    }
}

#[cfg(windows)]
pub(crate) fn wake_pipe() {
    let _ = reader_core::local_ipc::connect(&data_dir());
}

#[cfg(windows)]
pub(crate) struct PipeRequest<'a> {
    pub(crate) stream: &'a mut File,
    pub(crate) deadline: Instant,
}

#[cfg(windows)]
impl std::io::Read for PipeRequest<'_> {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        if output.is_empty() {
            return Ok(0);
        }
        loop {
            if Instant::now() >= self.deadline {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            let mut available = 0;
            let success = unsafe {
                PeekNamedPipe(
                    self.stream.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            };
            if success == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if available > 0 {
                let count = output.len().min(available as usize);
                return std::io::Read::read(self.stream, &mut output[..count]);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(windows)]
pub(crate) fn serve_daemon(app: App, no_desktop: bool) -> Result<()> {
    let _processing = privacy::ProcessingLease::acquire(&data_dir())?;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::Foundation::{LocalFree, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    app.inner
        .desktop_enabled
        .store(!no_desktop, Ordering::Relaxed);
    if !no_desktop {
        start_desktop_integrations(app.clone());
    }
    if app.inner.store.load()?.server.enabled {
        if let Err(error) = app.start_server() {
            if std::env::var_os("SMALLTALKAI_MANAGED_API").is_some() {
                return Err(error);
            }
            tracing::warn!(%error, "API could not start; reader IPC stays available");
            app.set_notice("reader.api_failed".into(), TOLD);
            app.show_hud();
        }
    }
    let signal_app = app.clone();
    ctrlc::set_handler(move || request_daemon_shutdown(&signal_app))?;
    let active = Arc::new(AtomicUsize::new(0));
    let name = reader_core::local_ipc::wide_address(&data_dir())?;
    struct PipeSecurity(PSECURITY_DESCRIPTOR);
    impl Drop for PipeSecurity {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }
    let sddl: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)"
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error())
            .context("creating private Reader pipe security");
    }
    let security = PipeSecurity(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0,
        bInheritHandle: 0,
    };
    while !app.inner.shutdown.load(Ordering::Relaxed) {
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                16,
                65_536,
                65_536,
                0,
                &attributes,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            bail!("CreateNamedPipeW failed ({})", unsafe {
                windows_sys::Win32::Foundation::GetLastError()
            })
        };
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if connected == 0
            && unsafe { windows_sys::Win32::Foundation::GetLastError() } != ERROR_PIPE_CONNECTED
        {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            continue;
        }
        let mut stream = unsafe { std::fs::File::from_raw_handle(handle as RawHandle) };
        if active.load(Ordering::Relaxed) >= 16 {
            let _ = write_json_frame(
                &mut stream,
                &LocalReply::error("too many connected clients"),
            );
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let app = app.clone();
        let active = active.clone();
        std::thread::spawn(move || {
            let request = read_json_frame::<LocalRequest>(&mut PipeRequest {
                stream: &mut stream,
                deadline: Instant::now() + Duration::from_secs(10),
            });
            let should_shutdown = request
                .as_ref()
                .is_ok_and(|value| matches!(value, LocalRequest::Shutdown));
            let result = request.and_then(|request| app.handle(request));
            let reply = result.unwrap_or_else(|error| LocalReply::error(format!("{error:#}")));
            let _ = write_json_frame(&mut stream, &reply);
            if should_shutdown {
                app.inner.shutdown.store(true, Ordering::Relaxed);
                wake_pipe();
            }
            active.fetch_sub(1, Ordering::Relaxed);
        });
    }
    app.handle(LocalRequest::Shutdown)?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn serve_daemon(_app: App, _no_desktop: bool) -> Result<()> {
    bail!("local controller transport is unsupported on this OS")
}
