//! The subtitle window on Wayland: a layer above everything that never takes the keyboard, lets
//! clicks through while it is locked, and sleeps until its text changes.
use super::live::Caption;
use super::panel::{
    finish, padding, shown, text_width, wrap, Lock, Look, Place, Touched, SETTLED_MASK, UNSURE_MASK,
};
use anyhow::{Context, Result};
use smithay_client_toolkit::reexports::calloop::{
    channel::{self, Event},
    EventLoop,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

const FONT: &str = "Tahoma, Noto Sans, Noto Sans Arabic, Noto Sans CJK SC, sans-serif";
/// Used until the compositor says how large the screen is.
const USUAL_SCREEN: (i32, i32) = (1920, 1080);

enum Command {
    Show(Caption),
    Look(Look),
    Unlock(bool),
}
pub struct Window(channel::Sender<Command>);
impl Window {
    /// `touched` hears what the user did to the window.
    pub fn spawn(look: Look, touched: impl Fn(Touched) + Send + 'static) -> Result<Self> {
        anyhow::ensure!(
            std::env::var_os("WAYLAND_DISPLAY").is_some(),
            "WAYLAND_DISPLAY is not set"
        );
        let (tx, commands) = channel::channel();
        std::thread::Builder::new()
            .name("subtitle-window".into())
            .spawn(move || {
                if let Err(error) = run(look, commands, Box::new(touched)) {
                    tracing::warn!(%error, "subtitle window ended");
                }
            })?;
        Ok(Self(tx))
    }
    pub fn show(&self, caption: Caption) {
        let _ = self.0.send(Command::Show(caption));
    }
    pub fn set_look(&self, look: Look) {
        let _ = self.0.send(Command::Look(look));
    }
    pub fn unlock(&self, unlocked: bool) {
        let _ = self.0.send(Command::Unlock(unlocked));
    }
}

fn run(
    look: Look,
    commands: channel::Channel<Command>,
    touched: Box<dyn Fn(Touched)>,
) -> Result<()> {
    let connection = Connection::connect_to_env().context("connecting to the compositor")?;
    let (globals, queue) = registry_queue_init(&connection)?;
    let qh = queue.handle();
    let mut events: EventLoop<Shown> = EventLoop::try_new()?;
    WaylandSource::new(connection, queue)
        .insert(events.handle())
        .context("registering the Wayland connection")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm missing")?;
    let mut window = Shown {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).context("wl_compositor missing")?,
        layers: LayerShell::bind(&globals, &qh).context("wlr layer-shell missing")?,
        pool: SlotPool::new(256 * 1024, &shm)?,
        shm,
        qh,
        pointer: None,
        layer: None,
        configured: false,
        image: None,
        look,
        caption: Caption::default(),
        unlocked: false,
        at: (0, 0, 0),
        grab: None,
        touched,
        exit: false,
    };
    events
        .handle()
        .insert_source(commands, |event, _, window| match event {
            Event::Msg(command) => window.handle(command),
            Event::Closed => window.exit = true,
        })
        .map_err(|error| anyhow::anyhow!("registering subtitle commands: {error:?}"))?;
    while !window.exit {
        events.dispatch(None, &mut window)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Left,
    Middle,
    Right,
}
struct Grab {
    part: Part,
    from: (f64, f64),
}
struct Image {
    surface: cairo::ImageSurface,
    size: (i32, i32),
    lock: Option<Lock>,
}

struct Shown {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    layers: LayerShell,
    shm: Shm,
    pool: SlotPool,
    qh: QueueHandle<Self>,
    pointer: Option<wl_pointer::WlPointer>,
    layer: Option<LayerSurface>,
    configured: bool,
    image: Option<Image>,
    look: Look,
    caption: Caption,
    unlocked: bool,
    /// Left edge, lower edge and width in pixels of the screen.
    at: (i32, i32, i32),
    grab: Option<Grab>,
    touched: Box<dyn Fn(Touched)>,
    exit: bool,
}
impl Shown {
    fn handle(&mut self, command: Command) {
        match command {
            Command::Show(caption) => self.caption = caption,
            Command::Look(look) => self.look = look,
            Command::Unlock(unlocked) => {
                self.unlocked = unlocked;
                self.grab = None;
                if let Some(layer) = &self.layer {
                    self.take_input(layer);
                }
            }
        }
        if self.grab.is_none() {
            self.at = self.look.place.on(self.screen());
        }
        self.present();
    }

    fn screen(&self) -> (i32, i32) {
        self.outputs
            .outputs()
            .next()
            .and_then(|output| self.outputs.info(&output)?.logical_size)
            .unwrap_or(USUAL_SCREEN)
    }

    /// Everything while unlocked, nothing while locked.
    fn take_input(&self, layer: &LayerSurface) {
        if self.unlocked {
            layer.wl_surface().set_input_region(None);
        } else if let Ok(nothing) = Region::new(&self.compositor) {
            layer
                .wl_surface()
                .set_input_region(Some(nothing.wl_region()));
        }
    }

    fn place(&self, layer: &LayerSurface, height: i32) {
        let (left, bottom, width) = self.at;
        layer.set_margin(0, 0, self.screen().1 - bottom, left);
        layer.set_size(width as u32, height as u32);
    }

    fn present(&mut self) {
        let Some(caption) = shown(&self.caption, &self.look, self.unlocked) else {
            // Some compositors do not show a surface again after it was hidden.
            self.layer = None;
            self.image = None;
            return;
        };
        let Some(image) = paint(&caption, &self.look, self.at.2, self.unlocked) else {
            return;
        };
        let size = image.size;
        let resized = self.image.as_ref().is_none_or(|old| old.size != size);
        self.image = Some(image);
        let new = self.layer.is_none();
        if new {
            let output = self.outputs.outputs().next();
            let layer = self.layers.create_layer_surface(
                &self.qh,
                self.compositor.create_surface(&self.qh),
                Layer::Overlay,
                Some("smalltalkai-subtitles"),
                output.as_ref(),
            );
            layer.set_anchor(Anchor::BOTTOM | Anchor::LEFT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            self.take_input(&layer);
            self.layer = Some(layer);
            self.configured = false;
        }
        let Some(layer) = &self.layer else { return };
        self.place(layer, size.1);
        if new || resized {
            // The compositor answers with a configure, and the picture follows then.
            layer.commit();
        } else if self.configured {
            self.attach();
        }
    }

    fn attach(&mut self) {
        let (Some(layer), Some(image)) = (&self.layer, &mut self.image) else {
            return;
        };
        let (width, height) = image.size;
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(width, height, width * 4, wl_shm::Format::Argb8888)
        else {
            return;
        };
        image.surface.flush();
        if let Ok(data) = image.surface.data() {
            let length = canvas.len().min(data.len());
            canvas[..length].copy_from_slice(&data[..length]);
        }
        layer.wl_surface().damage_buffer(0, 0, width, height);
        let _ = buffer.attach_to(layer.wl_surface());
        layer.commit();
    }

    fn drag(&mut self, to: (f64, f64)) {
        let Some(grab) = &self.grab else { return };
        // The window moves along, so the pointer stays where it took hold of it.
        let step = ((to.0 - grab.from.0) as i32, (to.1 - grab.from.1) as i32);
        let screen = self.screen();
        let (left, bottom, width) = self.at;
        self.at = match grab.part {
            Part::Middle => (
                (left + step.0).clamp(0, (screen.0 - width).max(0)),
                (bottom + step.1).clamp(40, screen.1.max(40)),
                width,
            ),
            Part::Left => {
                let step = step.0.clamp(-left, (width - 80).max(0));
                (left + step, bottom, width - step)
            }
            Part::Right => (
                left,
                bottom,
                (to.0 as i32).clamp(80, (screen.0 - left).max(80)),
            ),
        };
        self.present();
    }
}

fn layout(context: &cairo::Context, text: &str, right_to_left: bool, size: u32) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(context);
    let mut font = pango::FontDescription::from_string(FONT);
    font.set_absolute_size(f64::from(size * 96 / 72 * pango::SCALE as u32));
    layout.set_font_description(Some(&font));
    layout.context().set_base_dir(if right_to_left {
        pango::Direction::Rtl
    } else {
        pango::Direction::Ltr
    });
    layout.set_auto_dir(false);
    layout.set_text(text);
    layout
}

fn paint(caption: &Caption, look: &Look, width: i32, unlocked: bool) -> Option<Image> {
    let context = |surface: &cairo::ImageSurface| {
        let context = cairo::Context::new(surface).ok()?;
        // One value per pixel, so the text can be laid over anything.
        let mut options = cairo::FontOptions::new().ok()?;
        options.set_antialias(cairo::Antialias::Gray);
        context.set_font_options(&options);
        Some(context)
    };
    let measure = context(&cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?)?;
    let line_height = layout(&measure, "Ag", false, look.text_size)
        .pixel_size()
        .1
        .max(1);
    let (pad_x, pad_y) = padding(line_height);
    let lock = unlocked.then(|| Lock::new(width, line_height));
    let lines = wrap(
        caption,
        text_width(width, line_height, lock),
        look.lines,
        |text| layout(&measure, text, false, look.text_size).pixel_size().0,
    );
    let count = if unlocked { look.lines } else { lines.len() } as i32;
    let height = count.max(1) * line_height + 2 * pad_y;
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let context = context(&surface)?;
        context.set_source_rgb(0.0, 0.0, 0.0);
        context.paint().ok()?;
        for (index, line) in lines.iter().enumerate() {
            for run in &line.runs {
                let mask = if run.unsure {
                    UNSURE_MASK
                } else {
                    SETTLED_MASK
                };
                let channel = |shift: u32| f64::from((mask >> shift) & 255) / 255.0;
                context.set_source_rgb(channel(16), channel(8), channel(0));
                context.move_to(
                    f64::from(pad_x + run.x),
                    f64::from(pad_y + index as i32 * line_height),
                );
                let text = layout(&context, &run.text, line.right_to_left, look.text_size);
                pangocairo::functions::show_layout(&context, &text);
            }
        }
    }
    surface.flush();
    let stride = surface.stride() as usize / 4;
    {
        let mut data = surface.data().ok()?;
        // SAFETY: Cairo aligns ARGB32 rows to 32-bit pixels, and every bit pattern is a valid u32.
        let (before, pixels, _) = unsafe { data.align_to_mut::<u32>() };
        if !before.is_empty() {
            return None;
        }
        finish(pixels, stride, (width, height), look, lock);
    }
    Some(Image {
        surface,
        size: (width, height),
        lock,
    })
}

/// Draws without a compositor: width, height and `0xAARRGGBB` premultiplied pixels.
pub fn render(
    caption: &Caption,
    look: &Look,
    width: i32,
    unlocked: bool,
) -> Option<(u32, u32, Vec<u32>)> {
    let caption = shown(caption, look, unlocked)?;
    let mut image = paint(&caption, look, width, unlocked)?;
    let data = image.surface.data().ok()?;
    let pixels = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| u32::from_ne_bytes(*pixel));
    Some((image.size.0 as u32, image.size.1 as u32, pixels.collect()))
}

impl LayerShellHandler for Shown {
    /// The screen went away. The next caption makes a new window on another one.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.layer.as_ref() == Some(layer) {
            self.layer = None;
            self.image = None;
        }
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self.layer.as_ref() == Some(layer) {
            self.configured = true;
            self.attach();
        }
    }
}

impl PointerHandler for Shown {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        const LEFT_BUTTON: u32 = 0x110;
        // Only the newest movement counts.
        let mut to = None;
        for event in events {
            match event.kind {
                PointerEventKind::Press {
                    button: LEFT_BUTTON,
                    ..
                } if self.unlocked => {
                    let (x, y) = (event.position.0 as i32, event.position.1 as i32);
                    if self
                        .image
                        .as_ref()
                        .and_then(|image| image.lock)
                        .is_some_and(|lock| lock.contains(x, y))
                    {
                        self.handle(Command::Unlock(false));
                        (self.touched)(Touched::Locked);
                        continue;
                    }
                    let grip = 24.0;
                    let part = if event.position.0 < grip {
                        Part::Left
                    } else if event.position.0 > f64::from(self.at.2) - grip {
                        Part::Right
                    } else {
                        Part::Middle
                    };
                    self.grab = Some(Grab {
                        part,
                        from: event.position,
                    });
                }
                PointerEventKind::Motion { .. } => to = Some(event.position),
                PointerEventKind::Release {
                    button: LEFT_BUTTON,
                    ..
                } if self.grab.take().is_some() => {
                    let (left, bottom, width) = self.at;
                    self.look.place = Place::of(left, bottom, width, self.screen());
                    (self.touched)(Touched::Moved(self.look.place));
                }
                _ => {}
            }
        }
        if let Some(to) = to {
            self.drag(to);
        }
    }
}

impl SeatHandler for Shown {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl OutputHandler for Shown {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.grab.is_none() {
            self.at = self.look.place.on(self.screen());
            self.present();
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl CompositorHandler for Shown {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl ShmHandler for Shown {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_dispatch2!(Shown);
delegate_registry!(Shown);

impl ProvidesRegistryState for Shown {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
