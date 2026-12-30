//! The subtitle picture on Linux with its buttons, and what the pointer does to them. The Wayland
//! and X11 windows only put it on the screen.
use super::live::Caption;
use super::panel::{
    finish, height_of, padding, shown, text_width, Grab, Handles, Look, Part, Place, Touched,
    BUTTON, SETTLED_MASK, UNSURE_MASK,
};
use super::rows::{Rows, Slide};

const FONT: &str = "Tahoma, Noto Sans, Noto Sans Arabic, Noto Sans CJK SC, sans-serif";

pub enum Command {
    Show(Caption),
    Look(Look),
}

pub struct Image {
    pub surface: cairo::ImageSurface,
    pub size: (i32, i32),
}
/// The words with their box, and maybe the line that is leaving it above.
struct Painted {
    surface: cairo::ImageSurface,
    height: i32,
    above: i32,
    line_height: i32,
}

pub struct Stage {
    look: Look,
    caption: Caption,
    /// Width and height.
    pub screen: (i32, i32),
    /// Left edge, lower edge and width of the room for all lines, in pixels of the screen.
    at: (i32, i32, i32),
    rows: Rows,
    slide: Slide,
    painted: Option<Painted>,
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
            rows: Rows::default(),
            slide: Slide::default(),
            painted: None,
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
            self.painted = None;
            self.rows = Rows::default();
            self.slide.stop();
            return;
        };
        let pulled = self
            .grab
            .as_ref()
            .is_some_and(|grab| grab.part == Part::Resize);
        let (rows, slide) = (&mut self.rows, &mut self.slide);
        let painted = paint(rows, slide, &caption, &self.look, self.at.2, pulled);
        if painted.is_some() {
            self.painted = painted;
            self.compose();
        }
    }

    /// Whether the text is on its way up, so [`Self::slide`] has to be called again.
    pub fn slides(&self) -> bool {
        self.painted.as_ref().is_some_and(|one| one.above > 0)
    }
    /// Makes `image` with the text as far up as it is by now.
    pub fn slide(&mut self) {
        if self.slide.runs() {
            self.compose();
        } else {
            // Once more, without the line that left.
            self.draw();
        }
    }
    fn compose(&mut self) {
        let Some(painted) = self.painted.take() else {
            return;
        };
        let from = painted.above - self.slide.left(painted.above);
        if let Some(image) = self.with_buttons(&painted, from) {
            self.image = Some(image);
        }
        self.painted = Some(painted);
    }
    /// How high the box is with all lines.
    fn full(&self) -> i32 {
        let line_height = self.painted.as_ref().map_or(1, |one| one.line_height);
        height_of(self.look.lines, line_height)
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

    /// The box, which begins at `from`, with its buttons around it, as one picture.
    fn with_buttons(&mut self, painted: &Painted, from: i32) -> Option<Image> {
        let (left, bottom, width) = self.at;
        let area = (width, painted.height - painted.above);
        // The first line has its place from the start, so the next ones do not move it.
        let full = height_of(self.look.lines, painted.line_height);
        let at = (left, (bottom - full).max(0));
        self.handles = if self.look.locked {
            Handles::NONE
        } else {
            Handles::new(at, area, BUTTON, self.screen)
        };
        let bounds = match self.look.locked {
            true => (0, 0, area.0, area.1),
            false => self.handles.bounds(),
        };
        self.origin = (at.0 + bounds.0, at.1 + bounds.1);
        let size = (bounds.2 - bounds.0, bounds.3 - bounds.1);
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, size.0, size.1).ok()?;
        {
            let context = cairo::Context::new(&surface).ok()?;
            let (x, y) = (f64::from(-bounds.0), f64::from(-bounds.1));
            let up = y - f64::from(from);
            context.set_source_surface(&painted.surface, x, up).ok()?;
            context.rectangle(x, y, f64::from(area.0), f64::from(area.1));
            context.fill().ok()?;
        }
        surface.flush();
        if self.look.locked {
            return Some(Image { surface, size });
        }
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
        Some(Image { surface, size })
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
                    height: self.full(),
                });
                false
            }
            None => false,
        }
    }

    pub fn drag(&mut self, to: (i32, i32)) -> bool {
        let (Some(grab), Some(painted)) = (&self.grab, &self.painted) else {
            return false;
        };
        (self.at, self.look.lines) =
            grab.moved(to, self.look.lines, painted.line_height, self.screen);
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

fn paint(
    rows: &mut Rows,
    slide: &mut Slide,
    caption: &Caption,
    look: &Look,
    width: i32,
    held: bool,
) -> Option<Painted> {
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
    let wide = |text: &str| layout(&measure, text, false, look.text_size).pixel_size().0;
    let up = rows.update(caption, text_width(width, line_height), look.lines, wide);
    if held {
        slide.stop();
    } else if up > 0 {
        slide.start();
    }
    let lines = rows.newest(look.lines + usize::from(slide.runs()), wide);
    let above = lines.len().saturating_sub(look.lines) as i32 * line_height;
    let count = if held { look.lines } else { lines.len() };
    let height = height_of(count.max(1), line_height);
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
        finish(pixels, stride, (width, height), look, line_height, held);
    }
    Some(Painted {
        surface,
        height,
        above,
        line_height,
    })
}

/// Draws without a compositor: width, height and `0xAARRGGBB` premultiplied pixels. It is as high
/// as all lines, and nothing is where there are none yet.
pub fn render(
    rows: &mut Rows,
    caption: &Caption,
    look: &Look,
    width: i32,
    held: bool,
) -> Option<(u32, u32, Vec<u32>)> {
    let caption = shown(caption, look, held)?;
    let slide = &mut Slide::default();
    let mut painted = paint(rows, slide, &caption, look, width, held)?;
    slide.stop();
    let full = height_of(look.lines, painted.line_height);
    let data = painted.surface.data().ok()?;
    let pixels = data.as_chunks::<4>().0.iter();
    let mut pixels: Vec<u32> = pixels
        .skip((width * painted.above) as usize)
        .map(|pixel| u32::from_ne_bytes(*pixel))
        .collect();
    pixels.resize((width * full) as usize, 0);
    Some((width as u32, full as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(stage: &mut Stage) -> ((i32, i32), (i32, i32), Vec<u8>) {
        let origin = stage.origin;
        let image = stage.image.as_mut().unwrap();
        image.surface.flush();
        (origin, image.size, image.surface.data().unwrap().to_vec())
    }

    #[test]
    fn the_text_goes_up_in_the_same_place_and_ends_like_one_that_never_moved() {
        for locked in [true, false] {
            let look = Look {
                lines: 2,
                locked,
                ..Look::new(&Default::default(), "")
            };
            let show = |stage: &mut Stage, settled: &str| {
                stage.handle(Command::Show(Caption {
                    settled: settled.into(),
                    unsure: String::new(),
                }));
                stage.draw();
            };
            let mut stage = Stage::new(look.clone(), (1920, 1080));
            show(&mut stage, "one\n");
            let first = stage.origin;
            show(&mut stage, "one\ntwo");
            assert_eq!(stage.origin, first, "a second line moves the first");
            assert!(!stage.slides());
            show(&mut stage, "one\ntwo\nthree");
            assert!(stage.slides());
            let moving = pixels(&mut stage);
            std::thread::sleep(std::time::Duration::from_millis(250));
            stage.slide();
            assert!(!stage.slides());
            let ended = pixels(&mut stage);
            let mut still = Stage::new(look, (1920, 1080));
            show(&mut still, "two\nthree");
            assert!(!still.slides());
            assert!(ended == pixels(&mut still), "locked: {locked}");
            assert_eq!((moving.0, moving.1), (ended.0, ended.1));
            assert!(moving.2 != ended.2);
        }
    }
}
