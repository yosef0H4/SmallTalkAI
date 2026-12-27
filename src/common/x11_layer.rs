//! A picture above every other window, for desktops without Wayland layers: GNOME, which shows it
//! through XWayland, and X11 itself.
use anyhow::{Context, Result};
use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::wl_registry::{self, WlRegistry},
    Dispatch, QueueHandle,
};
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::{
    randr::ConnectionExt as _,
    shape::SK,
    xfixes::ConnectionExt as _,
    xproto::{
        AtomEnum, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
        CreateWindowAux, EventMask, ImageFormat, PropMode, Rectangle, StackMode, VisualClass,
        WindowClass,
    },
    Event,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Whether the Wayland desktop can keep a surface above the windows by itself.
pub fn wayland_has_layers() -> bool {
    struct Registry;
    impl Dispatch<WlRegistry, GlobalListContents> for Registry {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &wayland_client::Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    let Ok(connection) = wayland_client::Connection::connect_to_env() else {
        return false;
    };
    registry_queue_init::<Registry>(&connection).is_ok_and(|(globals, _)| {
        globals.contents().with_list(|all| {
            all.iter()
                .any(|global| global.interface == "zwlr_layer_shell_v1")
        })
    })
}

/// Left, top, width and height of the main monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub at: (i32, i32),
    pub size: (i32, i32),
}

pub struct Layer {
    connection: RustConnection,
    root: u32,
    window: u32,
    context: u32,
    depth: u8,
    mapped: bool,
}

impl Layer {
    /// Clicks go through the window except in the areas given to [`Self::take_clicks`].
    pub fn open(name: &str) -> Result<Self> {
        let (connection, index) = x11rb::connect(None).context("connecting to the X11 server")?;
        let screen = &connection.setup().roots[index];
        let root = screen.root;
        // With a value for transparency per pixel where the server has it.
        let (depth, visual) = screen
            .allowed_depths
            .iter()
            .filter(|depth| depth.depth == 32)
            .flat_map(|depth| &depth.visuals)
            .find(|visual| visual.class == VisualClass::TRUE_COLOR)
            .map_or((screen.root_depth, screen.root_visual), |visual| {
                (32, visual.visual_id)
            });
        let colormap = connection.generate_id()?;
        connection.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        let window = connection.generate_id()?;
        connection
            .create_window(
                depth,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                // The window manager leaves such a window alone, so it never takes the keyboard.
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .border_pixel(0)
                    .colormap(colormap)
                    .event_mask(
                        EventMask::BUTTON_PRESS
                            | EventMask::BUTTON_RELEASE
                            | EventMask::BUTTON1_MOTION,
                    ),
            )?
            .check()
            .context("creating the window")?;
        let atom = |name: &str| -> Result<u32> {
            Ok(connection
                .intern_atom(false, name.as_bytes())?
                .reply()?
                .atom)
        };
        connection.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            name.as_bytes(),
        )?;
        connection.change_property32(
            PropMode::REPLACE,
            window,
            atom("_NET_WM_WINDOW_TYPE")?,
            AtomEnum::ATOM,
            &[atom("_NET_WM_WINDOW_TYPE_NOTIFICATION")?],
        )?;
        let context = connection.generate_id()?;
        connection.create_gc(context, window, &CreateGCAux::new())?;
        connection.xfixes_query_version(5, 0)?.reply()?;
        let layer = Self {
            root,
            window,
            context,
            depth,
            mapped: false,
            connection,
        };
        layer.take_clicks(&[])?;
        Ok(layer)
    }

    pub fn connection(&self) -> &RustConnection {
        &self.connection
    }

    pub fn monitor(&self) -> Result<Monitor> {
        let monitors = self.connection.randr_get_monitors(self.root, true)?.reply();
        let monitors = monitors.map(|all| all.monitors).unwrap_or_default();
        let main = monitors.iter().find(|one| one.primary);
        if let Some(main) = main.or(monitors.first()) {
            return Ok(Monitor {
                at: (main.x.into(), main.y.into()),
                size: (main.width.into(), main.height.into()),
            });
        }
        let all = self.connection.get_geometry(self.root)?.reply()?;
        Ok(Monitor {
            at: (0, 0),
            size: (all.width.into(), all.height.into()),
        })
    }

    /// `areas` are left, top, right and bottom in the window.
    pub fn take_clicks(&self, areas: &[(i32, i32, i32, i32)]) -> Result<()> {
        let areas: Vec<_> = areas
            .iter()
            .map(|area| Rectangle {
                x: area.0 as i16,
                y: area.1 as i16,
                width: (area.2 - area.0) as u16,
                height: (area.3 - area.1) as u16,
            })
            .collect();
        let region = self.connection.generate_id()?;
        self.connection.xfixes_create_region(region, &areas)?;
        self.connection
            .xfixes_set_window_shape_region(self.window, SK::INPUT, 0, 0, region)?;
        self.connection.xfixes_destroy_region(region)?;
        Ok(())
    }

    /// `pixels` are rows of premultiplied `0xAARRGGBB` without gaps.
    pub fn show(&mut self, at: (i32, i32), size: (i32, i32), pixels: &[u8]) -> Result<()> {
        let (width, height) = (size.0 as u16, size.1 as u16);
        let row = usize::from(width) * 4;
        anyhow::ensure!(
            row > 0 && pixels.len() >= row * usize::from(height),
            "the picture is too small"
        );
        // The server draws a window's background itself, whenever a part has to be drawn again.
        let picture = self.connection.generate_id()?;
        self.connection
            .create_pixmap(self.depth, picture, self.window, width, height)?;
        let rows = (self.connection.maximum_request_bytes() - 64) / row;
        for (part, pixels) in pixels[..row * usize::from(height)]
            .chunks(rows.max(1) * row)
            .enumerate()
        {
            self.connection.put_image(
                ImageFormat::Z_PIXMAP,
                picture,
                self.context,
                width,
                (pixels.len() / row) as u16,
                0,
                (part * rows) as i16,
                0,
                self.depth,
                pixels,
            )?;
        }
        self.connection.change_window_attributes(
            self.window,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().background_pixmap(picture),
        )?;
        self.connection.free_pixmap(picture)?;
        self.connection.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .x(at.0)
                .y(at.1)
                .width(u32::from(width))
                .height(u32::from(height))
                .stack_mode(StackMode::ABOVE),
        )?;
        if !self.mapped {
            self.connection.map_window(self.window)?;
            self.mapped = true;
        }
        self.connection.clear_area(false, self.window, 0, 0, 0, 0)?;
        self.connection.flush()?;
        Ok(())
    }

    pub fn hide(&mut self) -> Result<()> {
        if self.mapped {
            self.connection.unmap_window(self.window)?;
            self.connection.flush()?;
            self.mapped = false;
        }
        Ok(())
    }

    /// The next thing that happened, without waiting. An error means that the server is gone.
    pub fn event(&self) -> Result<Option<Event>> {
        Ok(self.connection.poll_for_event()?)
    }
}
