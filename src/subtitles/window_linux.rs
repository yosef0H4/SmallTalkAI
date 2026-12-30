//! The subtitle window on Wayland: a layer above everything that never takes the keyboard, lets
//! clicks through except on its buttons, and sleeps until its text changes.
use super::live::Caption;
use super::panel::{Look, Touched};
pub use super::stage::render;
use super::stage::{Command, Stage};
use anyhow::{Context, Result};
use smithay_client_toolkit::reexports::calloop::{
    channel::{self, Event},
    EventLoop,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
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

/// Used until the compositor says how large the screen is.
const USUAL_SCREEN: (i32, i32) = (1920, 1080);

pub struct Window(channel::Sender<Command>);
impl Window {
    /// `touched` hears what the user did to the window.
    pub fn spawn(look: Look, touched: impl Fn(Touched) + Send + 'static) -> Result<Self> {
        let (tx, commands) = channel::channel();
        std::thread::Builder::new()
            .name("subtitle-window".into())
            .spawn(move || {
                let result = if crate::common::x11_layer::wayland_has_layers() {
                    run(look, commands, Box::new(touched))
                } else {
                    super::window_x11::run(look, commands, &touched)
                };
                if let Err(error) = result {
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
        stage: Stage::new(look, USUAL_SCREEN),
        size: (0, 0),
        touched,
        exit: false,
    };
    events
        .handle()
        .insert_source(commands, |event, _, window| match event {
            Event::Msg(command) => {
                window.stage.handle(command);
                window.present();
            }
            Event::Closed => window.exit = true,
        })
        .map_err(|error| anyhow::anyhow!("registering subtitle commands: {error:?}"))?;
    while !window.exit {
        events.dispatch(None, &mut window)?;
    }
    Ok(())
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
    stage: Stage,
    /// What the layer was last asked to be.
    size: (i32, i32),
    touched: Box<dyn Fn(Touched)>,
    exit: bool,
}
impl Shown {
    fn screen(&self) -> (i32, i32) {
        self.outputs
            .outputs()
            .next()
            .and_then(|output| self.outputs.info(&output)?.logical_size)
            .unwrap_or(USUAL_SCREEN)
    }

    /// Only the buttons take clicks.
    fn take_input(&self, layer: &LayerSurface) {
        let Ok(region) = Region::new(&self.compositor) else {
            return;
        };
        for area in self.stage.buttons() {
            region.add(area.0, area.1, area.2 - area.0, area.3 - area.1);
        }
        layer
            .wl_surface()
            .set_input_region(Some(region.wl_region()));
    }

    fn present(&mut self) {
        self.stage.screen = self.screen();
        self.stage.draw();
        let Some(image) = &self.stage.image else {
            // Some compositors do not show a surface again after it was hidden.
            self.layer = None;
            return;
        };
        let size = image.size;
        let resized = std::mem::replace(&mut self.size, size) != size;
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
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            self.layer = Some(layer);
            self.configured = false;
        }
        let Some(layer) = &self.layer else { return };
        self.take_input(layer);
        layer.set_margin(self.stage.origin.1, 0, 0, self.stage.origin.0);
        layer.set_size(size.0 as u32, size.1 as u32);
        if new || resized {
            // The compositor answers with a configure, and the picture follows then.
            layer.commit();
        } else if self.configured {
            self.attach();
        }
    }

    fn attach(&mut self) {
        let (Some(layer), Some(image)) = (&self.layer, &mut self.stage.image) else {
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
        if self.stage.slides() {
            // The compositor tells when it is time for the next picture.
            layer
                .wl_surface()
                .frame(&self.qh, FrameCallbackData(layer.wl_surface().clone()));
        }
        let _ = buffer.attach_to(layer.wl_surface());
        layer.commit();
    }

    /// The pointer tells where it is in the surface, which moves along.
    fn on_screen(&self, at: (f64, f64)) -> (i32, i32) {
        (
            at.0 as i32 + self.stage.origin.0,
            at.1 as i32 + self.stage.origin.1,
        )
    }
}

impl LayerShellHandler for Shown {
    /// The screen went away. The next caption makes a new window on another one.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.layer.as_ref() == Some(layer) {
            self.layer = None;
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
            let at = self.on_screen(event.position);
            let changed = match event.kind {
                PointerEventKind::Press {
                    button: LEFT_BUTTON,
                    ..
                } => self.stage.press(at, &self.touched),
                PointerEventKind::Release {
                    button: LEFT_BUTTON,
                    ..
                } => {
                    to = None;
                    self.stage.release(&self.touched)
                }
                PointerEventKind::Motion { .. } => {
                    to = Some(at);
                    false
                }
                _ => false,
            };
            if changed {
                self.present();
            }
        }
        if to.is_some_and(|to| self.stage.drag(to)) {
            self.present();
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
        self.present();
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
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        if self.stage.slides() {
            self.stage.slide();
            self.attach();
        }
    }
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
