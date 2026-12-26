//! The icon in the tray, with its menu.
use super::*;

#[cfg(target_os = "linux")]
pub(crate) struct Tray {
    pub(crate) app: App,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "smalltalkai-reader".into()
    }
    fn title(&self) -> String {
        "SmallTalkAI Reader".into()
    }
    fn icon_name(&self) -> String {
        "audio-volume-high".into()
    }
    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, StandardItem};
        let app = self.app.clone();
        vec![
            StandardItem {
                label: "Abort reading".into(),
                icon_name: "process-stop".into(),
                activate: Box::new(|tray: &mut Self| {
                    let app = tray.app.clone();
                    std::thread::spawn(move || {
                        let _ = app.action_stop();
                    });
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Read selection".into(),
                icon_name: "edit-select-all".into(),
                activate: Box::new(move |_| {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let _ = read_selection_hotkey(&app);
                    });
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Read screen region".into(),
                icon_name: "edit-select".into(),
                activate: Box::new(|tray: &mut Self| {
                    let app = tray.app.clone();
                    std::thread::spawn(move || {
                        let _ = read_region_hotkey(&app);
                    });
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Listen to clipboard".into(),
                checked: self
                    .app
                    .inner
                    .clipboard_listening
                    .load(Ordering::Acquire),
                activate: Box::new(|tray: &mut Self| {
                    let app = tray.app.clone();
                    std::thread::spawn(move || {
                        if let Err(error) = app.action_toggle_clipboard_listening() {
                            tracing::warn!(%error, "could not toggle clipboard listening from tray");
                        }
                    });
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings".into(),
                icon_name: "configure".into(),
                activate: Box::new(|_| {
                    if let Ok(path) = sibling("reader-settings") {
                        let _ = spawn_reaped(Command::new(path));
                    }
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|tray: &mut Self| {
                    tray.app.inner.shutdown.store(true, Ordering::Relaxed);
                    wake_unix_socket();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn start_tray(app: App) {
    use ksni::blocking::TrayMethods;
    if let Ok(handle) = (Tray { app: app.clone() })
        .assume_sni_available(true)
        .spawn()
    {
        *app.inner
            .tray_handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handle);
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

#[cfg(windows)]
pub(crate) fn windows_tray(app: App) {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static TRAY_APP: OnceLock<App> = OnceLock::new();
    const TRAY_MESSAGE: u32 = WM_USER + 1;
    const ID_SELECTION: usize = 1;
    const ID_REGION: usize = 2;
    const ID_ABORT: usize = 3;
    const ID_SETTINGS: usize = 4;
    const ID_QUIT: usize = 5;
    const ID_LISTEN_CLIPBOARD: usize = 6;

    unsafe extern "system" fn tray_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let app = TRAY_APP.get();
        if message == TRAY_MESSAGE
            && (lparam as u32 == WM_RBUTTONUP || lparam as u32 == WM_CONTEXTMENU)
        {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return 0;
            }
            for (id, text) in [
                (ID_ABORT, "Abort reading"),
                (ID_SELECTION, "Read selection"),
                (ID_REGION, "Read screen region"),
                (ID_LISTEN_CLIPBOARD, "Listen to clipboard"),
                (ID_SETTINGS, "Settings"),
                (ID_QUIT, "Quit"),
            ] {
                let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                let checked = if id == ID_LISTEN_CLIPBOARD
                    && app.is_some_and(|app| app.inner.clipboard_listening.load(Ordering::Acquire))
                {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                InsertMenuW(
                    menu,
                    u32::MAX,
                    MF_BYPOSITION | MF_STRING | checked,
                    id,
                    wide.as_ptr(),
                );
            }
            let mut point = std::mem::zeroed();
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            DestroyMenu(menu);
            if let Some(app) = app {
                match selected as usize {
                    ID_ABORT => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let _ = app.action_stop();
                        });
                    }
                    ID_SELECTION => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let _ = read_selection_hotkey(&app);
                        });
                    }
                    ID_REGION => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let _ = read_region_hotkey(&app);
                        });
                    }
                    ID_LISTEN_CLIPBOARD => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            if let Err(error) = app.action_toggle_clipboard_listening() {
                                tracing::warn!(%error,"could not toggle clipboard listening from tray");
                            }
                        });
                    }
                    ID_SETTINGS => {
                        if let Ok(path) = sibling("reader-settings") {
                            let _ = spawn_reaped(Command::new(path));
                        }
                    }
                    ID_QUIT => {
                        app.inner.shutdown.store(true, Ordering::Relaxed);
                        wake_pipe();
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
            }
            return 0;
        }
        if message == WM_POWERBROADCAST {
            let event = wparam as u32;
            if event == PBT_APMSUSPEND {
                if let Some(app) = app.cloned() {
                    std::thread::spawn(move || handle_power_transition(app, true));
                }
                return 1;
            }
            if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                if let Some(app) = app.cloned() {
                    std::thread::spawn(move || handle_power_transition(app, false));
                }
                return 1;
            }
        }
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }

    if TRAY_APP.set(app.clone()).is_err() {
        return;
    }
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class: Vec<u16> = "SmallTalkAITrayWindow"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let descriptor = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&descriptor) == 0 {
            tracing::error!("could not register Windows tray window");
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            tracing::error!("could not create Windows tray window");
            return;
        }
        let tip: Vec<u16> = "SmallTalkAI Reader".encode_utf16().chain(Some(0)).collect();
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY_MESSAGE;
        data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        for (dst, src) in data.szTip.iter_mut().zip(tip) {
            *dst = src;
        }
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            tracing::error!("could not add SmallTalkAI Reader tray icon");
            DestroyWindow(hwnd);
            return;
        }
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
            if app.inner.shutdown.load(Ordering::Relaxed) {
                break;
            }
        }
        Shell_NotifyIconW(NIM_DELETE, &data);
        DestroyWindow(hwnd);
    }
}
