//! Owns the X11 clipboard: for a text with the KDE/clipboard-manager exclusion hint, or for one
//! paste, after which the previous clipboard returns. Payloads stay in memory, never argv or
//! temporary files.
use anyhow::{bail, ensure, Context, Result};
use reader_core::wait;
use std::io::{BufRead, Read, Write};
use std::os::fd::AsFd;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{self, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, Property,
    SelectionNotifyEvent, SelectionRequestEvent, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_BACKUP: usize = 64 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;
/// The owner of the clipboard may be slow, but not silent for this long.
const STALL_LIMIT: Duration = Duration::from_secs(8);
/// Some apps read a paste more than once.
const SETTLE: Duration = Duration::from_millis(250);
const READ_LIMIT: Duration = Duration::from_secs(8);

/// What the clipboard holds in one format.
#[derive(Clone)]
struct Payload {
    target: Atom,
    kind: Atom,
    format: u8,
    bytes: Vec<u8>,
    /// Reading this one means that the text was pasted.
    text: bool,
}
struct Transfer {
    window: u32,
    property: Atom,
    payload: Payload,
    offset: usize,
    touched: Instant,
}
struct Owner {
    connection: RustConnection,
    window: u32,
    selection: Atom,
    targets: Atom,
    incr: Atom,
    transfer: Atom,
    payloads: Vec<Payload>,
    transfers: Vec<Transfer>,
    /// When a reader last received the whole text.
    read: Option<Instant>,
    /// Another copy replaced this one.
    lost: bool,
}

impl Owner {
    fn new(primary: bool) -> Result<Self> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id()?;
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        Ok(Self {
            window,
            selection: atom(&connection, if primary { "PRIMARY" } else { "CLIPBOARD" })?,
            targets: atom(&connection, "TARGETS")?,
            incr: atom(&connection, "INCR")?,
            transfer: atom(&connection, "SMALLTALKAI_TRANSFER")?,
            connection,
            payloads: Vec::new(),
            transfers: Vec::new(),
            read: None,
            lost: false,
        })
    }

    fn transcript(&self, text: &str) -> Result<Vec<Payload>> {
        let latin = text
            .chars()
            .map(|c| u8::try_from(c as u32).unwrap_or(b'?'))
            .collect::<Vec<_>>();
        let mut payloads = vec![Payload {
            target: AtomEnum::STRING.into(),
            kind: AtomEnum::STRING.into(),
            format: 8,
            bytes: latin,
            text: true,
        }];
        for name in [
            "UTF8_STRING",
            "TEXT",
            "text/plain",
            "text/plain;charset=utf-8",
            "x-kde-passwordManagerHint",
            "x-smalltalkai-paste",
        ] {
            let target = atom(&self.connection, name)?;
            let text_format = !name.starts_with("x-");
            payloads.push(Payload {
                target,
                kind: target,
                format: 8,
                bytes: if text_format {
                    text.as_bytes()
                } else {
                    b"secret"
                }
                .to_vec(),
                text: text_format,
            });
        }
        Ok(payloads)
    }

    /// Offers `payloads`, or leaves the clipboard empty when there are none.
    fn offer(&mut self, payloads: Vec<Payload>) -> Result<()> {
        let window = if payloads.is_empty() { 0 } else { self.window };
        self.payloads = payloads;
        self.connection
            .set_selection_owner(window, self.selection, x11rb::CURRENT_TIME)?
            .check()?;
        ensure!(self.owner()? == window, "clipboard ownership failed");
        Ok(())
    }
    fn owner(&self) -> Result<u32> {
        let owner = self.connection.get_selection_owner(self.selection)?;
        Ok(owner.reply()?.owner)
    }

    /// Answers everything that has arrived, then waits for more.
    fn serve(&mut self, wait: Option<Duration>) -> Result<()> {
        self.transfers
            .retain(|t| t.touched.elapsed() < Duration::from_secs(5));
        let mut idle = true;
        while let Some(event) = self.connection.poll_for_event()? {
            idle = false;
            self.answer(event)?;
        }
        if idle {
            // An unfinished transfer has to be given up on time.
            let wait = if self.transfers.is_empty() {
                wait
            } else {
                Some(wait.unwrap_or(Duration::MAX).min(Duration::from_secs(1)))
            };
            wait::readable(&[self.connection.stream().as_fd()], wait);
        }
        Ok(())
    }

    fn answer(&mut self, event: Event) -> Result<()> {
        match event {
            Event::SelectionClear(event) if event.selection == self.selection => self.lost = true,
            Event::SelectionRequest(request) => {
                let property = if request.property == 0 {
                    request.target
                } else {
                    request.property
                };
                // Requestors can close while a transfer is in flight.
                let accepted = self.hand_over(&request, property).unwrap_or(false);
                let reply = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: request.time,
                    requestor: request.requestor,
                    selection: request.selection,
                    target: request.target,
                    property: if accepted { property } else { 0 },
                };
                let _ = self
                    .connection
                    .send_event(false, request.requestor, EventMask::NO_EVENT, reply)?
                    .check();
            }
            Event::PropertyNotify(event) if event.state == Property::DELETE => {
                let Some(index) = self
                    .transfers
                    .iter()
                    .position(|t| t.window == event.window && t.property == event.atom)
                else {
                    return Ok(());
                };
                let transfer = &mut self.transfers[index];
                let end = (transfer.offset + CHUNK).min(transfer.payload.bytes.len());
                let part = &transfer.payload.bytes[transfer.offset..end];
                let sent = put(
                    &self.connection,
                    transfer.window,
                    transfer.property,
                    &transfer.payload,
                    part,
                );
                if sent.is_err() || part.is_empty() {
                    let transfer = self.transfers.swap_remove(index);
                    if sent.is_ok() && transfer.payload.text {
                        self.read = Some(Instant::now());
                    }
                } else {
                    transfer.offset = end;
                    transfer.touched = Instant::now();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn hand_over(&mut self, request: &SelectionRequestEvent, property: Atom) -> Result<bool> {
        if request.target == self.targets {
            let mut targets = vec![self.targets];
            targets.extend(self.payloads.iter().map(|payload| payload.target));
            self.connection
                .change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    AtomEnum::ATOM,
                    &targets,
                )?
                .check()?;
            return Ok(true);
        }
        let Some(payload) = self.payloads.iter().find(|p| p.target == request.target) else {
            return Ok(false);
        };
        if payload.bytes.len() <= CHUNK {
            put(
                &self.connection,
                request.requestor,
                property,
                payload,
                &payload.bytes,
            )?;
            if payload.text {
                self.read = Some(Instant::now());
            }
            return Ok(true);
        }
        if self.transfers.len() >= 8 {
            return Ok(false);
        }
        self.connection
            .change_window_attributes(
                request.requestor,
                &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        self.connection
            .change_property32(
                PropMode::REPLACE,
                request.requestor,
                property,
                self.incr,
                &[payload.bytes.len() as u32],
            )?
            .check()?;
        self.transfers.push(Transfer {
            window: request.requestor,
            property,
            payload: payload.clone(),
            offset: 0,
            touched: Instant::now(),
        });
        Ok(true)
    }

    /// Everything the clipboard holds now, in every format that its owner hands over.
    fn backup(&self) -> Result<Vec<Payload>> {
        xfixes::query_version(&self.connection, 5, 0)?.reply()?;
        let watch = |mask| {
            xfixes::select_selection_input(&self.connection, self.window, self.selection, mask)
        };
        watch(SelectionEventMask::SET_SELECTION_OWNER)?.check()?;
        if self.owner()? == 0 {
            return Ok(Vec::new());
        }
        let Some(list) = self.fetch(self.targets)? else {
            return Ok(Vec::new());
        };
        // These are questions to the owner, not content.
        let mut skipped = vec![self.targets, AtomEnum::NONE.into()];
        for name in [
            "MULTIPLE",
            "TIMESTAMP",
            "SAVE_TARGETS",
            "DELETE",
            "INSERT_SELECTION",
            "INSERT_PROPERTY",
        ] {
            skipped.push(atom(&self.connection, name)?);
        }
        let mut payloads = Vec::new();
        let mut total = 0;
        for target in list.bytes.as_chunks().0 {
            let target = Atom::from_ne_bytes(*target);
            if skipped.contains(&target) {
                continue;
            }
            skipped.push(target);
            if let Some(payload) = self.fetch(target)? {
                total += payload.bytes.len();
                ensure!(total <= MAX_BACKUP, "clipboard backup exceeds the limit");
                payloads.push(payload);
            }
        }
        watch(SelectionEventMask::default())?.check()?;
        Ok(payloads)
    }

    fn fetch(&self, target: Atom) -> Result<Option<Payload>> {
        self.connection.convert_selection(
            self.window,
            self.selection,
            target,
            self.transfer,
            x11rb::CURRENT_TIME,
        )?;
        self.connection.flush()?;
        let answered = self.wait_for(|event| match event {
            Event::SelectionNotify(event) if event.target == target => Some(event.property != 0),
            _ => None,
        })?;
        if !answered {
            return Ok(None);
        }
        let mut payload = self.take(target)?;
        if payload.kind != self.incr {
            return Ok(Some(payload));
        }
        // Taking the announcement asked for the first part. An empty part ends the content.
        payload.bytes.clear();
        loop {
            self.wait_for(|event| match event {
                Event::PropertyNotify(event)
                    if event.atom == self.transfer && event.state == Property::NEW_VALUE =>
                {
                    Some(())
                }
                _ => None,
            })?;
            let part = self.take(target)?;
            if part.bytes.is_empty() {
                return Ok(Some(payload));
            }
            (payload.kind, payload.format) = (part.kind, part.format);
            payload.bytes.extend(part.bytes);
            ensure!(
                payload.bytes.len() <= MAX_BACKUP,
                "clipboard backup exceeds the limit"
            );
        }
    }
    fn take(&self, target: Atom) -> Result<Payload> {
        let value = self
            .connection
            .get_property(
                true,
                self.window,
                self.transfer,
                AtomEnum::ANY,
                0,
                (MAX_BACKUP / 4) as u32,
            )?
            .reply()?;
        Ok(Payload {
            target,
            kind: value.type_,
            format: value.format,
            bytes: value.value,
            text: false,
        })
    }
    fn wait_for<T>(&self, wanted: impl Fn(&Event) -> Option<T>) -> Result<T> {
        let deadline = Instant::now() + STALL_LIMIT;
        loop {
            while let Some(event) = self.connection.poll_for_event()? {
                if let Event::XfixesSelectionNotify(_) = event {
                    bail!("clipboard changed during backup; paste not started");
                }
                if let Some(found) = wanted(&event) {
                    return Ok(found);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            ensure!(
                !left.is_zero(),
                "clipboard backup stalled; original clipboard kept"
            );
            wait::readable(&[self.connection.stream().as_fd()], Some(left));
        }
    }
}

fn atom(connection: &RustConnection, name: &str) -> Result<Atom> {
    let atom = connection.intern_atom(false, name.as_bytes())?;
    Ok(atom.reply()?.atom)
}
fn put(
    connection: &RustConnection,
    window: u32,
    property: Atom,
    payload: &Payload,
    bytes: &[u8],
) -> Result<()> {
    let units = bytes.len() / (usize::from(payload.format.max(8)) / 8);
    connection
        .change_property(
            PropMode::REPLACE,
            window,
            property,
            payload.kind,
            payload.format.max(8),
            units as u32,
            bytes,
        )?
        .check()?;
    Ok(())
}

pub fn serve_x11(primary: bool) -> Result<()> {
    let mut text = String::new();
    std::io::stdin()
        .take(MAX_PAYLOAD as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_PAYLOAD {
        bail!("clipboard payload exceeds limit");
    }
    let mut owner = Owner::new(primary)?;
    owner.offer(owner.transcript(&text)?)?;
    while !owner.lost {
        owner.serve(None)?;
    }
    Ok(())
}

/// One paste, with the same conversation on stdin and stdout as `wayland_clipboard::serve`.
pub fn serve_paste(primary: bool) -> Result<()> {
    let mut lines = std::io::BufReader::new(std::io::stdin()).lines();
    let text: String = serde_json::from_str(&lines.next().context("no text to paste")??)?;
    ensure!(
        !text.is_empty() && text.len() <= MAX_PAYLOAD,
        "invalid clipboard transaction text"
    );
    let mut owner = Owner::new(primary)?;
    let original = owner.backup()?;
    owner.offer(owner.transcript(&text)?)?;
    // Clipboard managers, and GNOME itself, read every new copy at once. That is not the paste.
    let managed = Duration::from_millis(if primary { 20 } else { 80 });
    let started = Instant::now();
    while !owner.lost
        && started.elapsed() < managed
        && owner
            .read
            .is_none_or(|read| read.elapsed() < Duration::from_millis(20))
    {
        owner.serve(Some(Duration::from_millis(5)))?;
    }

    let (sender, commands) = mpsc::channel();
    std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
        let _ = sender.send("abort".into());
    });
    let mut output = std::io::stdout();
    let mut say = |word: &str| writeln!(output, "{word}").and_then(|()| output.flush());
    let mut failed = !owner.lost && say("ready").is_err();
    let prepared = Instant::now();
    let mut sent = None::<Instant>;
    loop {
        owner.serve(Some(Duration::from_millis(5)))?;
        if owner.lost {
            let _ = say("replaced");
            return Ok(());
        }
        while let Ok(command) = commands.try_recv() {
            match command.as_str() {
                "arm" => {
                    owner.read = None;
                    failed |= say("armed").is_err();
                }
                "sent" => sent = Some(Instant::now()),
                _ => failed = true,
            }
        }
        let pasted = sent.is_some_and(|sent| sent.elapsed() >= SETTLE)
            && owner.transfers.is_empty()
            && owner.read.is_some_and(|read| read.elapsed() >= SETTLE);
        let late = sent.map_or(prepared.elapsed() >= Duration::from_secs(60), |sent| {
            sent.elapsed() >= READ_LIMIT
        });
        if failed || late || pasted {
            failed |= !pasted;
            break;
        }
    }
    let empty = original.is_empty();
    owner.offer(original)?;
    let _ = say(if failed { "unread" } else { "restored" });
    while !empty && !owner.lost {
        owner.serve(None)?;
    }
    Ok(())
}
