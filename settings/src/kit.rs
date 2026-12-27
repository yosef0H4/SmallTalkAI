//! The classic controls every page is built from. Everything is drawn on whole pixels.
use crate::state::App;
use crate::still::{col, el, row, text};
use crate::words::{arabic, t};
use rune::{
    text_input, Align, Color, Cursor, Direction, Drag, El, Family, IntoTextStr, Key, KeyEvent,
    Live, OverscrollBehavior, Pixels, ScrollPos, ScrollSpec, Shape, Side, TextEdit, TextStyle, Tx,
};
use serde_json::Value;
use smalltalkai::common::colors::{self, Colors};
use smalltalkai::common::dictation_waveform;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub const fn hx(hex: u32) -> Color {
    const fn channel(v: u32) -> f32 {
        let x = v as f32 / 255.0;
        x * (x * (x * 0.305_306_02 + 0.682_171_1) + 0.012522878)
    }
    Color {
        r: channel((hex >> 16) & 255),
        g: channel((hex >> 8) & 255),
        b: channel(hex & 255),
        a: 1.0,
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub face: Color,
    pub hi: Color,
    pub lt: Color,
    pub sh: Color,
    pub dk: Color,
    pub field: Color,
    pub ink: Color,
    pub off: Color,
    pub blue: Color,
    pub thumb: Color,
    /// Behind the navigation of a phone.
    pub bar: Color,
    pub dark: bool,
}
const fn theme_of(colors: Colors, bar: u32, dark: bool) -> Theme {
    Theme {
        face: hx(colors.face),
        hi: hx(colors.hi),
        lt: hx(colors.lt),
        sh: hx(colors.sh),
        dk: hx(colors.dk),
        field: hx(colors.field),
        ink: hx(colors.ink),
        off: hx(colors.off),
        blue: hx(colors.blue),
        thumb: hx(colors.thumb),
        bar: hx(bar),
        dark,
    }
}
pub const LIGHT: Theme = theme_of(colors::LIGHT, 0xB2ADA8, false);
pub const DARK: Theme = theme_of(colors::DARK, 0x22212C, true);
pub const OLED: Theme = theme_of(colors::OLED, 0x000000, true);
pub const WHITE: Color = hx(colors::ON_BLUE);

thread_local! {
    static NARROW: Cell<bool> = const { Cell::new(false) };
    static ROOM: Cell<f32> = const { Cell::new(0.0) };
    static THEME: Cell<Theme> = const { Cell::new(LIGHT) };
    static POPUP: RefCell<Option<El>> = const { RefCell::new(None) };
    static ART: RefCell<HashMap<String, Pixels>> = RefCell::new(HashMap::new());
}
/// Whether the window is as narrow as a phone.
pub fn narrow() -> bool {
    NARROW.with(Cell::get)
}
pub fn set_narrow(on: bool) {
    NARROW.with(|cell| cell.set(on));
}
/// The height of the window being drawn. A list cannot be taller.
pub fn set_room(height: f32) {
    ROOM.with(|cell| cell.set(height));
}
pub fn room() -> f32 {
    ROOM.with(Cell::get)
}
/// How tall fields and buttons are: enough for a finger on a phone.
pub fn tall(height: f32) -> f32 {
    if crate::platform::phone() {
        height + 12.0
    } else {
        height
    }
}
pub fn theme() -> Theme {
    THEME.with(Cell::get)
}
pub fn set_theme(theme: Theme) {
    THEME.with(|cell| cell.set(theme));
}
pub fn take_popup() -> Option<El> {
    POPUP.with(|popup| popup.borrow_mut().take())
}

macro_rules! art {
    ($($name:literal)*) => { &[$(($name, include_bytes!(concat!("../../assets/ui/", $name, ".png")))),*] };
}
static FILES: &[(&str, &[u8])] = art![
    "app16" "bar" "book" "book-s" "bulb" "chip" "chip-s" "cleanup" "clip" "computer" "computer-s" "copy16" "disk16"
    "down16" "folder16" "general" "general-s" "halt16" "headset" "hourglass" "info" "keys" "lock" "log" "mic" "mic-s" "mic16"
    "network" "palette" "place" "play16" "rec16" "screen" "screen-s" "screen16" "shield" "small" "sound16" "speaker" "speaker-s" "star16" "stop16"
    "subs" "subs-s" "term16" "trash" "wand"
];
/// On dark backgrounds the darkest ink of an icon is lifted so its outline stays visible.
pub fn icon(name: &str, size: f32) -> El {
    let night = theme().dark && name != "small";
    let pixels = ART.with(|art| {
        art.borrow_mut()
            .entry(format!("{name}{night}"))
            .or_insert_with(|| {
                let file = FILES
                    .iter()
                    .find(|file| file.0 == name)
                    .expect("known icon")
                    .1;
                let image = image::load_from_memory(file)
                    .expect("valid icon")
                    .to_rgba8();
                let (w, h) = image.dimensions();
                let mut bytes = image.into_raw();
                if night {
                    for pixel in bytes.as_chunks_mut::<4>().0 {
                        match pixel[..3] {
                            [0x17, 0x16, 0x1F] => pixel[..3].copy_from_slice(&[0x8E, 0x8B, 0x9A]),
                            [0x22, 0x50, 0x8A] => pixel[..3].copy_from_slice(&[0x3B, 0x7A, 0xB8]),
                            _ => {}
                        }
                    }
                }
                Pixels::from_rgba(w, h, bytes)
            })
            .clone()
    });
    el().size(size, size).shrink_by(0.0).pixels(&pixels)
}

pub fn font(bold: bool) -> TextStyle {
    TextStyle::new(
        if narrow() { 15.0 } else { 13.0 },
        if bold { 700.0 } else { 400.0 },
    )
    .family(Family::Sans)
}
/// For the names under the pictures on a phone.
pub fn small_font() -> TextStyle {
    TextStyle::new(12.5, 400.0).family(Family::Sans)
}
/// One line of text, cut with "…" where it does not fit.
pub fn line(words: impl IntoTextStr, color: Color) -> El {
    text(words)
        .font(font(false))
        .color(color)
        .truncate()
        .min_w(0.0)
}
pub fn bold(words: impl IntoTextStr, color: Color) -> El {
    text(words)
        .font(font(true))
        .color(color)
        .truncate()
        .min_w(0.0)
}
/// Text that wraps.
pub fn note(words: impl IntoTextStr) -> El {
    text(words)
        .font(font(false))
        .color(theme().ink)
        .wrap()
        .w_full()
}
pub fn faint(words: impl IntoTextStr) -> El {
    text(words)
        .font(font(false))
        .color(theme().off)
        .wrap()
        .w_full()
}
fn ink(on: bool) -> Color {
    if on {
        theme().ink
    } else {
        theme().off
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    Raised,
    Pressed,
    Sunken,
    Thin,
}
/// A two-line bevel that fills its parent.
pub fn bevel(edge: Edge, fill: Color) -> El {
    let th = theme();
    let (outer, inner) = match edge {
        Edge::Raised => ((th.hi, th.dk), (th.lt, th.sh)),
        Edge::Pressed => ((th.dk, th.hi), (th.sh, th.lt)),
        Edge::Sunken => ((th.sh, th.hi), (th.dk, th.lt)),
        Edge::Thin => ((th.sh, th.hi), (fill, fill)),
    };
    under(move |w, h| {
        Shape::new()
            .rect([0.0, 0.0, w, h], outer.1)
            .rect([0.0, 0.0, w - 1.0, h - 1.0], outer.0)
            .rect([1.0, 1.0, w - 2.0, h - 2.0], inner.1)
            .rect([1.0, 1.0, w - 3.0, h - 3.0], inner.0)
            .rect([2.0, 2.0, w - 4.0, h - 4.0], fill)
    })
}
/// A drawing behind the rest of its parent.
fn under(draw: impl Fn(f32, f32) -> Shape + 'static) -> El {
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .shape_with(move |[w, h], _| draw(w, h))
}
pub fn dots(shape: Shape, [x, y, w, h]: [f32; 4], color: Color) -> Shape {
    let mut shape = shape;
    let mut at = 0.0;
    while at < w {
        shape = shape
            .rect([x + at, y, 1.0, 1.0], color)
            .rect([x + at, y + h - 1.0, 1.0, 1.0], color);
        at += 2.0;
    }
    at = 0.0;
    while at < h {
        shape = shape
            .rect([x, y + at, 1.0, 1.0], color)
            .rect([x + w - 1.0, y + at, 1.0, 1.0], color);
        at += 2.0;
    }
    shape
}

pub type Bits = &'static [&'static str];
pub const DOWN: Bits = &["#######", ".#####.", "..###..", "...#..."];
pub const UP: Bits = &["...#...", "..###..", ".#####.", "#######"];
const DOWN_SMALL: Bits = &["#####", ".###.", "..#.."];
const UP_SMALL: Bits = &["..#..", ".###.", "#####"];
const TICK: Bits = &[
    "........#",
    ".......##",
    "#.....###",
    "##...###.",
    "###.###..",
    ".#####...",
    "..###....",
    "...#.....",
];
pub const CLOSE: Bits = &[
    "##....##", ".##..##.", "..####..", "...##...", "..####..", ".##..##.", "##....##",
];
pub const MIN: Bits = &[
    "........", "........", "........", "........", "........", "######..", "######..",
];
pub const MAX: Bits = &[
    "#########",
    "#########",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#########",
];
const RADIO: [Bits; 4] = [
    &[
        "............",
        "....####....",
        "..########..",
        "..########..",
        ".##########.",
        ".##########.",
        ".##########.",
        ".##########.",
        "..########..",
        "..########..",
        "....####....",
        "............",
    ],
    &[
        "....####....",
        "..##....##..",
        ".#..........",
        ".#..........",
        "#...........",
        "#...........",
        "#...........",
        "#...........",
        ".#..........",
        ".#..........",
    ],
    &[
        "............",
        "....####....",
        "..##....##..",
        "..#.........",
        ".#..........",
        ".#..........",
        ".#..........",
        ".#..........",
        "..#.........",
    ],
    &[
        "............",
        "............",
        "..........#.",
        "..........#.",
        "...........#",
        "...........#",
        "...........#",
        "...........#",
        "..........#.",
        "..........#.",
        "..##....##..",
        "....####....",
    ],
];
fn bits(shape: Shape, x: f32, y: f32, rows: Bits, color: Color) -> Shape {
    let mut shape = shape;
    for (j, cells) in rows.iter().enumerate() {
        let cells = cells.as_bytes();
        let mut i = 0;
        while i < cells.len() {
            let start = i;
            while i < cells.len() && cells[i] == b'#' {
                i += 1;
            }
            if i > start {
                shape = shape.rect(
                    [x + start as f32, y + j as f32, (i - start) as f32, 1.0],
                    color,
                );
            }
            i += 1;
        }
    }
    shape
}
/// A small drawing made of whole pixels, as an element.
pub fn glyph(rows: Bits, color: Color) -> El {
    el().size(rows[0].len() as f32, rows.len() as f32)
        .shrink_by(0.0)
        .shape_with(move |_, _| bits(Shape::new(), 0.0, 0.0, rows, color))
}

/// A window whose buttons look pressed while they are held.
pub trait Press: 'static {
    fn down(&mut self) -> &mut Option<String>;
    fn held(&self) -> Option<&str>;
}
impl Press for App {
    fn down(&mut self) -> &mut Option<String> {
        &mut self.down
    }
    fn held(&self) -> Option<&str> {
        self.down.as_deref()
    }
}
/// Makes `body` press like a button.
fn pressable<S: Press>(
    id: &str,
    name: &str,
    body: El,
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let held = id.to_owned();
    body.key(id.to_owned())
        .role("button")
        .label(name.to_owned())
        .focusable(true)
        .on_pressing_change(move |s: &mut S, down, _: &mut Tx| {
            *s.down() = down.then(|| held.clone())
        })
        .on_press(move |s: &mut S, tx: &mut Tx| f(s, tx))
}
pub fn button<S: Press>(
    s: &S,
    id: &str,
    name: &str,
    art: &str,
    on: bool,
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let down = on && s.held() == Some(id);
    let mut face = row()
        .h(tall(26.0))
        .min_w(76.0)
        .shrink_by(0.0)
        .px(12.0)
        .gap(6.0)
        .center()
        .child(bevel(
            if down { Edge::Pressed } else { Edge::Raised },
            th.face,
        ));
    if down {
        face = face.pt(1.0).pl(13.0).pr(11.0).child(under(move |w, h| {
            dots(Shape::new(), [4.0, 4.0, w - 8.0, h - 8.0], th.ink)
        }));
    }
    if !art.is_empty() {
        face = face.child(icon(art, 16.0));
    }
    face = face.child(line(name, ink(on)));
    if on {
        pressable(id, name, face.focus_ring(1.0, -4.0, th.ink), f)
    } else {
        face.disabled(true)
    }
}
/// The low button in the line around a group.
pub fn low_button<S: Press>(
    s: &S,
    id: &str,
    (words, name): (&str, &str),
    on: bool,
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let down = on && s.held() == Some(id);
    let face = row()
        .h(tall(20.0))
        .px(if narrow() { 14.0 } else { 10.0 })
        .shrink_by(0.0)
        .center()
        .child(bevel(
            if down { Edge::Pressed } else { Edge::Raised },
            th.face,
        ))
        .child(line(words, ink(on)));
    if on {
        pressable(id, name, face.focus_ring(1.0, -4.0, th.ink), f)
    } else {
        face.role("button").label(name.to_owned()).disabled(true)
    }
}
/// The square buttons of title bars and number boxes.
pub fn tiny<S: Press>(
    s: &S,
    id: &str,
    name: &str,
    (w, h): (f32, f32),
    art: Bits,
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let down = s.held() == Some(id);
    let face = row()
        .size(w, h)
        .shrink_by(0.0)
        .center()
        .no_window_drag()
        .child(bevel(
            if down { Edge::Pressed } else { Edge::Raised },
            th.face,
        ));
    let face = if down { face.pt(1.0).pl(1.0) } else { face };
    pressable(id, name, face.child(glyph(art, th.ink)), f).focusable(false)
}

/// A key of the keyboard, with its icon or else `words` on it. The chosen one is pressed in and blue.
pub fn keycap<S: Press>(
    s: &S,
    id: &str,
    (words, name): (&str, &str),
    art: Option<&'static rune::Icon>,
    (wide, on): (bool, bool),
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let down = on || s.held() == Some(id);
    let color = if on { WHITE } else { th.ink };
    let mut face = row()
        .h(42.0)
        .w(if wide { 118.0 } else { 46.0 })
        .shrink_by(0.0)
        .gap(6.0)
        .center()
        .child(bevel(
            if down { Edge::Pressed } else { Edge::Raised },
            if on {
                th.blue
            } else if wide {
                th.lt
            } else {
                th.face
            },
        ));
    if let Some(art) = art {
        face = face.child(rune::icon(art, 22.0).color(color).shrink_by(0.0));
    }
    if art.is_none() || wide {
        face = face.child(line(words, color));
    }
    pressable(id, name, face.focus_ring(1.0, -4.0, color), f).a11y_selected(on)
}

/// An etched box with its name in the line, and an optional picture beside the contents.
pub fn group(name: &str, art: &str, body: impl IntoIterator<Item = El>) -> El {
    titled(name, art, None, body)
}
/// A group with a small button at the end of its line.
pub fn titled(name: &str, art: &str, button: Option<El>, body: impl IntoIterator<Item = El>) -> El {
    let th = theme();
    let head = if button.is_some() { tall(20.0) } else { 17.0 };
    let mut inside = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(14.0)
        .pt(6.0)
        .pb(14.0)
        .gap(16.0)
        .items_stretch();
    if !art.is_empty() && !narrow() {
        inside = inside.child(icon(art, 32.0));
    }
    col()
        .w_full()
        .shrink_by(0.0)
        .child(under(move |w, h| {
            let mut shape = Shape::new();
            let middle = (head / 2.0).floor();
            let (top, height) = (middle, h - middle);
            for (o, c) in [(1.0, th.hi), (0.0, th.sh)] {
                shape = shape
                    .rect([o, top + o, w - 1.0, 1.0], c)
                    .rect([o, top + o, 1.0, height - 1.0], c)
                    .rect([o, top + height - 2.0 + o, w - 1.0, 1.0], c)
                    .rect([w - 2.0 + o, top + o, 1.0, height - 1.0], c);
            }
            shape
        }))
        .child(
            row()
                .w_full()
                .h(head)
                .px(8.0)
                .shrink_by(0.0)
                .items_center()
                .child(row().px(4.0).fill(th.face).child(line(name, th.ink)))
                .child(el().grow(1.0))
                .children(button),
        )
        .child(inside.child(col().grow(1.0).min_w(0.0).gap(8.0).children(body)))
}
/// A name in front of its control. Names line up because they share one width.
pub fn labeled(name: &str, on: bool, control: El) -> El {
    if narrow() {
        return col()
            .w_full()
            .gap(4.0)
            .child(line(name, ink(on)))
            .child(row().w_full().child(control));
    }
    row()
        .w_full()
        .min_h(24.0)
        .gap(10.0)
        .items_center()
        .child(
            text(name)
                .font(font(false))
                .color(ink(on))
                .wrap()
                .w(126.0)
                .shrink_by(0.0),
        )
        .child(control)
}
pub fn bar(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .shrink_by(0.0)
        .children(children)
        .flex_wrap()
}

pub fn check(
    id: &str,
    name: &str,
    value: bool,
    on: bool,
    f: impl Fn(&mut App, bool, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let color = ink(on);
    let fill = if on { th.field } else { th.face };
    // Beside the first line, or in the middle of what a finger can press.
    let touch = crate::platform::phone();
    let mut square = el()
        .size(15.0, 15.0)
        .shrink_by(0.0)
        .mt(if touch { 0.0 } else { 2.0 })
        .child(bevel(Edge::Sunken, fill));
    if value {
        square = square.child(under(move |_, _| bits(Shape::new(), 3.0, 3.0, TICK, color)));
    }
    let face = row()
        .key(id.to_owned())
        .gap(7.0)
        .min_h(tall(20.0))
        .child(square)
        .child(
            text(name)
                .font(font(false))
                .color(color)
                .wrap()
                .min_w(0.0)
                .shrink()
                .pt(1.0),
        )
        .max_w_full()
        .role("checkbox")
        .label(name.to_owned())
        .a11y_selected(value);
    let face = if touch {
        face.items_center()
    } else {
        face.items_start()
    };
    if !on {
        return face.disabled(true);
    }
    face.focusable(true)
        .focus_ring(1.0, 1.0, th.off)
        .on_press(move |s: &mut App, tx: &mut Tx| f(s, !value, tx))
}
pub fn radio<S: Press>(
    _: &S,
    id: &str,
    name: &str,
    value: bool,
    f: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let dot = el()
        .size(12.0, 12.0)
        .shrink_by(0.0)
        .shape_with(move |_, _| {
            let mut shape = Shape::new();
            for (rows, color) in RADIO.iter().zip([th.field, th.sh, th.dk, th.hi]) {
                shape = bits(shape, 0.0, 0.0, rows, color);
            }
            if value {
                shape = bits(shape, 4.0, 4.0, &[".##.", "####", "####", ".##."], th.ink);
            }
            shape
        });
    row()
        .key(id.to_owned())
        .gap(7.0)
        .items_center()
        .h(tall(20.0))
        .child(dot)
        .child(line(name, th.ink))
        .role("radio")
        .label(name.to_owned())
        .a11y_selected(value)
        .focusable(true)
        .focus_ring(1.0, 1.0, th.off)
        .on_press(move |s: &mut S, tx: &mut Tx| f(s, tx))
}

/// Keeps the text of field `id` equal to `value` unless someone is typing in it.
fn sync(s: &App, id: &str, value: &str) {
    let mut edits = s.edits.borrow_mut();
    match edits.get_mut(id) {
        Some(edit) if s.typing.as_deref() != Some(id) && edit.text != value => {
            edit.replace_text(value)
        }
        Some(_) => {}
        None => {
            edits.insert(id.to_owned(), TextEdit::new(value));
        }
    }
}
type Commit = Rc<dyn Fn(&mut App, String, &mut Tx)>;
fn input(s: &App, id: &str, name: &str, on: bool, lines: bool, live: bool, commit: Commit) -> El {
    let edits = s.edits.borrow();
    let (own, focus, leave, change) =
        (id.to_owned(), id.to_owned(), commit.clone(), commit.clone());
    let (enter, change_id) = (id.to_owned(), id.to_owned());
    let mut field = text_input(&edits[id], font(false))
        .key(id.to_owned())
        .label(name.to_owned())
        .color(ink(on))
        .grow(1.0)
        .min_w(0.0)
        .w_full();
    if !on {
        return field.read_only(true).focusable(false);
    }
    if !lines {
        field = field
            .single_line()
            .on_submit(move |s: &mut App, tx: &mut Tx| {
                let value = s.edit(&enter).text.clone();
                commit(s, value, tx);
            });
    } else {
        field = field.on_submit(move |s: &mut App, _: &mut Tx| s.edit(&enter).insert("\n"));
    }
    field = field
        .on_edit(move |s: &mut App| s.edit(&own))
        .on_focus_change(move |s: &mut App, on, tx: &mut Tx| {
            if on {
                s.typing = Some(focus.clone());
            } else if s.typing.as_deref() == Some(&*focus) {
                let value = s.edit(&focus).text.clone();
                leave(s, value, tx);
                s.typing = None;
            }
        });
    if live {
        field = field.on_input_change(move |s: &mut App, tx: &mut Tx| {
            let value = s.edit(&change_id).text.clone();
            change(s, value, tx);
        });
    }
    field
}
/// A text field. The value is saved when you leave it or press Enter.
pub fn field(
    s: &App,
    id: &str,
    name: &str,
    value: &str,
    on: bool,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    sync(s, id, value);
    let f: Commit = Rc::new(f);
    let before = value.to_owned();
    let commit: Commit = Rc::new(move |s, value, tx| {
        if value != before {
            f(s, value, tx);
        }
    });
    boxed(on).child(input(s, id, name, on, false, false, commit))
}
/// A field that reports every key press, for searching.
pub fn live_field(
    s: &App,
    id: &str,
    hint: &str,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    if !s.edits.borrow().contains_key(id) {
        sync(s, id, "");
    }
    boxed(true)
        .child(input(s, id, hint, true, false, true, Rc::new(f)).placeholder(hint, theme().off))
}
fn boxed(on: bool) -> El {
    let th = theme();
    row()
        .h(tall(24.0))
        .grow(1.0)
        .min_w(0.0)
        .px(7.0)
        .items_center()
        .cursor(Cursor::Text)
        .child(bevel(Edge::Sunken, if on { th.field } else { th.face }))
}
/// A key or password. What you type goes to the system's safe storage, never into the settings file.
pub fn secret(s: &App, id: &str, name: &str, saved: bool) -> El {
    let own = id.to_owned();
    s.secrets.borrow_mut().entry(id.to_owned()).or_default();
    let secrets = s.secrets.borrow();
    let hint = if saved {
        "••••••••••••••••"
    } else {
        ""
    };
    boxed(true).child(
        rune::secret_input(&secrets[id], font(false))
            .key(id.to_owned())
            .label(name.to_owned())
            .color(theme().ink)
            .grow(1.0)
            .min_w(0.0)
            .single_line()
            .placeholder(hint, theme().off)
            .on_secret_edit(move |s: &mut App| s.secrets.get_mut().entry(own.clone()).or_default()),
    )
}
/// Several lines of text with a scroll bar.
pub fn area(
    s: &App,
    id: &str,
    name: &str,
    value: &str,
    live: bool,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    area_with(s, (id, name), value, live, |field| field, f)
}
/// An area whose text field gets something more from `dress`.
pub fn area_with(
    s: &App,
    (id, name): (&str, &str),
    value: &str,
    live: bool,
    dress: impl FnOnce(El) -> El,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    sync(s, id, value);
    let commit: Commit = Rc::new(f);
    let scroll = format!("{id}:scroll");
    row()
        .w_full()
        .padding(2.0)
        .min_h(0.0)
        .child(bevel(Edge::Sunken, theme().field))
        .child(
            scrolled(&scroll)
                .overscroll_behavior(OverscrollBehavior::Auto)
                .cursor(Cursor::Text)
                .child(
                    // All of the box takes a press, not only the line that has text.
                    col()
                        .w_full()
                        .min_h_frac(1.0)
                        .px(6.0)
                        .py(4.0)
                        .child(dress(input(s, id, name, true, true, live, commit))),
                ),
        )
        .child(scrollbar(s, &scroll))
}

fn scrolled(id: &str) -> El {
    let own = id.to_owned();
    col()
        .key(id.to_owned())
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .scroll(ScrollSpec::default())
        .overscroll_behavior(OverscrollBehavior::None)
        .on_scroll_offset_state(move |s: &mut App, at: ScrollPos, tx: &mut Tx| {
            let max = at.max[1].max(0.0);
            let now = [at.offset[1].clamp(0.0, max), max, at.viewport[1]];
            let before = s.scroll.insert(own.clone(), now).unwrap_or_default();
            thumb_at(s, &own).set(thumb_place(now));
            // Only the thumb moves while scrolling. Building the page again each time is slow.
            if before[1..] == now[1..] {
                tx.live_only();
            }
        })
}
const ARROW: f32 = 16.0;
/// How long the thumb of a scroll bar is on a track of length `h`.
fn thumb_length(h: f32, [_, max, view]: [f32; 3]) -> f32 {
    (h * view / (view + max).max(1.0)).max(18.0).min(h).round()
}
/// Where the thumb is drawn on its track.
fn thumb_place(at: [f32; 3]) -> [f32; 4] {
    let [offset, max, view] = at;
    let h = (view - 2.0 * ARROW).max(0.0);
    let thumb = thumb_length(h, at);
    let y = if max > 0.5 {
        ((h - thumb) * offset / max).round()
    } else {
        0.0
    };
    [0.0, y, ARROW, thumb]
}
fn thumb_at(s: &App, id: &str) -> Live<[f32; 4]> {
    s.thumbs
        .borrow_mut()
        .entry(id.to_owned())
        .or_insert_with(|| Live::new([0.0; 4]))
        .clone()
}
/// Contents that scroll when the window is too small for them.
pub fn scroller(s: &App, id: &str, child: El) -> El {
    scroll_area(s, id, child).grow(1.0)
}
/// The same, but no taller than its contents. `grow` would start it from no height at all.
fn scroll_area(s: &App, id: &str, child: El) -> El {
    let needed = s.scroll.get(id).is_some_and(|at| at[1] > 0.5);
    let body = row().w_full().min_h(0.0).child(scrolled(id).child(child));
    if needed {
        body.gap(6.0).child(scrollbar(s, id))
    } else {
        body
    }
}
fn scrollbar(s: &App, id: &str) -> El {
    let th = theme();
    let at = s.scroll.get(id).copied().unwrap_or_default();
    let on = at[1] > 0.5;
    let step = |name: &str, art: Bits, by: f32| {
        let (id, key) = (id.to_owned(), format!("{id}:{name}"));
        tiny(
            s,
            &key,
            name,
            (16.0, 16.0),
            art,
            move |s: &mut App, tx: &mut Tx| {
                let [now, max, _] = s.scroll.get(&id).copied().unwrap_or_default();
                tx.scroll_to_instant(id.clone(), 0.0, (now + by).clamp(0.0, max));
            },
        )
    };
    let own = id.to_owned();
    let track = el()
        .key(format!("{id}:track"))
        .w(16.0)
        .grow(1.0)
        .min_h(0.0)
        .shape_with(move |[w, h], scale| {
            // The 50% pattern Windows 95 used for scroll tracks.
            let mut shape = Shape::new().rect([0.0, 0.0, w, h], th.face);
            let light = if th.dark { th.sh } else { th.hi };
            let dot = if scale >= 1.5 {
                1.0
            } else {
                1.0 / scale.max(1.0)
            };
            let mut y = 0.0;
            while y < h {
                let mut x = if (y / dot) as i32 % 2 == 0 { 0.0 } else { dot };
                while x < w {
                    shape = shape.rect([x, y, dot, dot], light);
                    x += 2.0 * dot;
                }
                y += dot;
            }
            shape
        })
        .children(on.then(|| {
            let place = thumb_place(at);
            let live = thumb_at(s, id);
            live.set(place);
            el().absolute(0.0, 0.0)
                .size(place[2], place[3])
                .live_rect(&live)
                .child(bevel(Edge::Raised, th.face))
        }))
        .on_drag(move |s: &mut App, drag: &mut Drag, tx: &mut Tx| {
            let at = s.scroll.get(&own).copied().unwrap_or_default();
            let [now, max, _] = at;
            if max <= 0.5 {
                return;
            }
            let thumb = thumb_length(drag.h, at);
            let room = (drag.h - thumb).max(1.0);
            if drag.phase == rune::Phase::Down {
                let top = room * now / max;
                let held = drag.y - top;
                drag.data = if (0.0..=thumb).contains(&held) {
                    held
                } else {
                    thumb / 2.0
                };
            }
            tx.scroll_to_instant(
                own.clone(),
                0.0,
                ((drag.y - drag.data) / room * max).clamp(0.0, max),
            );
        });
    col()
        .w(16.0)
        .shrink_by(0.0)
        .h_full()
        .child(step("up", UP, -44.0))
        .child(track)
        .child(step("down", DOWN, 44.0))
}

#[derive(Clone)]
pub struct Choice {
    pub value: Value,
    pub name: String,
    /// More words the search finds this by.
    pub also: String,
}
pub fn choice(value: impl Into<Value>, name: impl Into<String>) -> Choice {
    Choice {
        value: value.into(),
        name: name.into(),
        also: String::new(),
    }
}
/// A drop-down list. Long lists get a search field.
pub fn combo(
    s: &App,
    id: &str,
    name: &str,
    current: &Value,
    choices: Vec<Choice>,
    on: bool,
    f: impl Fn(&mut App, Value, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let on = on && !choices.is_empty();
    let shown = choices
        .iter()
        .find(|choice| choice.value == *current)
        .map_or_else(
            || current.as_str().unwrap_or_default().to_owned(),
            |choice| choice.name.clone(),
        );
    let open = on && s.open.as_deref() == Some(id);
    #[cfg(all(windows, feature = "look"))]
    if on {
        crate::window_check::list(id);
    }
    let face = row()
        .key(id.to_owned())
        .h(tall(24.0))
        .grow(1.0)
        .min_w(60.0)
        .pl(7.0)
        .pr(2.0)
        .gap(6.0)
        .items_center()
        .child(bevel(Edge::Sunken, if on { th.field } else { th.face }))
        .child(line(shown, ink(on)).grow(1.0))
        .child(
            row()
                .size(18.0, tall(20.0))
                .shrink_by(0.0)
                .center()
                .child(bevel(
                    if open { Edge::Pressed } else { Edge::Raised },
                    th.face,
                ))
                .child(glyph(DOWN, ink(on))),
        )
        .role("combobox")
        .label(name.to_owned());
    if !on {
        return face.disabled(true);
    }
    if open {
        popup(s, id, current, choices, Rc::new(f));
    }
    let own = id.to_owned();
    face.focusable(true)
        .focus_ring(1.0, -3.0, th.off)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            // Pressing the field of an open list already closed its window.
            let closed = s.list_closed.take().is_some_and(|(id, at)| {
                id == own && at.elapsed() < std::time::Duration::from_millis(300)
            });
            s.open = if closed || s.open.as_deref() == Some(&*own) {
                None
            } else {
                Some(own.clone())
            };
            s.lit = None;
            s.edit("popup:find").replace_text("");
            if s.open.is_some() {
                tx.focus_when_shown("popup", false);
            }
        })
}
fn popup(
    s: &App,
    id: &str,
    current: &Value,
    choices: Vec<Choice>,
    f: Rc<dyn Fn(&mut App, Value, &mut Tx)>,
) {
    let th = theme();
    let search = choices.len() > 9;
    let query = s
        .edits
        .borrow()
        .get("popup:find")
        .map(|edit| edit.text.clone())
        .unwrap_or_default();
    let found: Vec<Choice> = choices
        .into_iter()
        .filter(|choice| crate::words::matches(&query, &format!("{} {}", choice.name, choice.also)))
        .collect();
    let lit = s
        .lit
        .or_else(|| found.iter().position(|choice| choice.value == *current))
        .unwrap_or(0)
        .min(found.len().saturating_sub(1));
    let pick = {
        let (owner, f) = (id.to_owned(), f);
        Rc::new(move |s: &mut App, value: Value, tx: &mut Tx| {
            s.open = None;
            f(s, value, tx);
            tx.focus(owner.clone(), false);
        })
    };
    let rows = found.iter().enumerate().map(|(i, choice)| {
        let (value, pick, active) = (choice.value.clone(), pick.clone(), i == lit);
        option_row(&format!("popup:{i}"), &choice.name, active)
            .on_hover_change(move |s: &mut App, over, _: &mut Tx| {
                if over {
                    s.lit = Some(i);
                }
            })
            .on_press(move |s: &mut App, tx: &mut Tx| pick(s, value.clone(), tx))
    });
    let search_height = if search { tall(24.0) + 8.0 } else { 0.0 };
    let most = ((ROOM.with(Cell::get) - search_height - 8.0) / tall(20.0))
        .floor()
        .clamp(3.0, if narrow() { 6.0 } else { 10.0 });
    let height = (found.len().max(1) as f32).min(most) * tall(20.0);
    let mut list = col().w_full().children(rows);
    if found.is_empty() {
        list = list.child(
            row()
                .h(20.0)
                .px(6.0)
                .child(line(t("module.no_results"), th.off)),
        );
    }
    let mut body = list_frame().w_full();
    if search {
        body = body.child(row().w_full().padding(4.0).fill(th.face).child(live_field(
            s,
            "popup:find",
            &t("win.search"),
            |s, _, _| s.lit = Some(0),
        )));
    }
    body = body.child(
        row()
            .w_full()
            .h(height)
            .child(scrolled("popup:list").child(list))
            .child(if found.len() as f32 > most {
                scrollbar(s, "popup:list")
            } else {
                el()
            }),
    );
    let values: Vec<Value> = found.into_iter().map(|choice| choice.value).collect();
    let width = s.popup_width.get();
    s.popup_size.set((
        width.max(if search { 220.0 } else { 80.0 }),
        height + search_height + 2.0,
    ));
    // Under its field, or above it when there is no room.
    let body = body.w(width.max(if search { 220.0 } else { 80.0 }));
    let body = if crate::window::listing() {
        body.autofocus()
    } else {
        body.anchored(id.to_owned(), Side::Bottom, Align::Start, 0.0)
            .modal_tx(true, |s: &mut App, _: &mut Tx| s.open = None)
    };
    let body = body
        .key("popup")
        .focusable(true)
        .focus_ring(0.0, 0.0, th.ink)
        .on_key(move |s: &mut App, event: &KeyEvent, tx: &mut Tx| {
            let last = values.len().saturating_sub(1);
            let next = match event.key {
                Key::Down => (lit + 1).min(last),
                Key::Up => lit.saturating_sub(1),
                Key::PageDown => (lit + 9).min(last),
                Key::PageUp => lit.saturating_sub(9),
                Key::Enter if !values.is_empty() => {
                    pick(s, values[lit].clone(), tx);
                    return true;
                }
                _ => return false,
            };
            s.lit = Some(next);
            tx.scroll_into_view(format!("popup:{next}"));
            true
        });
    POPUP.with(|popup| *popup.borrow_mut() = Some(body));
}

/// What a list that opens over the page is in.
pub fn list_frame() -> El {
    let th = theme();
    col().padding(1.0).child(under(move |w, h| {
        Shape::new()
            .rect([0.0, 0.0, w, h], th.dk)
            .rect([1.0, 1.0, w - 2.0, h - 2.0], th.field)
    }))
}
/// One line of a list that opens over the page.
pub fn option_row(id: &str, name: &str, active: bool) -> El {
    let th = theme();
    row()
        .key(id.to_owned())
        .w_full()
        .h(tall(20.0))
        .px(6.0)
        .shrink_by(0.0)
        .items_center()
        .fill(if active { th.blue } else { th.field })
        .child(line(name.to_owned(), if active { WHITE } else { th.ink }).grow(1.0))
        .role("option")
        .label(name.to_owned())
        .a11y_selected(active)
}

#[derive(Clone, Copy)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}
pub const fn range(min: f64, max: f64, step: f64) -> Range {
    Range { min, max, step }
}
impl Range {
    fn snap(self, value: f64) -> f64 {
        let value = ((value - self.min) / self.step).round() * self.step + self.min;
        // Steps such as 0.1 must not leave 0.30000000000000004 in the settings file.
        ((value * 1000.0).round() / 1000.0).clamp(self.min, self.max)
    }
}
pub fn number(value: f64) -> Value {
    if value.fract() == 0.0 {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}
/// A slider with blue blocks and a box for the exact number. Dragging saves once, at the end.
pub fn slider(
    s: &App,
    id: &str,
    name: &str,
    value: f64,
    range: Range,
    unit: &str,
    on: bool,
    f: impl Fn(&mut App, f64, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let now = s
        .drag
        .as_ref()
        .filter(|drag| drag.0 == id)
        .map_or(value, |drag| drag.1);
    let f: Rc<dyn Fn(&mut App, f64, &mut Tx)> = Rc::new(f);
    let share = ((now - range.min) / (range.max - range.min)).clamp(0.0, 1.0) as f32;
    let flip = arabic();
    let track = el()
        .key(id.to_owned())
        .h(24.0)
        .grow(1.0)
        .min_w(60.0)
        .shape_with(move |[w, _], _| {
            let at = (share * (w - 11.0)).round();
            let x = |left: f32, width: f32| if flip { w - left - width } else { left };
            let mut shape = Shape::new()
                .rect([0.0, 5.0, w, 14.0], th.hi)
                .rect([0.0, 5.0, w - 1.0, 13.0], th.sh)
                .rect([1.0, 6.0, w - 2.0, 12.0], th.lt)
                .rect([1.0, 6.0, w - 3.0, 11.0], th.dk)
                .rect(
                    [2.0, 7.0, w - 4.0, 10.0],
                    if on { th.field } else { th.face },
                );
            let mut block = 3.0;
            while block + 6.0 <= at + 2.0 {
                shape = shape.rect(
                    [x(block, 6.0), 8.0, 6.0, 8.0],
                    if on { th.blue } else { th.sh },
                );
                block += 8.0;
            }
            let left = x(at, 11.0);
            let face = if on { th.thumb } else { th.face };
            shape
                .rect([left, 1.0, 11.0, 22.0], th.dk)
                .rect([left, 1.0, 10.0, 21.0], th.hi)
                .rect([left + 1.0, 2.0, 9.0, 20.0], th.sh)
                .rect([left + 1.0, 2.0, 8.0, 19.0], face)
        });
    let track = track
        .role("slider")
        .label(name.to_owned())
        .a11y_value(format!("{now} {unit}"));
    let shown = format!("{now}");
    let (own, done, keyed, typed) = (id.to_owned(), f.clone(), f.clone(), f.clone());
    let track = if on {
        track
            .focusable(true)
            .focus_ring(1.0, 0.0, th.off)
            .on_drag(move |s: &mut App, drag: &mut Drag, tx: &mut Tx| {
                let mut at = ((drag.x - 5.5) / (drag.w - 11.0).max(1.0)).clamp(0.0, 1.0) as f64;
                if flip {
                    at = 1.0 - at;
                }
                let value = range.snap(range.min + at * (range.max - range.min));
                s.drag = Some((own.clone(), value));
                if drag.phase == rune::Phase::Up {
                    s.drag = None;
                    if !drag.cancelled {
                        done(s, value, tx);
                    }
                }
            })
            .on_key(move |s: &mut App, event: &KeyEvent, tx: &mut Tx| {
                let forward = if flip { Key::Left } else { Key::Right };
                let next = match &event.key {
                    key if *key == forward || *key == Key::Up => now + range.step,
                    Key::Left | Key::Right | Key::Down => now - range.step,
                    Key::Home => range.min,
                    Key::End => range.max,
                    _ => return false,
                };
                keyed(s, range.snap(next), tx);
                true
            })
    } else {
        track.disabled(true)
    };
    let box_id = format!("{id}:n");
    let nudge = |key: &str, art: Bits, by: f64| {
        let f = f.clone();
        tiny(
            s,
            &format!("{id}:{key}"),
            &format!("{name} {key}"),
            (15.0, 10.0),
            art,
            move |s: &mut App, tx: &mut Tx| {
                if on {
                    f(s, range.snap(now + by * range.step), tx)
                }
            },
        )
    };
    let fingers = crate::platform::phone();
    let exact = field(s, &box_id, name, &shown, on, move |s, text, tx| match text
        .trim()
        .replace(',', ".")
        .parse::<f64>()
    {
        Ok(value) if value.is_finite() => typed(s, range.snap(value), tx),
        _ => {}
    })
    .grow(0.0)
    .flex_basis(64.0)
    .w(64.0)
    .pr(2.0)
    .shrink_by(0.0)
    .children((!fingers).then(|| {
        col()
            .shrink_by(0.0)
            .child(nudge("up", UP_SMALL, 1.0))
            .child(nudge("down", DOWN_SMALL, -1.0))
    }));
    row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .child(track)
        .child(exact)
        .child(line(unit, ink(on)).min_w(28.0).shrink_by(0.0))
}

pub struct Column {
    pub name: String,
    /// 0 takes the space that is left, and less than 0 leaves the column out.
    pub width: f32,
    pub end: bool,
}
pub fn column(name: impl Into<String>, width: f32) -> Column {
    Column {
        name: name.into(),
        width,
        end: false,
    }
}
pub struct Row {
    /// Empty for a heading.
    pub id: String,
    pub cells: Vec<String>,
    pub art: &'static str,
    pub faint: bool,
}
pub fn entry(id: impl Into<String>, cells: Vec<String>) -> Row {
    Row {
        id: id.into(),
        cells,
        art: "",
        faint: false,
    }
}
/// A list with column names. `on_open` runs on a double click or Enter.
pub fn table(
    s: &App,
    id: &'static str,
    columns: Vec<Column>,
    rows: Vec<Row>,
    empty: &str,
    on_open: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    table_of(s, id, columns, rows, empty, false, on_open)
}
/// A table on a page that scrolls. A short one on a phone shows all of its rows: a list that
/// scrolls inside a page that scrolls is hard to use with a finger. The buttons under a long one
/// stay near what they change.
pub fn list(
    s: &App,
    id: &'static str,
    columns: Vec<Column>,
    rows: Vec<Row>,
    empty: &str,
    on_open: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let phone = crate::platform::phone();
    let whole = phone && rows.len() <= 6;
    let height = 26.0 + tall(22.0) * rows.len().clamp(3, if phone { 9 } else { 8 }) as f32;
    let table = table_of(s, id, columns, rows, empty, whole, on_open);
    if whole {
        table
    } else {
        table.h(height).shrink_by(0.0)
    }
}
fn table_of(
    s: &App,
    id: &'static str,
    columns: Vec<Column>,
    rows: Vec<Row>,
    empty: &str,
    whole: bool,
    on_open: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let th = theme();
    let sized = |cell: El, column: &Column| {
        if column.width == 0.0 {
            cell.grow(1.0).min_w(0.0)
        } else {
            cell.w(column.width).shrink_by(0.0)
        }
    };
    let art = rows.iter().any(|row| !row.art.is_empty());
    let head = row().w_full().h(22.0).shrink_by(0.0).children(
        columns
            .iter()
            .filter(|column| column.width >= 0.0)
            .map(|column| {
                let cell = row()
                    .h_full()
                    .px(8.0)
                    .items_center()
                    .child(bevel(Edge::Raised, th.face));
                let cell = if column.end { cell.justify_end() } else { cell };
                sized(cell.child(line(column.name.clone(), th.ink)), column)
            }),
    );
    // Above the scroll bar, so the names stay above their columns.
    let head = head.children((!whole).then(|| {
        el().w(16.0)
            .h_full()
            .shrink_by(0.0)
            .child(bevel(Edge::Raised, th.face))
    }));
    let selected = s.selected(id).to_owned();
    let open: Rc<dyn Fn(&mut App, &mut Tx)> = Rc::new(on_open);
    let ids: Vec<String> = rows
        .iter()
        .filter(|row| !row.id.is_empty())
        .map(|row| row.id.clone())
        .collect();
    let nothing = rows.is_empty();
    let body = rows.into_iter().enumerate().map(|(i, entry)| {
        if entry.id.is_empty() {
            let title = entry.cells.into_iter().next().unwrap_or_default();
            return row()
                .w_full()
                .h(24.0)
                .px(8.0)
                .gap(8.0)
                .shrink_by(0.0)
                .items_center()
                .child(bold(title, if th.dark { th.thumb } else { th.blue }).shrink_by(0.0))
                .child(
                    el().h(1.0)
                        .grow(1.0)
                        .fill(if th.dark { th.lt } else { hx(0xC2BEBA) }),
                );
        }
        let on = entry.id == selected;
        let color = match (on, entry.faint) {
            (true, _) => WHITE,
            (_, true) => th.off,
            _ => th.ink,
        };
        let label = entry.cells.join(", ");
        let mut line_of = row()
            .w_full()
            .min_h(tall(22.0))
            .py(if narrow() { 4.0 } else { 0.0 })
            .shrink_by(0.0)
            .key(format!("{id}/{}", entry.id));
        if on {
            line_of = line_of.child(under(move |w, h| {
                dots(
                    Shape::new().rect([0.0, 0.0, w, h], th.blue),
                    [0.0, 0.0, w, h],
                    Color { a: 0.7, ..WHITE },
                )
            }));
        }
        for (n, (cell, column)) in entry
            .cells
            .into_iter()
            .zip(&columns)
            .filter(|(_, column)| column.width >= 0.0)
            .enumerate()
        {
            let mut face = row().px(8.0).gap(6.0).items_center();
            if n == 0 && art {
                face = face.child(if entry.art.is_empty() {
                    el().size(16.0, 16.0).shrink_by(0.0)
                } else {
                    icon(entry.art, 16.0)
                });
            }
            if column.end {
                face = face.justify_end();
            }
            // Without room for the whole name it takes a second line: names often differ only at
            // the end.
            let words = if !column.end && (narrow() || column.width == 0.0) {
                note(cell).color(color).w(0.0).grow(1.0)
            } else {
                line(cell, color)
            };
            line_of = line_of.child(sized(face.child(words), column));
        }
        let (own, open) = (entry.id, open.clone());
        line_of
            .role("option")
            .label(if label.is_empty() {
                format!("{i}")
            } else {
                label
            })
            .a11y_selected(on)
            .on_press({
                let own = own.clone();
                move |s: &mut App, tx: &mut Tx| {
                    s.select(id, own.clone());
                    tx.focus(id, false);
                }
            })
            .on_double_press(move |s: &mut App, tx: &mut Tx| {
                s.select(id, own.clone());
                open(s, tx);
            })
    });
    let mut list = col().w_full().children(body);
    if nothing {
        list = list.child(row().w_full().padding(8.0).child(faint(empty)));
    }
    if whole {
        return col()
            .w_full()
            .shrink_by(0.0)
            .padding(2.0)
            .child(bevel(Edge::Sunken, th.field))
            .child(head)
            .child(list);
    }
    let scroll: &'static str = id;
    let enter = open.clone();
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(2.0)
        .child(bevel(Edge::Sunken, th.field))
        .child(head)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(
                    scrolled(scroll)
                        // The page around it goes on when the list is at its end.
                        .overscroll_behavior(OverscrollBehavior::Auto)
                        .child(list)
                        .focusable(true)
                        .focus_ring(1.0, -1.0, th.off)
                        .on_key(move |s: &mut App, event: &KeyEvent, tx: &mut Tx| {
                            let at = ids.iter().position(|one| one == s.selected(id));
                            let last = ids.len().saturating_sub(1);
                            let next = match event.key {
                                Key::Down => at.map_or(0, |at| (at + 1).min(last)),
                                Key::Up => at.map_or(0, |at| at.saturating_sub(1)),
                                Key::Home => 0,
                                Key::End => last,
                                Key::Enter => {
                                    enter(s, tx);
                                    return true;
                                }
                                _ => return false,
                            };
                            if let Some(one) = ids.get(next) {
                                s.select(id, one.clone());
                                tx.scroll_into_view(format!("{id}/{one}"));
                            }
                            true
                        }),
                )
                .child(scrollbar(s, scroll)),
        )
}

/// `▁▂▃▅▃▂▁` drawn as whole pixels.
pub fn wave(levels: &str) -> El {
    let th = theme();
    let heights = dictation_waveform::heights(levels).unwrap_or_default();
    let (width, height) = dictation_waveform::drawing_size(heights.len(), |value| value);
    el().h(height as f32)
        .w(width as f32)
        .shrink_by(0.0)
        .shape_with(move |_, _| {
            dictation_waveform::drawing(heights.iter().copied(), |value| value)
                .fold(Shape::new(), |shape, block| {
                    shape.rect(block.map(|value| value as f32), th.blue)
                })
        })
}
/// A blue block progress bar.
pub fn progress(share: f32) -> El {
    let th = theme();
    el().h(18.0)
        .grow(1.0)
        .min_w(60.0)
        .child(bevel(Edge::Sunken, th.field))
        .child(under(move |w, h| {
            let mut shape = Shape::new();
            let mut x = 3.0;
            while x + 8.0 <= 3.0 + (w - 6.0) * share.clamp(0.0, 1.0) {
                shape = shape.rect([x, 3.0, 8.0, h - 6.0], th.blue);
                x += 10.0;
            }
            shape
        }))
}
/// A window inside the window, for one question at a time.
pub fn dialog(
    s: &App,
    title: &str,
    body: impl IntoIterator<Item = El>,
    buttons: impl IntoIterator<Item = El>,
) -> El {
    let th = theme();
    let head = row()
        .w_full()
        .h(22.0)
        .px(6.0)
        .gap(6.0)
        .items_center()
        .fill(th.blue)
        .window_drag()
        .child(bold(title.trim_end_matches('…'), WHITE).grow(1.0))
        .child(tiny(
            s,
            "dialog:close",
            &t("win.close"),
            (18.0, 16.0),
            CLOSE,
            |s, tx| s.close_dialog(tx),
        ));
    let body = col().w_full().padding(14.0).gap(10.0).children(body);
    // A window of its own is as tall as the dialog. Inside Settings there may be less room, and
    // the buttons below must stay in reach.
    let body = if crate::window::separate() {
        body
    } else {
        // As tall as its contents, until there is no more room.
        scroll_area(s, "dialog:scroll", body).shrink_by(1.0)
    };
    let dialog = col().key("dialog");
    // The window follows the height of the dialog, so there the dialog may not follow the window.
    let dialog = if crate::window::separate() {
        dialog
    } else {
        dialog.max_h_full()
    };
    dialog
        .w(if narrow() {
            4000.0
        } else {
            s.dialog.as_ref().map_or(440.0, |dialog| dialog.width())
        })
        .max_w_full()
        .padding(3.0)
        .child(bevel(Edge::Raised, th.face))
        .child(head)
        .child(body)
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .px(14.0)
                .pb(12.0)
                .gap(6.0)
                .justify_end()
                .children(buttons),
        )
}
pub fn direction() -> Direction {
    if arabic() {
        Direction::Rtl
    } else {
        Direction::Ltr
    }
}

/// The blue bar on top of every window.
pub fn title_bar<S: Press>(
    s: &S,
    name: &str,
    buttons: bool,
    close: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let bar = row()
        .w_full()
        .h(22.0)
        .grow(1.0)
        .px(4.0)
        .gap(6.0)
        .items_center()
        .fill(theme().blue)
        .window_drag()
        .child(icon("small", 18.0))
        .child(bold(name, WHITE).grow(1.0))
        .children(buttons.then(|| {
            row()
                .shrink_by(0.0)
                .child(tiny(
                    s,
                    "win:min",
                    &t("win.minimize"),
                    (20.0, 18.0),
                    MIN,
                    |_, tx| tx.minimize(),
                ))
                .child(tiny(
                    s,
                    "win:max",
                    &t("win.maximize"),
                    (20.0, 18.0),
                    MAX,
                    |_, tx| tx.toggle_maximized(),
                ))
                .child(
                    tiny(
                        s,
                        "win:close",
                        &t("win.close"),
                        (20.0, 18.0),
                        CLOSE,
                        move |s, tx| {
                            close(s, tx);
                            tx.close_window();
                        },
                    )
                    .ml(2.0),
                )
        }));
    row()
        .w_full()
        .h(TITLE)
        .padding(3.0)
        .shrink_by(0.0)
        .child(bar)
}
pub const TITLE: f32 = 28.0;
