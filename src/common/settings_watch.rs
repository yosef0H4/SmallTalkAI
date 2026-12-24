//! Notices when somebody saves the settings file. The thread sleeps in between.
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// Lets an editor that writes in several steps finish first.
const SETTLE: Duration = Duration::from_millis(120);

fn stamp(path: &std::path::Path) -> Option<(SystemTime, u64)> {
    let file = path.metadata().ok()?;
    Some((file.modified().ok()?, file.len()))
}

/// Calls `changed` after each save until it returns false.
pub fn spawn(path: PathBuf, mut changed: impl FnMut() -> bool + Send + 'static) {
    let mut last = stamp(&path);
    let mut wait = waiter(&path);
    let result = std::thread::Builder::new()
        .name("settings-watch".into())
        .stack_size(128 * 1024)
        .spawn(move || loop {
            wait();
            std::thread::sleep(SETTLE);
            let now = stamp(&path);
            if now.is_some() && now != last {
                last = now;
                if !changed() {
                    return;
                }
            }
        });
    if let Err(error) = result {
        tracing::warn!(%error, "settings file is not watched");
    }
}

#[cfg(target_os = "linux")]
fn waiter(path: &std::path::Path) -> impl FnMut() + Send + 'static {
    let mut watch = reader_core::wait::FileWatch::new(&[path]);
    move || while !watch.wait(&[], None) {}
}

#[cfg(windows)]
fn waiter(path: &std::path::Path) -> impl FnMut() + Send + 'static {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{
        FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE,
    };
    use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
    let folder: Vec<u16> = path
        .parent()
        .unwrap_or(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: the folder name is NUL-terminated. The handle lives as long as the process.
    let handle = unsafe {
        FindFirstChangeNotificationW(
            folder.as_ptr(),
            0,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
        )
    } as usize;
    move || {
        // SAFETY: only this closure uses the handle.
        let ready = handle != INVALID_HANDLE_VALUE as usize
            && unsafe {
                WaitForSingleObject(handle as _, INFINITE) == WAIT_OBJECT_0
                    && FindNextChangeNotification(handle as _) != 0
            };
        if !ready {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn waiter(_: &std::path::Path) -> impl FnMut() + Send + 'static {
    || std::thread::sleep(Duration::from_secs(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_are_noticed_and_other_files_are_not() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.json");
        std::fs::write(&path, "{}").unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        spawn(path.clone(), move || sender.send(()).is_ok());
        std::fs::write(folder.path().join("other"), "x").unwrap();
        assert!(receiver.recv_timeout(Duration::from_millis(400)).is_err());
        for text in ["{\"a\":1}", "{\"a\":100}"] {
            let next = folder.path().join("next");
            std::fs::write(&next, text).unwrap();
            crate::config::replace_file_atomic(&next, &path).unwrap();
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
}
