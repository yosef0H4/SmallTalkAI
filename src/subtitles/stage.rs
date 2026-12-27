//! The subtitle picture on Linux with its buttons, and what the pointer does to them. The Wayland
//! and X11 windows only put it on the screen.
use super::live::Caption;
use super::panel::{
    finish, height_of, padding, shown, text_width, wrap, Grab, Handles, Look, Part, Place, Touched,
    BUTTON, SETTLED_MASK, UNSURE_MASK,
};

const FONT: &str = "Tahoma, Noto Sans, Noto Sans Arabic, Noto Sans CJK SC, sans-serif";

pub enum Command {
    Show(Caption),
    Look(Look),
}

pub struct Image {
    pub surface: cairo::ImageSurface,
    pub size: (i32, i32),
    line_height: i32,
}

pub struct Stage {
    look: Look,
    caption: Caption,
    /// Width and height.
    pub screen: (i32, i32),
    /// Left edge, lower edge and width in pixels of the screen.
    at: (i32, i32, i32),
    height: i32,
    /// The buttons, or none while it is locked.
    handles: Handles,
    /// Where the picture starts on the screen: it holds the box and its buttons.
    pub origin: (i32, i32),
    grab: Option<Grab>,
    pub image: Option<Image>,
}
impl Stage {
    pub fn new(look: Look, screen: (i32, i32)) -> Self {
        Self {
            look,
            caption: Caption::default(),
            screen,
            at: (0, 0, 0),
            height: 0,
            handles: Handles::NONE,
            origin: (0, 0),
            grab: None,
            image: None,
        }
    }

    pub fn handle(&mut self, command: Command) {
        match command {
            Command::Show(caption) => self.caption = caption,
            Command::Look(look) => {
                self.look = look;
                self.grab = None;
            }
        }
    }

    /// Draws `image` again. It is gone when there is nothing to show.
    pub fn draw(&mut self) {
        if self.grab.is_none() {
            self.at = self.look.place.on(self.screen);
        }
        let Some(caption) = shown(&self.caption, &self.look, false) else {
            self.image = None;
            return;
        };
        let pulled = self
            .grab
            .as_ref()
            .is_some_and(|grab| grab.part == Part::Resize);
        let image = paint(&caption, &self.look, self.at.2, pulled);
        if let Some(image) = image.and_then(|image| self.with_buttons(image)) {
            self.image = Some(image);
        }
    }

    /// Left, top, right and bottom of what takes clicks in the picture. Nothing tells about a
    /// pointer that goes through a window, so the buttons show all the time and not only while it
    /// points at the words.
    pub fn buttons(&self) -> Vec<(i32, i32, i32, i32)> {
        if self.look.locked {
            return Vec::new();
        }
        let (left, top, ..) = self.handles.bounds();
        self.handles
            .all()
            .map(|(_, area)| (area.0 - left, area.1 - top, area.2 - left, area.3 - top))
            .to_vec()
    }

    /// The box with its buttons around it, as one picture.
    fn with_buttons(&mut self, image: Image) -> Option<Image> {
        let (left, bottom, _) = self.at;
        self.height = image.size.1;
        let at = (left, (bottom - image.size.1).max(0));
        if self.look.locked {
            self.handles = Handles::NONE;
            self.origin = at;
            return Some(image);
        }
        self.handles = Handles::new(at, image.size, BUTTON, self.screen);
        let bounds = self.handles.bounds();
        self.origin = (at.0 + bounds.0, at.1 + bounds.1);
        let size = (bounds.2 - bounds.0, bounds.3 - bounds.1);
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1).ok()?;
        {
            let context = cairo::Context::new(&surface).ok()?;
            let (x, y) = (f64::from(-bounds.0), f64::from(-bounds.1));
            context.set_source_surface(&image.surface, x, y).ok()?;
            context.paint().ok()?;
        }
        surface.flush();
        let stride = surface.stride() as usize / 4;
        {
            let mut data = surface.data().ok()?;
            // SAFETY: as in `paint`.
            let (before, pixels, _) = unsafe { data.align_to_mut::<u32>() };
            if !before.is_empty() {
                return None;
            }
            self.handles.draw(pixels, stride);
        }
        Some(Image {
            surface,
            size,
            line_height: image.line_height,
        })
    }

    /// The left button went down at a place on the screen. True when it changed the picture.
    pub fn press(&mut self, at: (i32, i32), touched: &dyn Fn(Touched)) -> bool {
        if self.look.locked {
            return false;
        }
        let bounds = self.handles.bounds();
        let inside = (
            at.0 - self.origin.0 + bounds.0,
            at.1 - self.origin.1 + bounds.1,
        );
        match self.handles.at(inside.0, inside.1) {
            Some(Part::Lock) => {
                self.look.locked = true;
                touched(Touched::Locked);
                true
            }
            Some(part) => {
                self.grab = Some(Grab {
                    part,
                    from: at,
                    at: self.at,
                    // Pulling starts with room for every line.
                    height: match (part, &self.image) {
                        (Part::Resize, Some(image)) => {
                            height_of(self.look.lines, image.line_height)
                        }
                        _ => self.height,
                    },
                });
                false
            }
            None => false,
        }
    }

    pub fn drag(&mut self, to: (i32, i32)) -> bool {
        let (Some(grab), Some(image)) = (&self.grab, &self.image) else {
            return false;
        };
        (self.at, self.look.lines) =
            grab.moved(to, self.look.lines, image.line_height, self.screen);
        true
    }

    pub fn release(&mut self, touched: &dyn Fn(Touched)) -> bool {
        if self.grab.take().is_none() {
            return false;
        }
        let (left, bottom, width) = self.at;
        self.look.place = Place::of(left, bottom, width, self.screen);
        touched(Touched::Moved(self.look.place, self.look.lines));
        true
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

fn paint(caption: &Caption, look: &Look, width: i32, held: bool) -> Option<Image> {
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
    let lines = wrap(
        caption,
        text_width(width, line_height),
        look.lines,
        |text| layout(&measure, text, false, look.text_size).pixel_size().0,
    );
    let count = if held { look.lines } else { lines.len() } as i32;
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
                    f64::from(height - pad_y - (lines.len() - index) as i32 * line_height),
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
        finish(pixels, stride, (width, height), look, line_height, held);
    }
    Some(Image {
        surface,
        size: (width, height),
        line_height,
    })
}

/// Draws without a compositor: width, height and `0xAARRGGBB` premultiplied pixels.
pub fn render(
    caption: &Caption,
    look: &Look,
    width: i32,
    held: bool,
) -> Option<(u32, u32, Vec<u32>)> {
    let caption = shown(caption, look, held)?;
    let mut image = paint(&caption, look, width, held)?;
    let data = image.surface.data().ok()?;
    let pixels = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| u32::from_ne_bytes(*pixel));
    Some((image.size.0 as u32, image.size.1 as u32, pixels.collect()))
}
