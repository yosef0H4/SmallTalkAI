#[cfg(not(windows))]
use anyhow::Context;
use anyhow::Result;
use std::time::Duration;

/// Returns when this program has ended, however it ended. Sleeps until then.
#[cfg(windows)]
pub fn wait_for_end(pid: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: the handle is checked before it is used, and closed once.
    let outcome = unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        anyhow::ensure!(!process.is_null(), "program {pid} cannot be watched");
        let outcome = WaitForSingleObject(process, INFINITE);
        CloseHandle(process);
        outcome
    };
    anyhow::ensure!(outcome == WAIT_OBJECT_0, "waiting for {pid} failed");
    Ok(())
}
#[cfg(target_os = "linux")]
pub fn wait_for_end(pid: u32) -> Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: the call only takes numbers, and its answer is checked before it is owned.
    let process = unsafe {
        let process = libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0);
        anyhow::ensure!(process >= 0, std::io::Error::last_os_error());
        OwnedFd::from_raw_fd(process as i32)
    };
    let mut ended = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: there is exactly one entry, and it lives until the call returns.
    while unsafe { libc::poll(&mut ended, 1, -1) } < 0 {
        let error = std::io::Error::last_os_error();
        anyhow::ensure!(error.kind() == std::io::ErrorKind::Interrupted, error);
    }
    Ok(())
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn wait_for_end(_pid: u32) -> Result<()> {
    anyhow::bail!("programs cannot be watched here")
}

/// Force-terminates one known child PID and waits for the operating system to
/// report that exact process handle as signaled. This exact child PID fallback is
/// a last-resort path for
/// a disposable inference worker which ignored its framed shutdown request.
#[cfg(windows)]
pub fn force_terminate_pid(pid: u32, wait: Duration) -> Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_TERMINATE,
    };

    const SYNCHRONIZE: u32 = 0x00100000;

    let handle = unsafe { OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid) };
    anyhow::ensure!(
        !handle.is_null(),
        "OpenProcess failed for inference-worker pid {pid}"
    );
    let terminated = unsafe { TerminateProcess(handle, 1) };
    if terminated == 0 {
        unsafe { CloseHandle(handle) };
        anyhow::bail!("TerminateProcess failed for inference-worker pid {pid}");
    }
    let wait_ms = wait.as_millis().min(u32::MAX as u128) as u32;
    let outcome = unsafe { WaitForSingleObject(handle, wait_ms) };
    unsafe { CloseHandle(handle) };
    anyhow::ensure!(
        outcome == WAIT_OBJECT_0,
        "forced inference-worker pid {pid} did not exit within {wait_ms} ms"
    );
    Ok(())
}

#[cfg(not(windows))]
pub fn force_terminate_pid(pid: u32, _wait: Duration) -> Result<()> {
    let status = std::process::Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .status()
        .with_context(|| format!("launching kill for inference-worker pid {pid}"))?;
    anyhow::ensure!(
        status.success(),
        "kill -9 failed for inference-worker pid {pid}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn the_end_of_a_program_is_noticed_and_not_before() {
        let (program, args) = if cfg!(windows) {
            ("cmd", vec!["/c", "pause"])
        } else {
            ("cat", vec![])
        };
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || tell.send(wait_for_end(pid).is_ok()));
        assert!(told.recv_timeout(Duration::from_millis(200)).is_err());
        child.kill().unwrap();
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(true));
        child.wait().unwrap();
    }
}
