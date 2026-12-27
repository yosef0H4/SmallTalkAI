//! Local desktop input broker. Never exposed through the HTTP inference API.
//! The desktop decides the method, not the distribution. The RemoteDesktop portal comes first
//! (Plasma, GNOME). Where a desktop has none, a virtual keyboard does the same work (Hyprland,
//! Sway, niri), and XTEST does on X11.
use crate::{wayland_input::WaylandInput, x11_input::X11Input};
use anyhow::{bail, ensure, Context, Result};
use ashpd::desktop::{
    remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions},
    PersistMode, Session,
};
use futures_lite::future::{block_on, poll_once};
use reis::{
    ei,
    event::{Device, DeviceCapability as Cap, EiEvent, EiEventConverter},
    PendingRequestResult,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    future::Future,
    io::Write,
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Prepare,
    PreparePointer,
    Key {
        key: String,
    },
    Sequence {
        sequence: reader_core::recorded_action::RecordedAction,
    },
    Text {
        text: String,
        delay_ms: u64,
    },
    Click {
        x: i32,
        y: i32,
    },
}
struct Task {
    action: Action,
    canceled: Arc<AtomicBool>,
    reply: mpsc::SyncSender<Result<()>>,
}

fn typing_units(mut text: &str, instant: bool) -> impl Iterator<Item = &str> {
    // EIS allows one UTF-8 commit of at most 254 bytes per device frame.
    const MAX_COMMIT_BYTES: usize = 254;
    let is_key = |ch| matches!(ch, '\r' | '\n' | '\t');
    std::iter::from_fn(move || {
        let first = text.chars().next()?;
        let end = if !instant || is_key(first) {
            first.len_utf8()
        } else {
            text.char_indices()
                .skip(1)
                .find(|(offset, ch)| is_key(*ch) || offset + ch.len_utf8() > MAX_COMMIT_BYTES)
                .map_or(text.len(), |(offset, _)| offset)
        };
        let (unit, rest) = text.split_at(end);
        text = rest;
        Some(unit)
    })
}
/// How long a connection stays open for the next text where it should not stay for good.
const UNUSED: Duration = Duration::from_secs(10);
static BROKER: OnceLock<mpsc::SyncSender<Task>> = OnceLock::new();
type Requests = HashMap<String, (Instant, Arc<AtomicBool>)>;
static REQUESTS: OnceLock<Mutex<Requests>> = OnceLock::new();

pub fn cancel(id: &str) {
    let mut requests = REQUESTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    requests.retain(|_, (time, _)| time.elapsed() < Duration::from_secs(660));
    requests
        .entry(id.to_owned())
        .or_insert_with(|| (Instant::now(), Arc::new(AtomicBool::new(false))))
        .1
        .store(true, Ordering::Release);
}
pub fn local(id: String, action: Action) -> Result<()> {
    ensure!(id.len() <= 64, "invalid input request id");
    let canceled = {
        let mut requests = REQUESTS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        requests.retain(|_, (time, _)| time.elapsed() < Duration::from_secs(660));
        ensure!(requests.len() < 32, "too many input requests");
        requests
            .entry(id.clone())
            .or_insert_with(|| (Instant::now(), Arc::new(AtomicBool::new(false))))
            .1
            .clone()
    };
    let result = run(action, &|| !canceled.load(Ordering::Acquire));
    REQUESTS
        .get()
        .unwrap()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
    result
}
pub fn run(action: Action, current: &dyn Fn() -> bool) -> Result<()> {
    // reis's explicit protocol dump includes text. Do not allow an inherited
    // debug variable to bypass the application's content-log privacy setting.
    ensure!(
        std::env::var_os("REIS_DEBUG").is_none_or(|v| v.is_empty())
            || crate::privacy::content_logging(),
        "REIS_DEBUG requires privacy.log_content; unset it for private input"
    );
    if let Action::Key { key } = &action {
        chord(key)?;
    }
    if let Action::Sequence { sequence } = &action {
        sequence.validate()?;
    }
    if let Action::Text { text, delay_ms } = &action {
        ensure!(
            text.len() <= 48 * 1024 && *delay_ms <= 1000,
            "input text or pacing exceeds limit"
        );
        ensure!(!text.contains('\0'), "input contains a null character");
    }
    let broker = BROKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Task>(1);
        std::thread::Builder::new()
            .name("desktop-input".into())
            .spawn(move || {
                let mut keyboard: Option<Input> = None;
                let mut pointer: Option<Input> = None;
                let mut used = Instant::now();
                loop {
                    let next = if keyboard.is_none() && pointer.is_none() {
                        rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                    } else {
                        rx.recv_timeout(Duration::from_millis(50))
                    };
                    match next {
                        Ok(task) => {
                            let started = Instant::now();
                            let current = || {
                                !task.canceled.load(Ordering::Acquire)
                                    && started.elapsed() < Duration::from_secs(600)
                            };
                            let is_pointer = matches!(
                                task.action,
                                Action::Click { .. } | Action::PreparePointer
                            );
                            let slot = if is_pointer {
                                &mut pointer
                            } else {
                                &mut keyboard
                            };
                            let result = (|| {
                                let focus = crate::read_along_capture::InputFocus::capture();
                                let mut focus = if matches!(
                                    task.action,
                                    Action::Prepare | Action::PreparePointer
                                ) {
                                    focus.ok()
                                } else {
                                    Some(focus?)
                                };
                                ensure!(current(), "input canceled before delivery");
                                if slot.is_none() {
                                    *slot = Some(Input::connect(is_pointer, &current)?);
                                    wait_for_focus(&mut focus, &current);
                                }
                                execute(slot.as_mut().unwrap(), &task.action, &current, &mut focus)
                            })();
                            // Never replay after an uncertain partial delivery. A desktop that
                            // cannot type has sent nothing, and asking again would only open the
                            // permission question again.
                            if result.as_ref().is_err_and(|error| {
                                error.to_string() != reader_core::local_ipc::TYPING_UNSUPPORTED
                            }) {
                                *slot = None;
                            }
                            used = Instant::now();
                            let _ = task.reply.send(result);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            for slot in [&mut keyboard, &mut pointer] {
                                if slot
                                    .as_mut()
                                    .is_some_and(|connection| connection.pump().is_err())
                                    || used.elapsed() > UNUSED
                                        && slot.as_ref().is_some_and(Input::should_rest)
                                {
                                    *slot = None;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("starting desktop input broker");
        tx
    });
    let canceled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(1);
    let mut task = Task {
        action,
        canceled: canceled.clone(),
        reply: tx,
    };
    let deadline = Instant::now() + Duration::from_secs(610);
    loop {
        ensure!(current(), "input canceled before queueing");
        match broker.try_send(task) {
            Ok(()) => break,
            Err(mpsc::TrySendError::Full(pending)) => task = pending,
            Err(_) => bail!("desktop input broker stopped"),
        }
        ensure!(Instant::now() < deadline, "input queue timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    loop {
        if !current() || Instant::now() >= deadline {
            canceled.store(true, Ordering::Release);
            bail!("input canceled; text may be partially delivered");
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => bail!("desktop input broker stopped"),
        }
    }
}
fn request<T>(
    future: impl Future<Output = ashpd::Result<T>>,
    current: &dyn Fn() -> bool,
) -> Result<T> {
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        ensure!(current(), "portal input canceled");
        ensure!(
            Instant::now() < deadline,
            "desktop-control permission timed out"
        );
        if let Some(result) = block_on(poll_once(future.as_mut())) {
            return result.context("RemoteDesktop input");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
// ashpd 0.13 Session has no Drop cleanup. Own the remote resource from the
// instant CreateSession succeeds, including every subsequent setup error.
struct SessionLease(Session<RemoteDesktop>);
impl Drop for SessionLease {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        if let Err(error) = request(self.0.close(), &|| Instant::now() < deadline) {
            tracing::debug!(%error, "closing desktop-control session");
        }
    }
}
struct Connection {
    _portal: RemoteDesktop,
    _session: SessionLease,
    context: ei::Context,
    events: EiEventConverter,
    active: Vec<Device>,
    sequence: u32,
    clock: Instant,
    /// The keyboard while a recorded action holds keys on it.
    recording: Option<Device>,
    /// Whether the desktop can type text, once that is known.
    types_text: Option<bool>,
    /// The next connection asks nothing.
    remembered: bool,
}
impl Connection {
    fn connect(pointer: bool, current: &dyn Fn() -> bool) -> Result<Self> {
        // CreateSession has no consent dialog. Obtain its handle even if this
        // task is canceled meanwhile, so the lease can close it deterministically.
        // Later consent/handshake waits remain immediately cancellable.
        // A desktop without this portal fails here: some answer only to the session itself.
        let opened = request(RemoteDesktop::new(), current).and_then(|portal| {
            let session = request(portal.create_session(Default::default()), &|| true)?;
            Ok((portal, SessionLease(session)))
        });
        let (portal, session) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                ensure!(current(), "portal input canceled");
                tracing::info!(%error, "no RemoteDesktop portal");
                bail!(reader_core::local_ipc::KEYS_UNSUPPORTED);
            }
        };
        let path = reader_core::config::data_dir().join(if pointer {
            "remote-desktop-pointer-token"
        } else {
            "remote-desktop-keyboard-token"
        });
        std::fs::create_dir_all(reader_core::config::data_dir())?;
        let token = std::fs::read_to_string(&path).ok();
        let device = if pointer {
            DeviceType::POINTER
        } else {
            DeviceType::KEYBOARD
        };
        request(
            portal.select_devices(
                &session.0,
                SelectDevicesOptions::default()
                    .set_devices(Some(device))
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token.as_deref().map(str::trim)),
            ),
            current,
        )?
        .response()?;
        let granted =
            request(portal.start(&session.0, None, Default::default()), current)?.response()?;
        ensure!(
            granted.devices().contains(device),
            "desktop-control permission was not granted"
        );
        let remembered = granted.restore_token().is_some();
        if let Some(token) = granted.restore_token() {
            let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
            let result = (|| -> std::io::Result<()> {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&temporary)?;
                file.write_all(token.as_bytes())?;
                file.sync_all()?;
                std::fs::rename(&temporary, &path)
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(temporary);
            }
            result.context("remembering desktop-control permission")?;
        }
        let fd = request(
            portal.connect_to_eis(&session.0, Default::default()),
            current,
        )
        .context("This desktop must support RemoteDesktop ConnectToEIS")?;
        let context = ei::Context::new(UnixStream::from(fd))?;
        let mut handshake =
            reis::handshake::EiHandshaker::new("SmallTalkAI", ei::handshake::ContextType::Sender);
        let deadline = Instant::now() + Duration::from_secs(5);
        let response = 'handshake: loop {
            ensure!(
                current() && Instant::now() < deadline,
                "portal input handshake timed out or canceled"
            );
            read(&context)?;
            while let Some(event) = context.pending_event() {
                if let Some(response) = handshake.handle_event(unpack(event)?)? {
                    break 'handshake response;
                }
            }
            context.flush()?;
            std::thread::sleep(Duration::from_millis(5));
        };
        let events = EiEventConverter::new(&context, response);
        Ok(Self {
            _portal: portal,
            _session: session,
            context,
            events,
            active: Vec::new(),
            sequence: 0,
            clock: Instant::now(),
            recording: None,
            types_text: None,
            remembered,
        })
    }
    fn pump(&mut self) -> Result<()> {
        read(&self.context)?;
        while let Some(event) = self.context.pending_event() {
            self.events.handle_event(unpack(event)?)?;
        }
        while let Some(event) = self.events.next_event() {
            match event {
                EiEvent::SeatAdded(event) => event.seat.bind_capabilities(
                    Cap::Keyboard | Cap::Text | Cap::PointerAbsolute | Cap::Button,
                ),
                EiEvent::DeviceResumed(event) => {
                    self.active.retain(|d| d != &event.device);
                    self.active.push(event.device);
                }
                EiEvent::DevicePaused(event) => self.active.retain(|d| d != &event.device),
                EiEvent::DeviceRemoved(event) => self.active.retain(|d| d != &event.device),
                EiEvent::Disconnected(_) => bail!("desktop-control session disconnected"),
                _ => {}
            }
        }
        self.context.flush()?;
        Ok(())
    }
    fn device(&mut self, capability: Cap, current: &dyn Fn() -> bool) -> Result<Device> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.pump()?;
            if let Some(device) = self.active.iter().find(|d| d.has_capability(capability)) {
                return Ok(device.clone());
            }
            ensure!(
                current() && Instant::now() < deadline,
                "desktop does not offer the requested input capability, or input canceled"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Desktops with libei before 1.6 offer keys but no text. They never announce that, so this
    /// looks once all other devices are there, and remembers the answer.
    fn text_device(&mut self, current: &dyn Fn() -> bool) -> Result<Device> {
        if self.types_text.is_none() {
            self.device(Cap::Keyboard, current)?;
            let deadline = Instant::now() + Duration::from_millis(250);
            loop {
                self.sync(current)?;
                let found = self.active.iter().any(|d| d.has_capability(Cap::Text));
                if found || Instant::now() >= deadline {
                    self.types_text = Some(found);
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        ensure!(
            self.types_text == Some(true),
            reader_core::local_ipc::TYPING_UNSUPPORTED
        );
        self.device(Cap::Text, current)
    }
    fn frame(&self, device: &Device) {
        device.device().frame(
            self.events.connection().serial(),
            self.clock.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
        );
    }
    fn sync(&mut self, current: &dyn Fn() -> bool) -> Result<()> {
        let done = Arc::new(AtomicBool::new(false));
        let signal = done.clone();
        let callback = self.events.connection().connection().sync(1);
        self.events.add_callback_handler(callback, move |_| {
            signal.store(true, Ordering::Release);
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done.load(Ordering::Acquire) {
            self.pump()?;
            ensure!(
                current() && Instant::now() < deadline,
                "desktop input acknowledgment timed out or canceled"
            );
            if !done.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    }
    fn keys(&mut self, codes: &[u32], current: &dyn Fn() -> bool) -> Result<()> {
        let device = self.device(Cap::Keyboard, current)?;
        ensure!(current(), "input canceled before key press");
        self.sequence = self.sequence.wrapping_add(1);
        device
            .device()
            .start_emulating(self.events.connection().serial(), self.sequence);
        let keyboard = device
            .interface::<ei::Keyboard>()
            .context("keyboard interface unavailable")?;
        for code in codes {
            keyboard.key(*code, ei::keyboard::KeyState::Press);
        }
        self.frame(&device);
        let pressed = self.sync(current);
        for code in codes.iter().rev() {
            keyboard.key(*code, ei::keyboard::KeyState::Released);
        }
        self.frame(&device);
        device
            .device()
            .stop_emulating(self.events.connection().serial());
        // Even a canceled command must release every modifier/key.
        let released = self.sync(&|| true);
        pressed?;
        released
    }
    fn key(&mut self, code: u32, down: bool, current: &dyn Fn() -> bool) -> Result<()> {
        let device = match &self.recording {
            Some(device) => device.clone(),
            None => {
                let device = self.device(Cap::Keyboard, current)?;
                self.sequence = self.sequence.wrapping_add(1);
                device
                    .device()
                    .start_emulating(self.events.connection().serial(), self.sequence);
                self.recording = Some(device.clone());
                device
            }
        };
        ensure!(
            self.active.contains(&device),
            "keyboard device paused or removed"
        );
        device
            .interface::<ei::Keyboard>()
            .context("keyboard interface unavailable")?
            .key(
                code,
                if down {
                    ei::keyboard::KeyState::Press
                } else {
                    ei::keyboard::KeyState::Released
                },
            );
        self.frame(&device);
        self.context.flush()?;
        Ok(())
    }
    fn finish_keys(&mut self) -> Result<()> {
        if let Some(device) = self.recording.take() {
            device
                .device()
                .stop_emulating(self.events.connection().serial());
        }
        self.sync(&|| true)
    }
    fn text(&mut self, unit: &str, current: &dyn Fn() -> bool) -> Result<()> {
        let device = self.text_device(current)?;
        let input = device
            .interface::<ei::Text>()
            .context("EIS text interface unavailable")?;
        self.sequence = self.sequence.wrapping_add(1);
        device
            .device()
            .start_emulating(self.events.connection().serial(), self.sequence);
        input.utf8(unit);
        self.frame(&device);
        device
            .device()
            .stop_emulating(self.events.connection().serial());
        self.sync(current)
    }
    fn click(&mut self, x: i32, y: i32, current: &dyn Fn() -> bool) -> Result<()> {
        let device = self.device(Cap::PointerAbsolute, current)?;
        // EIS regions use compositor logical coordinates, including scale.
        ensure!(
            device
                .regions()
                .iter()
                .any(|r| i64::from(x) >= i64::from(r.x)
                    && i64::from(y) >= i64::from(r.y)
                    && i64::from(x) < i64::from(r.x) + i64::from(r.width)
                    && i64::from(y) < i64::from(r.y) + i64::from(r.height)),
            "click is outside compositor input regions"
        );
        let button_device = self.device(Cap::Button, current)?;
        let pointer = device
            .interface::<ei::PointerAbsolute>()
            .context("pointer interface unavailable")?;
        let button = button_device
            .interface::<ei::Button>()
            .context("button interface unavailable")?;
        self.sequence = self.sequence.wrapping_add(1);
        device
            .device()
            .start_emulating(self.events.connection().serial(), self.sequence);
        pointer.motion_absolute(x as f32, y as f32);
        self.frame(&device);
        self.sync(current)?;
        if button_device != device {
            button_device
                .device()
                .start_emulating(self.events.connection().serial(), self.sequence);
        }
        button.button(0x110, ei::button::ButtonState::Press);
        self.frame(&button_device);
        let pressed = self.sync(current);
        button.button(0x110, ei::button::ButtonState::Released);
        self.frame(&button_device);
        if button_device != device {
            button_device
                .device()
                .stop_emulating(self.events.connection().serial());
        }
        device
            .device()
            .stop_emulating(self.events.connection().serial());
        let released = self.sync(&|| true);
        pressed?;
        released
    }
}

/// One way to send input. The rest of this file does not know which one is in use.
enum Input {
    Portal(Box<Connection>),
    Wayland(Box<WaylandInput>),
    X11(Box<X11Input>),
}
impl Input {
    fn connect(pointer: bool, current: &dyn Fn() -> bool) -> Result<Self> {
        let (input, name) = match Connection::connect(pointer, current) {
            Ok(portal) => (Self::Portal(Box::new(portal)), "portal"),
            // Only a missing portal leads on. A refused permission stays refused.
            Err(error) if error.to_string() == reader_core::local_ipc::KEYS_UNSUPPORTED => {
                if let Some(input) = WaylandInput::connect(pointer)? {
                    (Self::Wayland(Box::new(input)), "virtual device")
                } else if let Some(input) = X11Input::connect()? {
                    (Self::X11(Box::new(input)), "X11")
                } else {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        };
        tracing::info!(method = name, pointer, "desktop input ready");
        Ok(input)
    }
    /// GNOME shows an orange sign for as long as a program could type.
    fn should_rest(&self) -> bool {
        matches!(self, Self::Portal(input) if input.remembered)
            && std::env::var("XDG_CURRENT_DESKTOP")
                .is_ok_and(|name| name.split(':').any(|part| part == "GNOME"))
    }
    fn pump(&mut self) -> Result<()> {
        match self {
            Self::Portal(input) => input.pump(),
            Self::Wayland(input) => input.pump(),
            Self::X11(input) => input.pump(),
        }
    }
    fn prepare(&mut self, pointer: bool, current: &dyn Fn() -> bool) -> Result<()> {
        if let Self::Portal(input) = self {
            if pointer {
                input.device(Cap::PointerAbsolute, current)?;
                input.device(Cap::Button, current)?;
            } else {
                input.device(Cap::Keyboard, current)?;
            }
        }
        Ok(())
    }
    /// `held` is what stays down after this event.
    fn key(
        &mut self,
        code: u32,
        down: bool,
        held: &[u32],
        current: &dyn Fn() -> bool,
    ) -> Result<()> {
        match self {
            Self::Portal(input) => input.key(code, down, current),
            Self::Wayland(input) => input.key(code, down, held),
            Self::X11(input) => input.key(code, down),
        }
    }
    fn finish_keys(&mut self) -> Result<()> {
        match self {
            Self::Portal(input) => input.finish_keys(),
            _ => self.pump(),
        }
    }
    fn keys(&mut self, codes: &[u32], current: &dyn Fn() -> bool) -> Result<()> {
        ensure!(current(), "input canceled before key press");
        if let Self::Portal(input) = self {
            return input.keys(codes, current);
        }
        let mut held = Vec::new();
        let pressed = codes.iter().try_for_each(|code| {
            held.push(*code);
            self.key(*code, true, &held, current)
        });
        // A key that is pressed and released in the same instant is lost by some apps.
        std::thread::sleep(Duration::from_millis(8));
        // Even a failed command must release every key.
        let mut released = Ok(());
        while let Some(code) = held.pop() {
            released = released.and(self.key(code, false, &held, &|| true));
        }
        pressed.and(released)
    }
    /// Makes the start of `text` typeable and returns how many bytes that covers.
    fn prepare_text(&mut self, text: &str) -> Result<usize> {
        match self {
            Self::Portal(_) => Ok(text.len()),
            Self::Wayland(input) => input.prepare_text(text),
            Self::X11(input) => input.prepare_text(text),
        }
    }
    fn text(&mut self, unit: &str, current: &dyn Fn() -> bool) -> Result<()> {
        if let Self::Portal(input) = self {
            return input.text(unit, current);
        }
        let mut characters = unit.chars().peekable();
        while characters.peek().is_some() {
            ensure!(
                current(),
                "typing canceled; text may be partially delivered"
            );
            for ch in characters.by_ref().take(BURST) {
                match self {
                    Self::Portal(_) => unreachable!("handled above"),
                    Self::Wayland(input) => input.character(ch)?,
                    Self::X11(input) => input.character(ch)?,
                }
            }
            self.pump()?;
            if characters.peek().is_some() {
                std::thread::sleep(BURST_PAUSE);
            }
        }
        Ok(())
    }
    fn click(&mut self, x: i32, y: i32, current: &dyn Fn() -> bool) -> Result<()> {
        match self {
            Self::Portal(input) => input.click(x, y, current),
            Self::Wayland(input) => input.click(x, y),
            Self::X11(input) => input.click(x, y),
        }
    }
}
/// Every key is an event that the app must take in. A burst of thousands can close a busy app's
/// connection to the desktop, so long text goes out in small groups.
const BURST: usize = 8;
const BURST_PAUSE: Duration = Duration::from_millis(4);

type Focus = Option<crate::read_along_capture::InputFocus>;

/// A permission question takes the keyboard from the window that the text is for. Give the
/// desktop a moment to hand it back. When it does not, the check before typing stops the input.
fn wait_for_focus(focus: &mut Focus, current: &dyn Fn() -> bool) {
    let Some(focus) = focus else { return };
    let deadline = Instant::now() + Duration::from_secs(2);
    while focus.check().is_err() && current() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn recorded(
    input: &mut Input,
    sequence: &reader_core::recorded_action::RecordedAction,
    current: &dyn Fn() -> bool,
    focus: &mut Focus,
) -> Result<()> {
    use reader_core::recorded_action::{keycode, replay, Playback};
    ensure!(
        focus.as_ref().is_some_and(|focus| focus.has_observer()),
        "recorded actions require an observable focused window on this desktop"
    );
    struct Output<'a> {
        input: &'a mut Input,
        held: Vec<u32>,
        current: &'a dyn Fn() -> bool,
        focus: &'a mut Focus,
        started: Instant,
    }
    impl Playback for Output<'_> {
        fn wait_until(&mut self, at_ms: u32) -> Result<()> {
            loop {
                ensure!((self.current)(), "recorded action canceled");
                if let Some(focus) = self.focus.as_mut() {
                    focus.check()?;
                }
                self.input.pump()?;
                let remaining =
                    Duration::from_millis(u64::from(at_ms)).saturating_sub(self.started.elapsed());
                if remaining.is_zero() {
                    return Ok(());
                }
                std::thread::sleep(remaining.min(Duration::from_millis(5)));
            }
        }
        fn key(&mut self, key: &str, down: bool) -> Result<()> {
            let code = keycode(key)?;
            self.held.retain(|held| *held != code);
            if down {
                self.held.push(code);
            }
            self.input.key(code, down, &self.held, self.current)
        }
    }
    let result = replay(
        sequence,
        &mut Output {
            input: &mut *input,
            held: Vec::new(),
            current,
            focus,
            started: Instant::now(),
        },
    );
    let released = input.finish_keys();
    result.and(released)
}
fn execute(
    input: &mut Input,
    action: &Action,
    current: &dyn Fn() -> bool,
    focus: &mut Focus,
) -> Result<()> {
    if let Some(focus) = focus {
        focus.check()?;
    }
    match action {
        Action::PreparePointer => input.prepare(true, current),
        Action::Prepare => input.prepare(false, current),
        Action::Key { key } => input.keys(&chord(key)?, current),
        Action::Sequence { sequence } => recorded(input, sequence, current, focus),
        Action::Click { x, y } => input.click(*x, *y, current),
        Action::Text { text, delay_ms } => {
            ensure!(
                !matches!(input, Input::Wayland(_)) || WaylandInput::can_type(text),
                reader_core::local_ipc::TYPING_UNSUPPORTED
            );
            let mut rest = text.as_str();
            while !rest.is_empty() {
                let (part, next) = rest.split_at(input.prepare_text(rest)?);
                type_part(
                    input,
                    part,
                    Duration::from_millis(*delay_ms),
                    current,
                    focus,
                )?;
                rest = next;
            }
            Ok(())
        }
    }
}
fn type_part(
    input: &mut Input,
    text: &str,
    delay: Duration,
    current: &dyn Fn() -> bool,
    focus: &mut Focus,
) -> Result<()> {
    let mut units = typing_units(text, delay.is_zero()).peekable();
    while let Some(unit) = units.next() {
        let started = Instant::now();
        if let Some(focus) = focus {
            focus.check()?;
        }
        ensure!(
            current(),
            "typing canceled; text may be partially delivered"
        );
        match unit {
            "\r" => {}
            "\n" => input.keys(&[28], current)?,
            "\t" => input.keys(&[15], current)?,
            // Other control characters have no key.
            _ if unit.chars().all(char::is_control) => {}
            _ => input.text(unit, current)?,
        }
        while units.peek().is_some() {
            let Some(remaining) = delay.checked_sub(started.elapsed()) else {
                break;
            };
            ensure!(current(), "typing canceled");
            input.pump()?;
            std::thread::sleep(remaining.min(Duration::from_millis(2)));
        }
    }
    Ok(())
}
fn read(context: &ei::Context) -> Result<()> {
    match context.read() {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        Err(error) => Err(error.into()),
    }
}
fn unpack(event: PendingRequestResult<ei::Event>) -> Result<ei::Event> {
    match event {
        PendingRequestResult::Request(event) => Ok(event),
        _ => bail!("invalid compositor input protocol event"),
    }
}
/// Physical shortcut names; transcript Unicode is delivered via ei_text instead.
fn chord(value: &str) -> Result<Vec<u32>> {
    let mut result = Vec::new();
    let parts: Vec<_> = value
        .split('+')
        .map(|v| v.trim().to_ascii_lowercase())
        .collect();
    ensure!(!parts.is_empty() && parts.len() <= 5, "invalid key chord");
    for (index, part) in parts.iter().enumerate() {
        let code = match part.as_str() {
            "ctrl"|"control" => 29, "shift"=>42, "alt"=>56, "meta"|"super"|"win"=>125,
            "space"=>57, "enter"|"return"=>28, "tab"=>15, "escape"|"esc"=>1,
            "backspace"=>14, "insert"=>110, "delete"=>111, "home"=>102, "end"=>107,
            "pageup"|"pgup"=>104, "pagedown"|"pgdown"|"pgdn"=>109,
            "left"=>105,"right"=>106,"up"=>103,"down"=>108,
            "a"=>30,"b"=>48,"c"=>46,"d"=>32,"e"=>18,"f"=>33,"g"=>34,"h"=>35,"i"=>23,"j"=>36,"k"=>37,"l"=>38,"m"=>50,"n"=>49,"o"=>24,"p"=>25,"q"=>16,"r"=>19,"s"=>31,"t"=>20,"u"=>22,"v"=>47,"w"=>17,"x"=>45,"y"=>21,"z"=>44,
            "1"=>2,"2"=>3,"3"=>4,"4"=>5,"5"=>6,"6"=>7,"7"=>8,"8"=>9,"9"=>10,"0"=>11,
            "f1"=>59,"f2"=>60,"f3"=>61,"f4"=>62,"f5"=>63,"f6"=>64,"f7"=>65,"f8"=>66,"f9"=>67,"f10"=>68,"f11"=>87,"f12"=>88,
            _=>bail!("unsupported shortcut key; use a letter, digit, F1–F12, navigation key, or modifiers joined with +"),
        };
        ensure!(!result.contains(&code), "duplicate key in chord");
        ensure!(
            index + 1 == parts.len() || matches!(code, 29 | 42 | 56 | 125),
            "only modifiers may precede the final shortcut key"
        );
        result.push(code);
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    #[test]
    fn instant_typing_batches_at_utf8_boundaries_and_preserves_control_keys() {
        let prefix = "a".repeat(252);
        let text = format!("{prefix}🙂مرحبا\t世界\r\nend");
        let units: Vec<_> = super::typing_units(&text, true).collect();
        assert_eq!(units, [&prefix, "🙂مرحبا", "\t", "世界", "\r", "\n", "end"]);
        assert!(units.iter().all(|unit| unit.len() <= 254));
        assert_eq!(
            super::typing_units("a🙂\nب", false).collect::<Vec<_>>(),
            ["a", "🙂", "\n", "ب"]
        );
    }

    #[test]
    fn idle_eis_socket_is_not_a_disconnect() {
        let (client, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let context = reis::ei::Context::new(client).unwrap();
        assert!(super::read(&context).is_ok());
        drop(peer);
        assert!(super::read(&context).is_err());
    }
    #[test]
    fn cancellation_interrupts_permission_wait() {
        let result = super::request(
            futures_lite::future::pending::<ashpd::Result<()>>(),
            &|| false,
        );
        assert!(result.unwrap_err().to_string().contains("canceled"));
    }
    #[test]
    fn configurable_shortcuts() {
        assert_eq!(super::chord("Ctrl+PageDown").unwrap(), [29, 109]);
        assert_eq!(super::chord("z").unwrap(), [44]);
        assert_eq!(super::chord("Space").unwrap(), [57]);
        assert!(super::chord("Space+z").is_err());
        assert!(super::chord("Ctrl+Ctrl+z").is_err());
        assert!(super::chord("").is_err());
    }
}
