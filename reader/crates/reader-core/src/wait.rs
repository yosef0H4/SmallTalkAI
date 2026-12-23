//! Linux waits that sleep until something happens, so idle processes stay idle.
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::process::Child;
use std::time::Duration;

/// Without kernel support a wait turns into a check at this interval.
const FALLBACK: Duration = Duration::from_secs(1);

/// Waits until one of `fds` can be read or was closed. `None` waits as long as it takes.
/// Returns early on a signal, so callers check their own condition again.
pub fn readable(fds: &[BorrowedFd], timeout: Option<Duration>) -> bool {
    let mut polled = fds
        .iter()
        .map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect::<Vec<_>>();
    let timeout = timeout.map_or(-1, |timeout| {
        // Rounding up keeps the last millisecond from spinning.
        i32::try_from(timeout.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX)
    });
    // SAFETY: `polled` is a valid array of its own length for the whole call.
    unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, timeout) > 0 }
}

/// A descriptor that becomes readable when the child exits. The child still has to be reaped.
pub fn exit_of(child: &Child) -> Option<OwnedFd> {
    // SAFETY: the call takes plain integers and returns a new descriptor that nothing else owns.
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd as i32))
    }
}

/// Waits for the child to exit, at most `timeout`. Ask the child afterwards.
pub fn wait_for_exit(exit: Option<&OwnedFd>, timeout: Duration) {
    use std::os::fd::AsFd;
    match exit {
        Some(exit) => {
            readable(&[exit.as_fd()], Some(timeout));
        }
        None => std::thread::sleep(timeout.min(Duration::from_millis(20))),
    }
}

/// Notices when any of a few files is written, replaced, created or removed.
pub struct FileWatch {
    inotify: Option<std::fs::File>,
    names: Vec<(i32, OsString)>,
}

impl FileWatch {
    /// Files are watched through their folders, because saving replaces them.
    pub fn new(files: &[&Path]) -> Self {
        // SAFETY: the call takes a flag and returns a new descriptor that nothing else owns.
        let inotify = unsafe {
            let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
            (fd >= 0).then(|| std::fs::File::from_raw_fd(fd))
        };
        let mut watch = Self {
            inotify,
            names: Vec::new(),
        };
        for file in files {
            // A linked settings file changes where the link points.
            let target = std::fs::canonicalize(file).ok();
            for path in [Some(file.to_path_buf()), target].into_iter().flatten() {
                if watch.inotify.is_some() && !watch.add(&path) {
                    watch.inotify = None;
                }
            }
        }
        watch
    }

    fn add(&mut self, path: &Path) -> bool {
        let (Some(inotify), Some(name)) = (&self.inotify, path.file_name()) else {
            return false;
        };
        let folder = match path.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        };
        let _ = std::fs::create_dir_all(folder);
        use std::os::unix::ffi::OsStrExt;
        let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        let events = libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_TO
            | libc::IN_MOVED_FROM
            | libc::IN_DELETE
            | libc::IN_ONLYDIR;
        // SAFETY: the descriptor is open and the path is NUL-terminated.
        let id = unsafe { libc::inotify_add_watch(inotify.as_raw_fd(), folder.as_ptr(), events) };
        if id < 0 {
            return false;
        }
        let entry = (id, name.to_os_string());
        if !self.names.contains(&entry) {
            self.names.push(entry);
        }
        true
    }

    /// Readable when `changed` has something to report. `None` means the files need checking
    /// at an interval.
    pub fn descriptor(&self) -> Option<BorrowedFd<'_>> {
        use std::os::fd::AsFd;
        self.inotify.as_ref().map(|inotify| inotify.as_fd())
    }

    /// Whether a watched file may have changed since the last call. Never waits.
    pub fn changed(&mut self) -> bool {
        let Some(mut inotify) = self.inotify.as_ref() else {
            return true;
        };
        let mut found = false;
        let mut buffer = [0_u8; 4096];
        loop {
            let length = match inotify.read(&mut buffer) {
                Ok(0) => return found,
                Ok(length) => length,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return found,
            };
            let mut events = &buffer[..length];
            // Each event is four native integers followed by a padded name.
            while let Some((header, rest)) = events.split_at_checked(16) {
                let field = |at: usize| {
                    u32::from_ne_bytes(header[at..at + 4].try_into().expect("four bytes"))
                };
                let (id, mask, name_length) = (field(0) as i32, field(4), field(12) as usize);
                let Some((name, rest)) = rest.split_at_checked(name_length) else {
                    break;
                };
                events = rest;
                let end = name.iter().position(|byte| *byte == 0);
                let name = &name[..end.unwrap_or(name.len())];
                // The folder itself went away or events were lost: check the slow way from now on.
                let lost = mask & libc::IN_IGNORED != 0;
                if lost {
                    self.inotify = None;
                    return true;
                }
                found |= mask & libc::IN_Q_OVERFLOW != 0
                    || self
                        .names
                        .iter()
                        .any(|(folder, file)| *folder == id && file.as_encoded_bytes() == name);
            }
        }
    }

    /// Waits for a change, for one of `others`, or for `timeout`. Returns whether a watched file
    /// may have changed.
    pub fn wait(&mut self, others: &[BorrowedFd], timeout: Option<Duration>) -> bool {
        let mut fds = others.to_vec();
        let timeout = match self.descriptor() {
            Some(descriptor) => {
                fds.push(descriptor);
                timeout
            }
            None => Some(timeout.map_or(FALLBACK, |timeout| timeout.min(FALLBACK))),
        };
        readable(&fds, timeout);
        self.changed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;
    use std::time::Instant;

    #[test]
    fn replacing_a_watched_file_ends_the_wait_and_other_files_do_not() {
        let folder = tempfile::tempdir().unwrap();
        let settings = folder.path().join("made/settings.json");
        let mut watch = FileWatch::new(&[&settings]);
        assert!(!watch.changed());

        std::fs::write(settings.with_file_name("other"), "x").unwrap();
        assert!(!watch.wait(&[], Some(Duration::from_millis(20))));

        let writer = {
            let settings = settings.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                let temporary = settings.with_file_name("settings.tmp");
                std::fs::write(&temporary, "{}").unwrap();
                std::fs::rename(temporary, settings).unwrap();
            })
        };
        let started = Instant::now();
        while !watch.wait(&[], Some(Duration::from_secs(5))) {}
        assert!(started.elapsed() < Duration::from_secs(4));
        writer.join().unwrap();
        assert!(!watch.changed());
        std::fs::remove_file(&settings).unwrap();
        assert!(watch.changed());
    }

    #[test]
    fn a_linked_file_is_followed_and_a_removed_folder_falls_back_to_checking() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real/settings.json");
        let link = folder.path().join("link/settings.json");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::fs::write(&real, "{}").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut watch = FileWatch::new(&[&link]);
        std::fs::write(&real, "{ }").unwrap();
        assert!(watch.changed());

        std::fs::remove_dir_all(folder.path()).unwrap();
        assert!(watch.changed());
        assert!(watch.descriptor().is_none());
        assert!(watch.wait(&[], Some(Duration::from_millis(5))));
    }

    #[test]
    fn a_child_exit_ends_the_wait() {
        let mut child = std::process::Command::new("sleep")
            .arg("0.05")
            .spawn()
            .unwrap();
        let exit = exit_of(&child).expect("pidfd");
        assert!(!readable(&[exit.as_fd()], Some(Duration::ZERO)));
        let started = Instant::now();
        wait_for_exit(Some(&exit), Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(child.try_wait().unwrap().unwrap().success());
    }
}
