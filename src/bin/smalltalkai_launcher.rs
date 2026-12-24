#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let Err(error) = launch() else {
        return std::process::ExitCode::SUCCESS;
    };
    let title: Vec<u16> = "SmallTalkAI".encode_utf16().chain([0]).collect();
    let message: Vec<u16> = format!("Could not start SmallTalkAI.\n\n{error}")
        .encode_utf16()
        .chain([0])
        .collect();
    // Both strings are NUL-terminated and live for the duration of the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn launch() -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let launcher = std::env::current_exe()?;
    let folder = launcher
        .parent()
        .ok_or_else(|| Error::other("Could not locate the launcher directory"))?;
    let runtime = folder.join("runtime");
    let packaged = runtime.join("smalltalkai.ahk").is_file();
    let (interpreter, script) = if packaged {
        (
            runtime.join("AutoHotkey64.exe"),
            runtime.join("smalltalkai.ahk"),
        )
    } else {
        from_build(folder)?
    };
    for path in [&interpreter, &script] {
        if !path.is_file() {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("Missing file: {}", path.display()),
            ));
        }
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut shell = Command::new(interpreter);
    shell.arg(&script).args(&args);
    if !packaged {
        shell.env("SMALLTALKAI_BIN", folder);
    }
    if !args.iter().any(|arg| arg == "--background") {
        shell.arg("--show-settings");
    }
    shell
        .current_dir(script.with_file_name(""))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

/// Started straight from Cargo's build folder: the script comes from the checkout, and AutoHotkey
/// from this computer.
#[cfg(windows)]
fn from_build(
    folder: &std::path::Path,
) -> std::io::Result<(std::path::PathBuf, std::path::PathBuf)> {
    use std::path::{Path, PathBuf};
    let script = folder
        .ancestors()
        .chain([Path::new(env!("CARGO_MANIFEST_DIR"))])
        .map(|root| root.join("ahk").join("smalltalkai.ahk"))
        .find(|path| path.is_file())
        .ok_or_else(|| std::io::Error::other("The app's files are not next to this program."))?;
    let interpreter = [
        ("ProgramFiles", "AutoHotkey"),
        ("LOCALAPPDATA", "Programs\\AutoHotkey"),
        ("LOCALAPPDATA", "Programs\\SmallTalkAI\\runtime"),
    ]
    .into_iter()
    .filter_map(|(variable, folder)| Some(PathBuf::from(std::env::var_os(variable)?).join(folder)))
    .flat_map(|folder| {
        [
            folder.join("v2\\AutoHotkey64.exe"),
            folder.join("AutoHotkey64.exe"),
        ]
    })
    .find(|path| path.is_file())
    .ok_or_else(|| {
        std::io::Error::other("Install AutoHotkey v2 to start the app from a build folder.")
    })?;
    Ok((interpreter, script))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This SmallTalkAI launcher is for Windows.");
    std::process::exit(1);
}
