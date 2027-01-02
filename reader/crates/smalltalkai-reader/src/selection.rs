//! Getting the text that is selected in another program.
use super::*;

#[cfg(target_os = "linux")]
pub(crate) fn selection_helper() -> Result<PathBuf> {
    let installed = std::env::current_exe()?
        .parent()
        .context("executable has no parent")?
        .join("smalltalkai-paste");
    if installed.is_file() {
        return Ok(installed);
    }
    // Isolated development builds; installed packages always use the sibling helper.
    let development =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../resources/bin/smalltalkai-paste");
    anyhow::ensure!(
        development.is_file(),
        "native selection helper is not installed"
    );
    Ok(development)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_selection_linux(
    app: &App,
    generation: u64,
    config: &AppConfig,
) -> Result<String> {
    let app_id = if config.selection_copy_overrides.is_empty() {
        None
    } else {
        active_selection_app(app, generation).ok().flatten()
    };
    if let Ok(helper) = selection_helper() {
        let mut command = Command::new(helper);
        command.arg("--read-selection");
        let output = run_owned_output(
            app,
            generation,
            command,
            "reading selected text directly",
            Duration::from_secs(2),
        )?;
        if output.status.success() {
            let text = String::from_utf8(output.stdout).context("selected text is not UTF-8")?;
            anyhow::ensure!(!text.trim().is_empty(), "there is no selected text");
            return Ok(text);
        }
        anyhow::ensure!(output.status.code() != Some(2), "there is no selected text");
    }
    anyhow::ensure!(
        config.selection_copy.allow_clipboard_copy,
        "selected text is unavailable directly; copy it manually or enable shortcut copy in Settings"
    );
    wait_for_copy_modifiers(app, generation)?;
    let mut watch = selection_watch::SelectionWatch::start()?;
    let before = watch.revision()?;
    let shortcut = config.selection_copy_shortcut(app_id.as_deref());
    let key = match shortcut {
        SelectionCopyShortcut::CtrlInsert => "Ctrl+Insert",
        SelectionCopyShortcut::CtrlC => "Ctrl+C",
        SelectionCopyShortcut::CtrlShiftC => "Ctrl+Shift+C",
    };
    portal_input::run(portal_input::Action::Key { key: key.into() }, &|| {
        app.inner.generation.accepts(generation)
    })?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        anyhow::ensure!(
            app.inner.generation.accepts(generation),
            "selection read was canceled"
        );
        let revision = watch.revision()?;
        if revision != before {
            let text = read_desktop_clipboard(app, generation)?;
            anyhow::ensure!(
                watch.revision()? == revision,
                "clipboard changed again; select the text and retry"
            );
            if config.selection_copy.show_clipboard_notice {
                app.set_notice("reader.clipboard_replaced".into(), TOLD);
            }
            return Ok(text);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "the selected app did not copy text; try another copy shortcut in Settings"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub(crate) fn wait_until_modifiers_released(
    current: impl Fn() -> bool,
    mut held: impl FnMut() -> Result<bool>,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut released = None;
    loop {
        anyhow::ensure!(current(), "selection read was canceled");
        anyhow::ensure!(
            Instant::now() < deadline,
            "release the copy shortcut modifiers and retry"
        );
        if held()? {
            released = None;
        } else if released.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(40) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_for_copy_modifiers(app: &App, generation: u64) -> Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        use x11rb::{
            connection::Connection as _,
            protocol::xproto::{ConnectionExt as _, KeyButMask},
        };
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        return wait_until_modifiers_released(
            || app.inner.generation.accepts(generation),
            || {
                Ok(connection.query_pointer(root)?.reply()?.mask.intersects(
                    KeyButMask::CONTROL | KeyButMask::SHIFT | KeyButMask::MOD1 | KeyButMask::MOD4,
                ))
            },
            Duration::from_secs(2),
        );
    }
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    const BITMAP_BYTES: usize = 96;
    const EV_KEY: usize = 1;
    const KEY_A: usize = 30;
    const KEY_Z: usize = 44;
    const MODIFIERS: &[usize] = &[29, 97, 56, 100, 42, 54, 125, 126];

    fn request(event_type: usize, number: usize, size: usize) -> libc::c_ulong {
        ((2u64 << 30)
            | ((size as u64) << 16)
            | ((u64::from(b'E')) << 8)
            | (0x20 + event_type + number) as u64) as libc::c_ulong
    }
    fn bit_is_set(bits: &[u8], code: usize) -> bool {
        bits.get(code / 8)
            .is_some_and(|byte| byte & (1 << (code % 8)) != 0)
    }
    fn bitmap(fd: libc::c_int, ioctl_request: libc::c_ulong) -> Result<[u8; BITMAP_BYTES]> {
        let mut bits = [0u8; BITMAP_BYTES];
        // Query capability/state only: no input events are read, stored, or logged.
        let result = unsafe { libc::ioctl(fd, ioctl_request, bits.as_mut_ptr()) };
        anyhow::ensure!(result >= 0, "could not query keyboard key state");
        Ok(bits)
    }

    let mut keyboards = Vec::new();
    let entries = std::fs::read_dir("/dev/input").context("opening Linux input devices")?;
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        let Ok(device) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(entry.path())
        else {
            continue;
        };
        let fd = device.as_raw_fd();
        let Ok(event_types) = bitmap(fd, request(0, 0, 8)) else {
            continue;
        };
        if !bit_is_set(&event_types, EV_KEY) {
            continue;
        }
        let Ok(keys) = bitmap(fd, request(EV_KEY, 0, BITMAP_BYTES)) else {
            continue;
        };
        if bit_is_set(&keys, KEY_A) && bit_is_set(&keys, KEY_Z) {
            keyboards.push(device);
        }
    }
    anyhow::ensure!(
        !keyboards.is_empty(),
        "cannot verify modifier release: no readable keyboard event devices"
    );

    wait_until_modifiers_released(
        || app.inner.generation.accepts(generation),
        || {
            let mut held = false;
            for device in &keyboards {
                let state = bitmap(
                    device.as_raw_fd(),
                    0x8000_0000u64 | ((BITMAP_BYTES as u64) << 16) | (u64::from(b'E') << 8) | 0x18,
                )
                .context("checking whether copy modifiers are still held")?;
                held |= MODIFIERS.iter().any(|code| bit_is_set(&state, *code));
            }
            Ok(held)
        },
        Duration::from_secs(2),
    )
}

#[cfg(windows)]
pub(crate) fn wait_for_copy_modifiers(app: &App, generation: u64) -> Result<()> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    const MODIFIERS: [i32; 5] = [0x11, 0x12, 0x10, 0x5b, 0x5c];
    wait_until_modifiers_released(
        || app.inner.generation.accepts(generation),
        || {
            Ok(MODIFIERS
                .iter()
                .any(|key| unsafe { GetAsyncKeyState(*key) < 0 }))
        },
        Duration::from_secs(2),
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn active_selection_app(app: &App, generation: u64) -> Result<Option<String>> {
    let command = if let Ok(helper) = selection_helper() {
        let mut command = Command::new(helper);
        command.arg("--active-app");
        command
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let Some(helper) = active_app_query_path()? else {
            return Ok(None);
        };
        Command::new(helper)
    } else {
        let mut command = Command::new("xdotool");
        command.args(["getactivewindow", "getwindowclassname"]);
        command
    };
    let output = run_owned_output(
        app,
        generation,
        command,
        "active application query",
        Duration::from_secs(2),
    );
    let Ok(output) = output else { return Ok(None) };
    if !output.status.success() {
        return Ok(None);
    }
    let app_id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((!app_id.is_empty() && app_id.len() <= 256).then_some(app_id))
}

#[cfg(target_os = "linux")]
pub(crate) fn active_app_query_path() -> Result<Option<PathBuf>> {
    if let Some(path) = std::env::var_os("SMALLTALKAI_READER_ACTIVE_APP_QUERY") {
        return Ok(Some(PathBuf::from(path)));
    }
    #[cfg(atspi_helper)]
    {
        install_active_app_helper().map(Some)
    }
    #[cfg(not(atspi_helper))]
    {
        Ok(None)
    }
}

#[cfg(all(target_os = "linux", atspi_helper))]
pub(crate) fn install_active_app_helper() -> Result<PathBuf> {
    let directory = data_dir();
    std::fs::create_dir_all(&directory)?;
    let path = directory.join("active-app-query");
    let expected = include_bytes!(env!("SMALLTALKAI_READER_ACTIVE_APP_HELPER"));
    if !std::fs::read(&path).is_ok_and(|installed| installed == expected) {
        let temporary = directory.join(format!("active-app-query-{}.tmp", Uuid::new_v4()));
        std::fs::write(&temporary, expected)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o700))?;
        }
        std::fs::rename(temporary, &path)?;
    }
    Ok(path)
}

#[cfg(target_os = "linux")]
pub(crate) fn read_desktop_clipboard(app: &App, generation: u64) -> Result<String> {
    let command = if !reader_core::clipboard_route::through_x11() {
        let mut command = Command::new("wl-paste");
        command.args(["--no-newline", "--type", "text/plain;charset=utf-8"]);
        command
    } else {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard", "-o"]);
        command
    };
    let output = run_owned_output(
        app,
        generation,
        command,
        "reading copied selection",
        Duration::from_secs(2),
    )?;
    anyhow::ensure!(
        output.status.success(),
        "selection clipboard is unavailable"
    );
    let text = String::from_utf8(output.stdout).context("selected text is not UTF-8")?;
    anyhow::ensure!(!text.trim().is_empty(), "there is no selected text");
    Ok(text)
}

#[cfg(windows)]
pub(crate) fn windows_copy_selection(
    app: &App,
    generation: u64,
    config: &AppConfig,
) -> Result<String> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let window = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    anyhow::ensure!(
        !window.is_null() && unsafe { GetWindowThreadProcessId(window, &mut pid) } != 0,
        "no foreground window for reading"
    );
    wait_for_copy_modifiers(app, generation)?;
    let mut system = [0_u16; 260];
    let len = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    anyhow::ensure!(
        len > 0 && len < system.len(),
        "Windows system directory is unavailable"
    );
    let powershell = PathBuf::from(std::ffi::OsString::from_wide(&system[..len]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    let script = r#"
$ErrorActionPreference = 'Stop'
trap { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); [Console]::Write((@{error="$($_.Exception.Message)"} | ConvertTo-Json -Compress)); exit 1 }
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class SmallTalkAIClipboardGuard { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId); [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber(); }'
$settings = $env:SMALLTALKAI_READER_COPY_SETTINGS | ConvertFrom-Json
$backend = $settings.backend
$shortcut = $settings.shortcut
$foreground = [IntPtr]::new([long]$env:SMALLTALKAI_READER_COPY_WINDOW)
[uint32]$foregroundPid = $env:SMALLTALKAI_READER_COPY_PID
function Assert-Target {
  $active = [SmallTalkAIClipboardGuard]::GetForegroundWindow()
  [uint32]$activePid = 0
  [void][SmallTalkAIClipboardGuard]::GetWindowThreadProcessId($active, [ref]$activePid)
  if ($active -ne $foreground -or $activePid -ne $foregroundPid) { throw 'The selected window lost focus.' }
}

function Get-ReadableFocus {
  Assert-Target
  $focused = $null
  try { $focused = [System.Windows.Automation.AutomationElement]::FocusedElement } catch { }
  if ($null -ne $focused -and $focused.Current.IsPassword) { throw 'Password selection is unavailable.' }
  return $focused
}

Assert-Target
$processName = (Get-Process -Id $foregroundPid -ErrorAction SilentlyContinue).ProcessName
foreach ($rule in ($env:SMALLTALKAI_READER_COPY_OVERRIDES | ConvertFrom-Json)) { if ($rule.app_id -and $processName -and ([string]::Equals($rule.app_id, $processName, [StringComparison]::OrdinalIgnoreCase) -or [string]::Equals($rule.app_id, "$processName.exe", [StringComparison]::OrdinalIgnoreCase))) { $shortcut = $rule.shortcut; if ($rule.backend) { $backend = $rule.backend }; break } }
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$focused = Get-ReadableFocus
if ($backend -eq 'auto' -or $backend -eq 'accessibility') {
  $selection = $null
  try {
    $pattern = $focused.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $ranges = $pattern.GetSelection()
    if ($ranges.Count -eq 1) { $selection = $ranges[0].GetText(1048577) }
  } catch { }
  if ($null -ne $selection) {
    Assert-Target
    if ([string]::IsNullOrWhiteSpace($selection)) { throw 'There is no selected text.' }
    [Console]::Write((@{text=$selection; clipboard_replaced=$false} | ConvertTo-Json -Compress)); exit
  }
  if ($backend -eq 'accessibility') { throw 'Selected text is unavailable through accessibility.' }
}

if (!$settings.allow_clipboard_copy) { throw 'Copy the selection manually or enable shortcut copy in Settings.' }

$before = [SmallTalkAIClipboardGuard]::GetClipboardSequenceNumber()
$key = switch ($shortcut) { 'ctrl_c' { '^c' } 'ctrl_shift_c' { '^+c' } default { '^{INSERT}' } }
[void](Get-ReadableFocus)
[System.Windows.Forms.SendKeys]::SendWait($key)
$deadline = [DateTime]::UtcNow.AddSeconds(2)
do {
  Assert-Target
  $copiedAt = [SmallTalkAIClipboardGuard]::GetClipboardSequenceNumber()
  if ($copiedAt -ne $before) { break }
  Start-Sleep -Milliseconds 15
} while ([DateTime]::UtcNow -lt $deadline)
if ($copiedAt -eq $before) { throw 'The selected app did not update the clipboard.' }
[Console]::Write((@{clipboard_sequence=$copiedAt} | ConvertTo-Json -Compress))
"#;

    let mut command = Command::new(powershell);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            script,
        ])
        .env(
            "SMALLTALKAI_READER_COPY_WINDOW",
            (window as isize).to_string(),
        )
        .env("SMALLTALKAI_READER_COPY_PID", pid.to_string())
        .env(
            "SMALLTALKAI_READER_COPY_OVERRIDES",
            serde_json::to_string(&config.selection_copy_overrides)?,
        )
        .env(
            "SMALLTALKAI_READER_COPY_SETTINGS",
            serde_json::to_string(&config.selection_copy)?,
        )
        .creation_flags(CREATE_NO_WINDOW);
    let output = run_owned_output(
        app,
        generation,
        command,
        "reading selected text",
        Duration::from_secs(6),
    )?;
    let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    if let Some(error) = response["error"].as_str() {
        bail!("Windows selection copy failed: {error}");
    }
    anyhow::ensure!(
        output.status.success(),
        "Windows selection copy failed; choose another copy method in Settings"
    );
    let sequence = response["clipboard_sequence"]
        .as_u64()
        .map(|value| value as u32);
    let text = if let Some(sequence) = sequence {
        anyhow::ensure!(
            unsafe { GetForegroundWindow() } == window,
            "the selected window lost focus"
        );
        let snapshot = read_windows_clipboard(Some(sequence), app.reads_private_copies())?;
        match snapshot.payload {
            Some(ClipboardPayload::Text(text)) => text,
            _ => bail!("the clipboard has no readable selected text"),
        }
    } else {
        response["text"]
            .as_str()
            .context("selected text is missing")?
            .to_owned()
    };
    anyhow::ensure!(!text.trim().is_empty(), "there is no selected text");
    anyhow::ensure!(text.len() <= MAX_TEXT_BYTES, "selected text is too large");
    if config.selection_copy.show_clipboard_notice && sequence.is_some() {
        app.set_notice("reader.clipboard_replaced".into(), TOLD);
    }
    Ok(text)
}
