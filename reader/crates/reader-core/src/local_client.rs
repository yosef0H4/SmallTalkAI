//! Requests to a running Reader, shared by the desktop service and `smalltalkai-readerctl`.
//!
//! The service sends them itself, so a reading shortcut starts no process while
//! the Reader is already running.

use crate::one_time::ReadOptions;
use crate::text::MAX_TEXT_BYTES;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request<'a> {
    ReadStart {
        id: &'a str,
        source: &'a str,
        #[serde(flatten)]
        options: &'a ReadOptions,
    },
    ReadChunk {
        id: &'a str,
        text: &'a str,
    },
    ReadFinish {
        id: &'a str,
    },
    ReadImage {
        path: &'a str,
    },
    Action {
        action: &'a str,
    },
    Status,
    Shutdown,
}

#[derive(Debug, Deserialize)]
pub struct Reply {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub state: Option<serde_json::Value>,
}

/// Returns `None` when no Reader runs for this profile.
pub fn request(profile: &Path, request: &Request) -> Result<Option<Reply>> {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    let mut stream = match crate::local_ipc::connect(profile) {
        Ok(stream) => stream,
        Err(error) if matches!(error.kind(), ConnectionRefused | NotFound) => return Ok(None),
        Err(error) => return Err(error).context("connecting to the resident controller"),
    };
    #[cfg(unix)]
    stream.set_read_timeout(Some(Duration::from_secs(90)))?;
    crate::wire::write_json_frame(&mut stream, request)?;
    let reply: Reply = crate::wire::read_json_frame(&mut stream)?;
    if !reply.ok {
        bail!("{}", reply.message);
    }
    Ok(Some(reply))
}

/// Sends text for reading. Returns `None` when no Reader runs for this profile.
pub fn read_text(
    profile: &Path,
    source: &str,
    text: &str,
    options: &ReadOptions,
) -> Result<Option<Reply>> {
    if text.len() > MAX_TEXT_BYTES {
        bail!("reading text is limited to 1 MiB")
    }
    let id = uuid::Uuid::new_v4().to_string();
    let start = Request::ReadStart {
        id: &id,
        source,
        options,
    };
    if request(profile, &start)?.is_none() {
        return Ok(None);
    }
    let gone = "the Reader stopped while it was receiving text";
    for text in chunks(text) {
        request(profile, &Request::ReadChunk { id: &id, text })?.context(gone)?;
    }
    request(profile, &Request::ReadFinish { id: &id })?
        .context(gone)
        .map(Some)
}

/// Keeps control messages under 64 KiB and only splits on UTF-8 boundaries.
fn chunks(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut end = (30 * 1024).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let (chunk, rest) = text.split_at(end);
        text = rest;
        Some(chunk)
    })
}

/// The copied text. The user asked to read it, so privacy hints do not apply.
#[cfg(windows)]
pub fn clipboard_text() -> Result<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }
    // Another program can hold the clipboard for a moment right after a copy.
    let mut attempts = 0;
    while unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        attempts += 1;
        anyhow::ensure!(attempts < 50, "could not read Windows clipboard");
        std::thread::sleep(Duration::from_millis(5));
    }
    let _open = Open;
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    let units = if handle.is_null() {
        Vec::new()
    } else {
        let size = unsafe { GlobalSize(handle) };
        anyhow::ensure!(
            size <= MAX_TEXT_BYTES * 2 + 2,
            "reading text is limited to 1 MiB"
        );
        let data = unsafe { GlobalLock(handle) }.cast::<u16>();
        anyhow::ensure!(!data.is_null(), "could not read Windows clipboard");
        let units = unsafe { std::slice::from_raw_parts(data, size / 2) }.to_vec();
        unsafe { GlobalUnlock(handle) };
        units
    };
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    let text = String::from_utf16_lossy(&units[..end]);
    anyhow::ensure!(
        !text.trim().is_empty(),
        "clipboard is empty; copy text first"
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_rebuild_the_text_and_stay_small() {
        let text = "aمرحبا ".repeat(9_000);
        let parts: Vec<&str> = chunks(&text).collect();
        assert!(parts.len() > 1 && parts.iter().all(|part| part.len() <= 30 * 1024));
        assert_eq!(parts.concat(), text);
        assert_eq!(chunks("").count(), 0);
    }

    #[test]
    fn a_missing_reader_is_not_an_error() {
        let profile = tempfile::tempdir().unwrap();
        let action = Request::Action { action: "stop" };
        assert!(request(profile.path(), &action).unwrap().is_none());
        assert!(
            read_text(profile.path(), "command", "hello", &ReadOptions::default())
                .unwrap()
                .is_none()
        );
    }
}
