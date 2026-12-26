//! Keyboard and pointer for compositors that offer the virtual-keyboard and virtual-pointer
//! protocols (Hyprland, Sway, niri, river, labwc, Wayfire, COSMIC and others), and the focused
//! window where they offer the foreign-toplevel protocol. Neither asks for a permission.
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashMap,
    io::Write,
    os::fd::AsFd,
    time::{Duration, Instant},
};
use wayland_client::{
    backend::ObjectId,
    delegate_noop,
    globals::{registry_queue_init, GlobalList, GlobalListContents},
    protocol::{
        wl_keyboard::KeymapFormat, wl_output, wl_pointer::ButtonState, wl_registry, wl_seat,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::{
    foreign_toplevel::v1::client::{
        zwlr_foreign_toplevel_handle_v1::{self as toplevel, ZwlrForeignToplevelHandleV1},
        zwlr_foreign_toplevel_manager_v1::{self as toplevels, ZwlrForeignToplevelManagerV1},
    },
    virtual_pointer::v1::client::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
        zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    },
};

/// The character keys of a US keyboard: XKB name, evdev code, plain and shifted character.
const KEYS: [(&str, u32, char, char); 48] = [
    ("TLDE", 41, '`', '~'),
    ("AE01", 2, '1', '!'),
    ("AE02", 3, '2', '@'),
    ("AE03", 4, '3', '#'),
    ("AE04", 5, '4', '$'),
    ("AE05", 6, '5', '%'),
    ("AE06", 7, '6', '^'),
    ("AE07", 8, '7', '&'),
    ("AE08", 9, '8', '*'),
    ("AE09", 10, '9', '('),
    ("AE10", 11, '0', ')'),
    ("AE11", 12, '-', '_'),
    ("AE12", 13, '=', '+'),
    ("AD01", 16, 'q', 'Q'),
    ("AD02", 17, 'w', 'W'),
    ("AD03", 18, 'e', 'E'),
    ("AD04", 19, 'r', 'R'),
    ("AD05", 20, 't', 'T'),
    ("AD06", 21, 'y', 'Y'),
    ("AD07", 22, 'u', 'U'),
    ("AD08", 23, 'i', 'I'),
    ("AD09", 24, 'o', 'O'),
    ("AD10", 25, 'p', 'P'),
    ("AD11", 26, '[', '{'),
    ("AD12", 27, ']', '}'),
    ("BKSL", 43, '\\', '|'),
    ("AC01", 30, 'a', 'A'),
    ("AC02", 31, 's', 'S'),
    ("AC03", 32, 'd', 'D'),
    ("AC04", 33, 'f', 'F'),
    ("AC05", 34, 'g', 'G'),
    ("AC06", 35, 'h', 'H'),
    ("AC07", 36, 'j', 'J'),
    ("AC08", 37, 'k', 'K'),
    ("AC09", 38, 'l', 'L'),
    ("AC10", 39, ';', ':'),
    ("AC11", 40, '\'', '"'),
    ("AB01", 44, 'z', 'Z'),
    ("AB02", 45, 'x', 'X'),
    ("AB03", 46, 'c', 'C'),
    ("AB04", 47, 'v', 'V'),
    ("AB05", 48, 'b', 'B'),
    ("AB06", 49, 'n', 'N'),
    ("AB07", 50, 'm', 'M'),
    ("AB08", 51, ',', '<'),
    ("AB09", 52, '.', '>'),
    ("AB10", 53, '/', '?'),
    ("SPCE", 57, ' ', ' '),
];
/// The space bar stays a space in every layout: some apps treat that key specially.
const FREE_KEYS: usize = KEYS.len() - 1;
/// XKB allows four layouts. The first is always US, so shortcuts and ASCII use real positions.
const EXTRA_LAYOUTS: usize = 3;
const EXTRA_CHARACTERS: usize = FREE_KEYS * 2 * EXTRA_LAYOUTS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stroke {
    pub code: u32,
    pub shift: bool,
    pub layout: u32,
}

/// Where one keyboard map holds each character.
pub(crate) struct Layout {
    extra: Vec<char>,
    strokes: HashMap<char, Stroke>,
}
impl Layout {
    /// A map with as many leading characters of `text` as fit, and how many bytes those are.
    pub(crate) fn for_text(text: &str) -> (Self, usize) {
        let mut strokes = HashMap::new();
        for (_, code, plain, shifted) in KEYS {
            for (ch, shift) in [(shifted, true), (plain, false)] {
                strokes.insert(
                    ch,
                    Stroke {
                        code,
                        shift,
                        layout: 0,
                    },
                );
            }
        }
        let mut extra = Vec::new();
        let mut covered = text.len();
        for (offset, ch) in text.char_indices() {
            if ch.is_control() || strokes.contains_key(&ch) {
                continue;
            }
            if extra.len() == EXTRA_CHARACTERS {
                covered = offset;
                break;
            }
            let slot = extra.len();
            strokes.insert(
                ch,
                Stroke {
                    code: KEYS[slot / 2 % FREE_KEYS].1,
                    shift: slot % 2 == 1,
                    layout: 1 + (slot / (FREE_KEYS * 2)) as u32,
                },
            );
            extra.push(ch);
        }
        (Self { extra, strokes }, covered)
    }
    pub(crate) fn stroke(&self, ch: char) -> Option<Stroke> {
        self.strokes.get(&ch).copied()
    }
    fn keymap(&self) -> String {
        let mut map = String::from(
            "xkb_keymap {\n\
             xkb_keycodes { include \"evdev+aliases(qwerty)\" };\n\
             xkb_types { include \"complete\" };\n\
             xkb_compat { include \"complete\" };\n\
             xkb_symbols { include \"pc+us+inet(evdev)\"\n",
        );
        for (index, characters) in self.extra.chunks(2).enumerate() {
            let name = KEYS[index % FREE_KEYS].0;
            let layout = 2 + index / FREE_KEYS;
            let first = u32::from(characters[0]);
            let second = characters.get(1).map_or(first, |ch| u32::from(*ch));
            map += &format!(
                "key <{name}> {{ type[Group{layout}]=\"TWO_LEVEL\", symbols[Group{layout}]=[U{first:04X}, U{second:04X}] }};\n"
            );
        }
        map + "};\n};\n"
    }
}

#[derive(Default)]
struct State {
    outputs: HashMap<ObjectId, OutputArea>,
    windows: HashMap<ObjectId, WindowState>,
    windows_finished: bool,
}
#[derive(Default, Clone, Copy)]
struct OutputArea {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
#[derive(Default, Clone)]
struct WindowState {
    app: String,
    active: bool,
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ZxdgOutputManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
impl Dispatch<ZxdgOutputV1, ()> for State {
    fn event(
        state: &mut Self,
        output: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let area = state.outputs.entry(output.id()).or_default();
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => (area.x, area.y) = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                (area.width, area.height) = (width, height)
            }
            _ => {}
        }
    }
}
impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: toplevels::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            toplevels::Event::Toplevel { toplevel } => {
                state.windows.insert(toplevel.id(), WindowState::default());
            }
            toplevels::Event::Finished => state.windows_finished = true,
            _ => {}
        }
    }
    wayland_client::event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        toplevels::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}
impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            toplevel::Event::AppId { app_id } => {
                state.windows.entry(handle.id()).or_default().app = app_id
            }
            toplevel::Event::State { state: values } => {
                state.windows.entry(handle.id()).or_default().active = values
                    .as_chunks()
                    .0
                    .iter()
                    .map(|value| u32::from_ne_bytes(*value))
                    .any(|value| value == toplevel::State::Activated as u32)
            }
            toplevel::Event::Closed => {
                state.windows.remove(&handle.id());
                handle.destroy();
            }
            _ => {}
        }
    }
}

struct Client {
    globals: GlobalList,
    queue: EventQueue<State>,
    state: State,
}
impl Client {
    fn connect() -> Result<Self> {
        let connection =
            Connection::connect_to_env().context("connecting to the Wayland desktop")?;
        let (globals, queue) = registry_queue_init(&connection)?;
        Ok(Self {
            globals,
            queue,
            state: State::default(),
        })
    }
    fn sync(&mut self) -> Result<()> {
        self.queue
            .roundtrip(&mut self.state)
            .context("the Wayland desktop disconnected")?;
        Ok(())
    }
    fn offers(&self, interface: &str) -> bool {
        self.globals
            .contents()
            .with_list(|list| list.iter().any(|global| global.interface == interface))
    }
}

pub(crate) struct WaylandInput {
    client: Client,
    keyboard: Option<Keyboard>,
    pointer: Option<ZwlrVirtualPointerV1>,
    outputs: Vec<ZxdgOutputV1>,
    clock: Instant,
}
struct Keyboard {
    manager: ZwpVirtualKeyboardManagerV1,
    seat: wl_seat::WlSeat,
    device: ZwpVirtualKeyboardV1,
    layout: Layout,
}
impl WaylandInput {
    /// `None` when this desktop has no such protocol, so another method is needed.
    pub(crate) fn connect(pointer: bool) -> Result<Option<Self>> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Ok(None);
        }
        let client = Client::connect()?;
        let interface = if pointer {
            ZwlrVirtualPointerManagerV1::interface().name
        } else {
            ZwpVirtualKeyboardManagerV1::interface().name
        };
        if !client.offers(interface) {
            return Ok(None);
        }
        let mut input = Self {
            client,
            keyboard: None,
            pointer: None,
            outputs: Vec::new(),
            clock: Instant::now(),
        };
        let handle = input.client.queue.handle();
        let globals = &input.client.globals;
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        if pointer {
            let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&handle, 1..=1, ())?;
            input.pointer = Some(manager.create_virtual_pointer(Some(&seat), &handle, ()));
            let areas: ZxdgOutputManagerV1 = globals.bind(&handle, 1..=3, ())?;
            let registry = globals.registry();
            input.outputs = globals.contents().with_list(|list| {
                list.iter()
                    .filter(|global| global.interface == wl_output::WlOutput::interface().name)
                    .map(|global| {
                        let output: wl_output::WlOutput =
                            registry.bind(global.name, global.version.min(2), &handle, ());
                        areas.get_xdg_output(&output, &handle, ())
                    })
                    .collect()
            });
            input.client.sync()?;
        } else {
            let manager: ZwpVirtualKeyboardManagerV1 = globals.bind(&handle, 1..=1, ())?;
            input.keyboard = Some(Keyboard {
                device: manager.create_virtual_keyboard(&seat, &handle, ()),
                layout: Layout::for_text("").0,
                manager,
                seat,
            });
            input.upload()?;
        }
        Ok(Some(input))
    }
    pub(crate) fn pump(&mut self) -> Result<()> {
        self.client.sync()
    }
    fn time(&self) -> u32 {
        self.clock.elapsed().as_millis() as u32
    }
    fn upload(&mut self) -> Result<()> {
        let keyboard = self.keyboard.as_ref().context("no virtual keyboard")?;
        let mut keymap = keyboard.layout.keymap().into_bytes();
        keymap.push(0);
        let file = nix::sys::memfd::memfd_create(
            c"smalltalkai-keymap",
            nix::sys::memfd::MFdFlags::MFD_CLOEXEC,
        )?;
        let mut file = std::fs::File::from(file);
        file.write_all(&keymap)?;
        keyboard.device.keymap(
            KeymapFormat::XkbV1 as u32,
            file.as_fd(),
            keymap.len() as u32,
        );
        self.client.sync()
    }
    /// Chromium and the many apps built on it read only the low half of a key's character, which
    /// turns an emoji into an unrelated symbol. Such text has to be pasted.
    pub(crate) fn can_type(text: &str) -> bool {
        text.chars().all(|ch| u32::from(ch) <= 0xFFFF)
    }
    /// Makes the leading characters of `text` typeable and returns how many bytes that covers.
    pub(crate) fn prepare_text(&mut self, text: &str) -> Result<usize> {
        let (layout, covered) = Layout::for_text(text);
        let keyboard = self.keyboard.as_mut().context("no virtual keyboard")?;
        // The compositor and the app both load a new map. Keep the one that already fits.
        if layout
            .extra
            .iter()
            .all(|ch| keyboard.layout.stroke(*ch).is_some())
        {
            return Ok(covered);
        }
        // Hyprland tells apps about the map of a new keyboard, but not about a new map on the
        // same keyboard: they would read these keys with the old one.
        let handle = self.client.queue.handle();
        let device = keyboard
            .manager
            .create_virtual_keyboard(&keyboard.seat, &handle, ());
        let previous = std::mem::replace(&mut keyboard.device, device);
        keyboard.layout = layout;
        let uploaded = self.upload();
        previous.destroy();
        uploaded?;
        Ok(covered)
    }
    /// Queued until the next `pump`.
    pub(crate) fn character(&mut self, ch: char) -> Result<()> {
        let keyboard = self.keyboard.as_ref().context("no virtual keyboard")?;
        let stroke = keyboard
            .layout
            .stroke(ch)
            .context("this character is not on the prepared keyboard")?;
        let (device, time) = (&keyboard.device, self.time());
        const SHIFT: u32 = 42;
        // Real keyboards press Shift as a key too. Some apps look at the key, not the state.
        if stroke.shift {
            device.key(time, SHIFT, 1);
        }
        device.modifiers(u32::from(stroke.shift), 0, 0, stroke.layout);
        device.key(time, stroke.code, 1);
        device.key(time, stroke.code, 0);
        if stroke.shift {
            device.key(time, SHIFT, 0);
        }
        device.modifiers(0, 0, 0, 0);
        Ok(())
    }
    /// One key, with the state of every modifier that `held` still holds.
    pub(crate) fn key(&mut self, code: u32, down: bool, held: &[u32]) -> Result<()> {
        let device = &self
            .keyboard
            .as_ref()
            .context("no virtual keyboard")?
            .device;
        device.key(self.time(), code, u32::from(down));
        device.modifiers(modifier_mask(held), 0, 0, 0);
        self.client.sync()
    }
    pub(crate) fn click(&mut self, x: i32, y: i32) -> Result<()> {
        self.client.sync()?;
        let areas: Vec<_> = self.client.state.outputs.values().copied().collect();
        ensure!(
            areas
                .iter()
                .any(|a| x >= a.x && y >= a.y && x < a.x + a.width && y < a.y + a.height),
            "click is outside every screen"
        );
        let left = areas.iter().map(|a| a.x).min().unwrap_or(0);
        let top = areas.iter().map(|a| a.y).min().unwrap_or(0);
        let right = areas.iter().map(|a| a.x + a.width).max().unwrap_or(0);
        let bottom = areas.iter().map(|a| a.y + a.height).max().unwrap_or(0);
        const LEFT_BUTTON: u32 = 0x110;
        let time = self.time();
        let pointer = self.pointer.as_ref().context("no virtual pointer")?;
        pointer.motion_absolute(
            time,
            (x - left) as u32,
            (y - top) as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        );
        pointer.frame();
        pointer.button(time, LEFT_BUTTON, ButtonState::Pressed);
        pointer.frame();
        self.client.sync()?;
        std::thread::sleep(Duration::from_millis(20));
        let pointer = self.pointer.as_ref().context("no virtual pointer")?;
        pointer.button(self.time(), LEFT_BUTTON, ButtonState::Released);
        pointer.frame();
        self.client.sync()
    }
}
impl Drop for WaylandInput {
    fn drop(&mut self) {
        if let Some(keyboard) = &self.keyboard {
            keyboard.device.modifiers(0, 0, 0, 0);
            keyboard.device.destroy();
        }
        if let Some(pointer) = &self.pointer {
            pointer.destroy();
        }
        for output in &self.outputs {
            output.destroy();
        }
        let _ = self.client.sync();
    }
}
fn modifier_mask(held: &[u32]) -> u32 {
    held.iter().fold(0, |mask, code| {
        mask | match code {
            42 | 54 => 1,
            29 | 97 => 1 << 2,
            56 | 100 => 1 << 3,
            125 | 126 => 1 << 6,
            _ => 0,
        }
    })
}

/// The window that has the keyboard, on compositors that tell apps about windows.
pub(crate) struct FocusedWindow {
    client: Client,
    _windows: ZwlrForeignToplevelManagerV1,
}
impl FocusedWindow {
    pub(crate) fn observe() -> Result<Option<Self>> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Ok(None);
        }
        let mut client = Client::connect()?;
        if !client.offers(ZwlrForeignToplevelManagerV1::interface().name) {
            return Ok(None);
        }
        let windows = client.globals.bind(&client.queue.handle(), 1..=3, ())?;
        // The first answer names the windows, the second describes them.
        client.sync()?;
        client.sync()?;
        Ok(Some(Self {
            client,
            _windows: windows,
        }))
    }
    pub(crate) fn current(&mut self) -> Result<Option<(ObjectId, String)>> {
        self.client.sync()?;
        ensure!(
            !self.client.state.windows_finished,
            "the desktop stopped reporting its windows"
        );
        Ok(self
            .client
            .state
            .windows
            .iter()
            .find(|(_, window)| window.active)
            .map(|(id, window)| (id.clone(), window.app.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_uses_real_key_positions_and_other_text_uses_extra_layouts() {
        let (layout, covered) = Layout::for_text("Hi, مرحبا 🙂\n");
        assert_eq!(covered, "Hi, مرحبا 🙂\n".len());
        assert_eq!(
            layout.stroke('H'),
            Some(Stroke {
                code: 35,
                shift: true,
                layout: 0
            })
        );
        assert_eq!(
            layout.stroke(' '),
            Some(Stroke {
                code: 57,
                shift: false,
                layout: 0
            })
        );
        for ch in "مرحبا🙂".chars() {
            assert_eq!(layout.stroke(ch).unwrap().layout, 1);
        }
        assert!(layout.keymap().contains("U1F642"));
        assert_eq!(layout.stroke('\n'), None);
    }

    #[test]
    fn no_two_characters_share_a_key_even_when_the_map_is_full() {
        let text: String = (0x4E00..0x4E00 + 400).filter_map(char::from_u32).collect();
        let (layout, covered) = Layout::for_text(&text);
        assert_eq!(text[..covered].chars().count(), EXTRA_CHARACTERS);
        let strokes: std::collections::HashSet<_> = text[..covered]
            .chars()
            .map(|ch| {
                layout
                    .stroke(ch)
                    .map(|s| (s.code, s.shift, s.layout))
                    .unwrap()
            })
            .collect();
        assert_eq!(strokes.len(), EXTRA_CHARACTERS);
        assert!(strokes
            .iter()
            .all(|(code, _, layout)| *code != 57 && *layout < 4));
        // The rest goes on a map of its own.
        assert_eq!(Layout::for_text(&text[covered..]).1, text.len() - covered);
    }

    #[test]
    fn emoji_are_left_to_paste_and_every_language_is_typed() {
        assert!(WaylandInput::can_type("Hi, مرحبا 你好 é €\n"));
        assert!(!WaylandInput::can_type("fine 🙂"));
    }

    #[test]
    fn held_modifiers_follow_the_standard_xkb_order() {
        assert_eq!(modifier_mask(&[29, 42, 47]), 0b101);
        assert_eq!(modifier_mask(&[125]), 64);
        assert_eq!(modifier_mask(&[]), 0);
    }
}
