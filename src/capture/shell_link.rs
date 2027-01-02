//! Direct window-message link between the AutoHotkey shell and this service.
//!
//! The shell sends each command as WM_COPYDATA and gets the answer, and every service
//! event, the same way. No helper process starts between a hotkey and its effect, and
//! neither side does anything while the app is idle. Both directions carry the
//! service token, so a message from any other program is ignored.
use crate::capture::ipc_server::ControlRequest;
use crate::common::service_command::{render_response, ServiceCommand};
use crate::common::shell_protocol::{ShellCommand, ShellResponse};
use anyhow::{Context, Result};
use clap::Parser;
use crossbeam_channel::{bounded, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{LocalFree, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IsWindow, RegisterClassW,
    SendMessageTimeoutW, HWND_MESSAGE, MSG, SMTO_NORMAL, WM_COPYDATA, WNDCLASSW,
};

/// Marks the messages; also in ahk/lib/IpcClient.ahk.
const TO_SHELL: usize = 0x5354_4B45;
const FROM_SHELL: usize = 0x5354_4B43;
const MAX_MESSAGE: usize = 1024 * 1024;
/// The capture loop holds an event request this long while nothing happens.
const EVENT_WAIT_MS: u64 = 25_000;

struct Link {
    /// The shell's window; an integer because raw handles are not `Send`.
    shell: isize,
    /// Our window, which the shell learns from the first message.
    window: OnceLock<isize>,
    token: String,
    control: Sender<ControlRequest>,
}

static LINK: OnceLock<Arc<Link>> = OnceLock::new();

#[derive(Parser)]
#[command(no_binary_name = true, disable_help_flag = true)]
struct Line {
    #[command(subcommand)]
    command: LinkCommand,
}

#[derive(clap::Subcommand)]
enum LinkCommand {
    #[command(flatten)]
    Service(ServiceCommand),
    ReaderAction {
        action: String,
        #[arg(long, default_value_t = 0)]
        since_ms: u64,
    },
}

/// Opens the link and announces it to the shell. The link lasts as long as the process.
pub fn spawn(shell: isize, token: String, control: Sender<ControlRequest>) -> Result<()> {
    let link = Arc::new(Link {
        shell,
        window: OnceLock::new(),
        token,
        control,
    });
    anyhow::ensure!(
        LINK.set(Arc::clone(&link)).is_ok(),
        "the shell link is already open"
    );
    let (ready_tx, ready_rx) = bounded(1);
    thread::Builder::new()
        .name("shell-link".into())
        .spawn(move || run_window(&ready_tx))?;
    let window = ready_rx.recv().context("shell link stopped")??;
    let _ = link.window.set(window);
    thread::Builder::new()
        .name("shell-events".into())
        .spawn(move || push_events(&link))?;
    Ok(())
}

fn run_window(ready: &Sender<Result<isize>>) {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = windows_sys::w!("SmallTalkAIShellLink");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            0,
            class_name,
            class_name,
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if window.is_null() {
            let _ = ready.send(Err(std::io::Error::last_os_error().into()));
            return;
        }
        let _ = ready.send(Ok(window as isize));
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message != WM_COPYDATA {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    let (Some(link), false) = (LINK.get(), lparam == 0) else {
        return 0;
    };
    let data = unsafe { &*(lparam as *const COPYDATASTRUCT) };
    let length = data.cbData as usize;
    if data.dwData != FROM_SHELL || data.lpData.is_null() || length > MAX_MESSAGE {
        return 0;
    }
    let body = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), length) };
    // The shell waits for this answer, so the work happens on other threads.
    accept(link, body) as LRESULT
}

/// `token \n request id \t arguments`. Request 0 wants no answer.
fn split_request<'a>(body: &'a [u8], token: &str) -> Option<(u64, &'a str)> {
    let body = std::str::from_utf8(body).ok()?.trim_end_matches('\0');
    let (sent_token, request) = body.split_once('\n')?;
    if sent_token != token {
        return None;
    }
    let (id, arguments) = request.split_once('\t')?;
    Some((id.parse().ok()?, arguments))
}

fn accept(link: &Arc<Link>, body: &[u8]) -> bool {
    let Some((id, arguments)) = split_request(body, &link.token) else {
        return false;
    };
    let command = match parse(arguments) {
        Ok(command) => command,
        Err(error) => {
            answer(link, id, move || ShellResponse::error(format!("{error:#}")));
            return true;
        }
    };
    match command {
        LinkCommand::ReaderAction { action, since_ms } => {
            let told = Arc::clone(link);
            answer(link, id, move || {
                crate::reader::shell_action(&action, since_ms).unwrap_or_else(|error| {
                    tracing::warn!(error = %format!("{error:#}"), action, "reading action failed");
                    // The shell tells what it waits for. Nobody waits for request 0.
                    if id == 0 && !matches!(action.as_str(), "stop" | "unload" | "shutdown") {
                        if let Some(text) = crate::reader::untold_reason(&error) {
                            tell(&told, text);
                        }
                    }
                    ShellResponse::error(format!("{error:#}"))
                })
            })
        }
        LinkCommand::Service(command) => {
            let (reply_tx, reply_rx) = bounded(1);
            let (written_tx, written_rx) = bounded(1);
            let request = ControlRequest {
                command: command.into(),
                reply: reply_tx,
                response_written: written_rx,
            };
            // Handed over here, in the order the shell sent them.
            if link.control.send(request).is_err() {
                return false;
            }
            if id == 0 {
                // Shutdown waits until the answer is out; there is none.
                return true;
            }
            let link = Arc::clone(link);
            thread::spawn(move || {
                let response = reply_rx
                    .recv_timeout(Duration::from_secs(30))
                    .unwrap_or_else(|_| ShellResponse::error("capture service did not answer"));
                deliver(&link, &id.to_string(), response);
                let _ = written_tx.send(());
            });
        }
    }
    true
}

/// Shows a failure in the tooltip.
fn tell(link: &Link, text: String) {
    let (reply, _answer) = bounded(1);
    let (_written, response_written) = bounded(1);
    let _ = link.control.send(ControlRequest {
        command: ShellCommand::ShowNotice {
            level: crate::common::shell_protocol::NoticeLevel::Error,
            text,
        },
        reply,
        response_written,
    });
}

fn answer(link: &Arc<Link>, id: u64, work: impl FnOnce() -> ShellResponse + Send + 'static) {
    let link = Arc::clone(link);
    thread::spawn(move || {
        let response = work();
        if id != 0 {
            deliver(&link, &id.to_string(), response);
        }
    });
}

fn parse(arguments: &str) -> Result<LinkCommand> {
    let wide: Vec<u16> = arguments.encode_utf16().chain([0]).collect();
    let mut count = 0;
    let list = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut count) };
    anyhow::ensure!(!list.is_null(), "invalid shell command");
    let words: Vec<String> = (0..count as usize)
        .map(|index| unsafe {
            let word = *list.add(index);
            let length = (0..).take_while(|&at| *word.add(at) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(word, length))
        })
        .collect();
    unsafe { LocalFree(list.cast()) };
    Ok(Line::try_parse_from(words)?.command)
}

/// Hands every service event to the shell the moment it happens.
fn push_events(link: &Link) {
    let mut after_seq = 0;
    // The first answer comes at once and tells the shell that the link is open.
    let mut wait_ms = 0;
    loop {
        let (reply, response) = bounded(1);
        let (_written, response_written) = bounded(1);
        let request = ControlRequest {
            command: ShellCommand::PollEvents { after_seq, wait_ms },
            reply,
            response_written,
        };
        if link.control.send(request).is_err() {
            return;
        }
        let Ok(response) = response.recv() else {
            return;
        };
        let latest = response.events.iter().map(|event| event.seq).max();
        if (latest.is_some() || wait_ms == 0) && !deliver(link, "events", response) {
            tracing::warn!("the desktop shell is gone");
            return;
        }
        after_seq = latest.unwrap_or(after_seq);
        wait_ms = EVENT_WAIT_MS;
    }
}

/// Waits until the shell took the message. False when its window no longer exists.
fn deliver(link: &Link, subject: &str, response: ShellResponse) -> bool {
    let body = format!("{}\n{subject}\n{}", link.token, render_response(response));
    let data = COPYDATASTRUCT {
        dwData: TO_SHELL,
        cbData: body.len() as u32,
        lpData: body.as_ptr() as *mut _,
    };
    let window = link.window.get().copied().unwrap_or_default();
    let mut pause = 1;
    loop {
        let mut accepted = 0;
        let sent = unsafe {
            SendMessageTimeoutW(
                link.shell as HWND,
                WM_COPYDATA,
                window as WPARAM,
                &data as *const _ as LPARAM,
                SMTO_NORMAL,
                2_000,
                &mut accepted,
            )
        };
        if sent != 0 && accepted == 1 {
            return true;
        }
        if unsafe { IsWindow(link.shell as HWND) } == 0 {
            return false;
        }
        // AutoHotkey refuses messages while one of its threads cannot be interrupted.
        thread::sleep(Duration::from_millis(pause));
        pause = (pause * 2).min(20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_need_the_token_and_a_number() {
        assert_eq!(
            split_request(b"secret\n7\tping", "secret"),
            Some((7, "ping"))
        );
        for body in [
            &b"other\n7\tping"[..],
            b"secret",
            b"secret\nping",
            b"secret\nx\tping",
            b"\xff\n7\tping",
        ] {
            assert_eq!(split_request(body, "secret"), None);
        }
    }

    #[test]
    fn shell_lines_parse_like_the_helper_arguments() {
        let Ok(LinkCommand::Service(command)) =
            parse("start-recording --session-id 4 --target-window 655616")
        else {
            panic!("not a service command");
        };
        assert_eq!(
            ShellCommand::from(command),
            ShellCommand::StartRecording {
                session_id: 4,
                target_window: Some(655_616),
                preview_language: None,
            }
        );
        let Ok(LinkCommand::Service(command)) =
            parse("notice --level info --text \"Pasting: مرحبا there\"")
        else {
            panic!("not a service command");
        };
        assert!(matches!(
            ShellCommand::from(command),
            ShellCommand::ShowNotice { text, .. } if text == "Pasting: مرحبا there"
        ));
        assert!(matches!(
            parse("reader-action stop"),
            Ok(LinkCommand::ReaderAction { since_ms: 0, .. })
        ));
        assert!(parse("config-show").is_err());
        assert!(parse("").is_err());
    }
}
