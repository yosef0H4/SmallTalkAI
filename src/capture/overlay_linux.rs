//! The dictation bar on Linux: a Wayland layer, or an X11 window where there are no layers.
#[path = "overlay_x11.rs"]
mod x11;

use super::overlay_model::{OverlayCommand, OverlayContent, OverlayView};
use super::overlay_panel::{Panel, Repaint, Shown};
pub(super) use super::overlay_render::render_preview;
use super::overlay_render::{paint_bars, plan, render_surface, MAX_HEIGHT, MAX_WIDTH};
use crate::config::UiTheme;
use anyhow::{Context, Result};
use smithay_client_toolkit::reexports::calloop::{
    channel::{self, Event},
    timer::{TimeoutAction, Timer},
    EventLoop, LoopHandle, RegistrationToken,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc, Once, Weak,
};
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

// Starting size; the overlay resizes itself to fit its content on every draw.
const INITIAL_WIDTH: u32 = 220;
const INITIAL_HEIGHT: u32 = 44;
const MARGIN_TOP: i32 = 36;
// After the compositor closes the surface (its output was disabled, e.g. a
// laptop lid closed, or no output was usable), wait before recreating it so a
// compositor with no outputs is not asked for a new surface every frame.
// Bar updates while recording.
const FRAME: Duration = Duration::from_millis(33);
const CLOSED_RETRY_INITIAL: Duration = Duration::from_millis(250);
const CLOSED_RETRY_MAX: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct OverlayHandle {
    tx: Arc<channel::Sender<OverlayCommand>>,
    system_theme_watch: Arc<Once>,
    waveform: Arc<AtomicU32>,
}

impl OverlayHandle {
    pub fn spawn() -> Result<Self> {
        let waveform = Arc::new(AtomicU32::new(0));
        let (tx, rx) = channel::channel();
        let thread_waveform = Arc::clone(&waveform);
        std::thread::Builder::new()
            .name("smalltalkai-linux-overlay".to_owned())
            .spawn(move || {
                if let Err(error) = overlay_thread(rx, thread_waveform) {
                    tracing::warn!(%error, "linux overlay disabled");
                }
            })
            .context("spawning linux overlay thread")?;
        Ok(Self {
            tx: Arc::new(tx),
            system_theme_watch: Arc::new(Once::new()),
            waveform,
        })
    }

    /// Reading progress uses the same surface on Linux.
    pub fn spawn_reader() -> Result<Self> {
        Self::spawn()
    }

    pub(super) fn send(&self, command: OverlayCommand) {
        let _ = self.tx.send(command);
    }

    pub fn set_theme(&self, theme: UiTheme) {
        self.send(OverlayCommand::SetTheme(theme));
        if theme == UiTheme::Auto {
            self.system_theme_watch.call_once(|| {
                let tx = Arc::downgrade(&self.tx);
                let _ = std::thread::Builder::new()
                    .name("smalltalkai-overlay-theme".into())
                    .spawn(move || watch_system_theme(tx));
            });
        }
    }

    pub fn waveform_cell(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.waveform)
    }
}

fn watch_system_theme(tx: Weak<channel::Sender<OverlayCommand>>) {
    use ashpd::desktop::settings::{ColorScheme, Settings};
    use futures_lite::{future::race, StreamExt};

    async_io::block_on(race(
        async {
            let Ok(settings) = Settings::new().await else {
                return;
            };
            let Ok(mut changes) = settings.receive_color_scheme_changed().await else {
                return;
            };
            let update = |scheme| {
                tx.upgrade().is_some_and(|sender| {
                    sender
                        .send(OverlayCommand::SystemDark(
                            scheme == ColorScheme::PreferDark,
                        ))
                        .is_ok()
                })
            };
            if let Ok(scheme) = settings.color_scheme().await {
                update(scheme);
            }
            while let Some(scheme) = changes.next().await {
                if !update(scheme) {
                    break;
                }
            }
        },
        async {
            while tx.strong_count() > 0 {
                async_io::Timer::after(Duration::from_secs(10)).await;
            }
        },
    ));
}

fn overlay_thread(rx: channel::Channel<OverlayCommand>, waveform: Arc<AtomicU32>) -> Result<()> {
    // Register the bundled font before any Pango layout is created.
    super::overlay_font::ensure_registered();
    if !crate::common::x11_layer::wayland_has_layers() {
        return x11::run(rx, &waveform);
    }

    let conn = Connection::connect_to_env().context("connecting to Wayland compositor")?;
    let (globals, event_queue) = registry_queue_init(&conn).context("initializing registry")?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<LayerOverlay> =
        EventLoop::try_new().context("creating overlay event loop")?;
    WaylandSource::new(conn.clone(), event_queue)
        .insert(event_loop.handle())
        .context("registering Wayland source")?;

    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor missing")?;
    let layer_shell = LayerShell::bind(&globals, &qh).context("wlr layer-shell missing")?;
    let shm = Shm::bind(&globals, &qh).context("wl_shm missing")?;

    // The layer surface is created lazily (and destroyed on hide), so don't
    // create it up front.
    let pool = SlotPool::new((MAX_WIDTH * MAX_HEIGHT * 4) as usize, &shm)
        .context("creating Wayland SHM pool")?;
    let mut app = LayerOverlay {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        shm,
        compositor,
        layer_shell,
        qh: qh.clone(),
        layer: None,
        _input_region: None,
        pool,
        width: INITIAL_WIDTH,
        height: INITIAL_HEIGHT,
        pending_size: None,
        configured: false,
        mapped: false,
        view: OverlayContent::default().view(false),
        content: OverlayContent::default(),
        panel: Panel::default(),
        image: None,
        drawn: false,
        shown: Shown::default(),
        loop_handle: event_loop.handle(),
        timer: None,
        needs_redraw: true,
        exit: false,
        waveform,
        recreate_after: None,
        closed_retry: CLOSED_RETRY_INITIAL,
    };

    event_loop
        .handle()
        .insert_source(rx, |event, _, app| match event {
            Event::Msg(command) => app.handle_command(command),
            Event::Closed => app.exit = true,
        })
        .map_err(|error| anyhow::anyhow!("registering overlay command channel: {error:?}"))?;

    while !app.exit {
        event_loop
            .dispatch(None, &mut app)
            .context("dispatching overlay events")?;
    }

    Ok(())
}

/// How long nothing changes without an event.
fn next_change(content: &OverlayContent, view: &OverlayView) -> Option<Duration> {
    if view.is_empty() {
        return None;
    }
    let notice = content.notice_deadline().map(|deadline| {
        deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    });
    [view.bars.is_some().then_some(FRAME), notice]
        .into_iter()
        .flatten()
        .min()
}

struct LayerOverlay {
    registry_state: RegistryState,
    output_state: OutputState,
    shm: Shm,
    compositor: CompositorState,
    layer_shell: LayerShell,
    qh: QueueHandle<LayerOverlay>,
    layer: Option<LayerSurface>,
    _input_region: Option<Region>,
    pool: SlotPool,
    width: u32,
    height: u32,
    pending_size: Option<(u32, u32)>,
    configured: bool,
    mapped: bool,
    content: OverlayContent,
    view: OverlayView,
    /// Layout and pixels of the content being shown.
    panel: Panel,
    image: Option<cairo::ImageSurface>,
    /// The attached buffer holds the current content.
    drawn: bool,
    shown: Shown,
    loop_handle: LoopHandle<'static, LayerOverlay>,
    /// Runs only while something changes without an event.
    timer: Option<RegistrationToken>,
    needs_redraw: bool,
    exit: bool,
    waveform: Arc<AtomicU32>,
    /// Set when the compositor closed the surface; no new surface is created
    /// before this instant unless an output appears.
    recreate_after: Option<Instant>,
    closed_retry: Duration,
}

impl LayerOverlay {
    fn handle_command(&mut self, command: OverlayCommand) {
        self.content.apply(command, Instant::now());
        self.view = self.content.view(false);
        self.needs_redraw = true;
        self.draw_if_ready();
        self.arm_timer();
    }

    fn next_tick(&self) -> Option<Duration> {
        let retry = self
            .recreate_after
            .map(|at| at.saturating_duration_since(Instant::now()));
        let retry = retry.filter(|_| !self.view.is_empty());
        let retry = retry.map(|wait| wait.max(Duration::from_millis(1)));
        [next_change(&self.content, &self.view), retry]
            .into_iter()
            .flatten()
            .min()
    }

    fn arm_timer(&mut self) {
        if let Some(timer) = self.timer.take() {
            self.loop_handle.remove(timer);
        }
        let Some(delay) = self.next_tick() else {
            return;
        };
        self.timer = self
            .loop_handle
            .insert_source(Timer::from_duration(delay), |_, _, app: &mut Self| {
                app.tick();
                app.next_tick().map_or_else(
                    || {
                        app.timer = None;
                        TimeoutAction::Drop
                    },
                    TimeoutAction::ToDuration,
                )
            })
            .map_err(|error| tracing::warn!(%error, "overlay: timer unavailable"))
            .ok();
    }

    fn tick(&mut self) {
        if self.content.expire_notice(Instant::now()) {
            self.view = self.content.view(false);
        }
        self.needs_redraw = true;
        self.draw_if_ready();
    }

    fn draw_if_ready(&mut self) {
        // Note: not gated on `configured` — present() may need to *create* the
        // layer surface (which is what triggers the first configure).
        if self.needs_redraw {
            self.present();
        }
    }

    /// Decide what to show. If the surface needs to be (re)mapped or resized,
    /// request a new size and wait for the compositor's configure before
    /// attaching a buffer (required by wlr-layer-shell to map the surface);
    /// otherwise draw the buffer immediately.
    fn present(&mut self) {
        let waveform = self.waveform.load(Ordering::Relaxed);
        let repaint = self.shown.update(&self.view, 96, waveform);
        if repaint == Repaint::Everything {
            self.image = None;
            self.panel = plan(&self.view, 96).unwrap_or_default();
        }
        if self.view.is_empty() {
            // Nothing to show: destroy the surface entirely. KWin (and others)
            // do not reliably re-display a layer surface that was unmapped with
            // a null buffer, so we recreate a fresh one on the next show.
            self.destroy_layer();
            self.needs_redraw = false;
            return;
        }
        let size = (self.panel.width as u32, self.panel.height as u32);
        if repaint != Repaint::Nothing {
            self.drawn = false;
        }

        // No surface yet (first show, after a hide, or after the compositor
        // closed it): create one sized to the content and wait for the
        // compositor's configure before drawing.
        if self.layer.is_none() {
            if self
                .recreate_after
                .is_some_and(|deadline| Instant::now() < deadline)
            {
                // Keep the redraw pending; tick() retries after the backoff.
                self.needs_redraw = true;
                return;
            }
            self.create_layer(size.0, size.1);
            self.needs_redraw = true;
            return;
        }

        // Surface created but not yet acked: wait for the configure event, which
        // will attach the buffer itself.
        if !self.configured {
            self.needs_redraw = true;
            return;
        }

        if self.mapped && self.drawn && size == (self.width, self.height) {
            self.needs_redraw = false;
            return;
        }

        // A resize must go through a configure round.
        if size != (self.width, self.height) {
            if let Some(layer) = &self.layer {
                self.pending_size = Some(size);
                layer.set_size(size.0, size.1);
                layer.commit();
            }
            self.needs_redraw = true;
            return;
        }

        self.draw_buffer(waveform);
    }

    fn create_layer(&mut self, width: u32, height: u32) {
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some("smalltalkai"),
            None,
        );
        let input_region = match Region::new(&self.compositor) {
            Ok(region) => region,
            Err(error) => {
                tracing::warn!(%error, "overlay: failed to create input region");
                self.recreate_after = Some(Instant::now() + CLOSED_RETRY_MAX);
                return;
            }
        };
        layer.set_input_region(Some(input_region.wl_region()));
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_exclusive_zone(-1);
        layer.set_margin(MARGIN_TOP, 0, 0, 0);
        layer.set_size(width, height);
        layer.commit();
        self.layer = Some(layer);
        self.recreate_after = None;
        self._input_region = Some(input_region);
        self.width = width;
        self.height = height;
        self.pending_size = None;
        self.configured = false;
        self.mapped = false;
        self.drawn = false;
        tracing::debug!(width, height, "overlay: created layer surface");
    }

    /// Destroy the layer surface so it is fully removed from the compositor (no
    /// leftover region that could still be blurred). A fresh one is created on
    /// the next show.
    fn destroy_layer(&mut self) {
        if self.layer.is_some() {
            tracing::debug!("overlay: destroying layer surface (hide)");
        }
        self.layer = None;
        self._input_region = None;
        self.mapped = false;
        self.configured = false;
        self.drawn = false;
    }

    fn draw_buffer(&mut self, waveform: u32) {
        // Text is shaped once; the running bars only repaint themselves.
        match &mut self.image {
            Some(image) => {
                paint_bars(image, &self.panel, waveform);
            }
            None => self.image = render_surface(&self.panel, waveform),
        }
        let stride = self.width as i32 * 4;
        let Ok((buffer, canvas)) = self.pool.create_buffer(
            self.width as i32,
            self.height as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };

        if let Some(surface) = &mut self.image {
            surface.flush();
            if let Ok(data) = surface.data() {
                let len = canvas.len().min(data.len());
                canvas[..len].copy_from_slice(&data[..len]);
            }
        }
        let Some(layer) = self.layer.as_ref() else {
            return;
        };
        layer
            .wl_surface()
            .damage_buffer(0, 0, self.width as i32, self.height as i32);
        let _ = buffer.attach_to(layer.wl_surface());
        layer.commit();
        if !self.mapped {
            tracing::debug!(width = self.width, height = self.height, "overlay: mapped");
        }
        self.mapped = true;
        self.closed_retry = CLOSED_RETRY_INITIAL;
        self.drawn = true;
        self.needs_redraw = false;
    }
}

impl CompositorHandler for LayerOverlay {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        self.needs_redraw = true;
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LayerOverlay {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        // An output returned (lid opened, monitor reconnected): a surface the
        // compositor closed can be shown again right away.
        if self.recreate_after.take().is_some() {
            tracing::debug!("overlay: output added; recreating closed surface");
            self.closed_retry = CLOSED_RETRY_INITIAL;
            self.needs_redraw = true;
            self.draw_if_ready();
        }
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for LayerOverlay {
    /// The compositor closes a layer surface when its output goes away (for
    /// example KWin disabling a laptop panel when the lid closes) or when no
    /// output can host it. That only ends this surface: destroy it and create
    /// a new one for current or later content. Exiting the overlay thread here
    /// left every later recording without a visible indicator.
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        tracing::info!(
            retry_ms = self.closed_retry.as_millis() as u64,
            "overlay: compositor closed the layer surface; will recreate it"
        );
        self.destroy_layer();
        self.recreate_after = Some(Instant::now() + self.closed_retry);
        self.closed_retry = (self.closed_retry * 2).min(CLOSED_RETRY_MAX);
        self.needs_redraw = true;
        self.arm_timer();
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        let requested = self
            .pending_size
            .take()
            .unwrap_or((self.width, self.height));
        (self.width, self.height) = resolved_configured_size(configure.new_size, requested);
        self.configured = true;
        // The compositor has acked our size; attach a buffer now to map at the
        // confirmed size, or destroy the surface if there is nothing to show.
        // Commands can change the text while a configure is in flight. Never
        // copy a newer, differently sized Cairo surface into the old SHM buffer:
        // the differing strides would scramble every row. Request the current
        // plan's size through the normal presentation path instead.
        self.needs_redraw = true;
        self.present();
    }
}

/// A zero layer-shell configure dimension means the compositor accepted the
/// size requested by the client. Preserve that pending request so a notice
/// growing from the compact visualizer size is not rendered into the old,
/// smaller buffer and clipped.
fn resolved_configured_size(configured: (u32, u32), requested: (u32, u32)) -> (u32, u32) {
    (
        if configured.0 == 0 {
            requested.0
        } else {
            configured.0
        },
        if configured.1 == 0 {
            requested.1
        } else {
            configured.1
        },
    )
}

#[cfg(test)]
mod tests {
    use super::resolved_configured_size;

    #[test]
    fn zero_configure_dimensions_keep_the_requested_notice_size() {
        assert_eq!(resolved_configured_size((0, 0), (518, 68)), (518, 68));
        assert_eq!(resolved_configured_size((500, 0), (518, 68)), (500, 68));
    }
}

impl ShmHandler for LayerOverlay {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_dispatch2!(LayerOverlay);
delegate_registry!(LayerOverlay);

impl ProvidesRegistryState for LayerOverlay {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}
