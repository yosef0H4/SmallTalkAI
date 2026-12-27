//! Wayland-free drawing for the Linux tooltip.
//!
//! Layout, colours, icons and bars come from the shared panel; Pango measures
//! and shapes the text.

use super::overlay_font::{ensure_registered, ICON_FAMILY};
use super::overlay_model::OverlayView;
use super::overlay_panel::{layout, palette, Canvas, MeasureText, Panel, TextRole};
use super::PreviewImage;

// JetBrains Mono is SIL OFL licensed; the chain works without it installed.
const FONT: &str = "JetBrainsMono Nerd Font, JetBrains Mono, monospace 12";
const ARABIC_FONT: &str = "Noto Sans Arabic, JetBrains Mono, sans-serif 12";
const KEY_FONT: &str = "JetBrains Mono 10";
const LINE_SPACING_PX: i32 = 2;

pub const MAX_WIDTH: u32 = 560;
pub const MAX_HEIGHT: u32 = 420;

struct PangoText<'a> {
    context: &'a cairo::Context,
    right_to_left: bool,
}

impl PangoText<'_> {
    fn layout(&self, text: &str, role: TextRole, width: i32) -> pango::Layout {
        let bundled_fonts = ensure_registered();
        let layout = pangocairo::functions::create_layout(self.context);
        let body = role == TextRole::Body;
        layout.set_text(text);
        let (direction, alignment, language) = if self.right_to_left && body {
            (pango::Direction::Rtl, pango::Alignment::Right, "ar")
        } else {
            (pango::Direction::Ltr, pango::Alignment::Left, "en")
        };
        layout.context().set_base_dir(direction);
        layout
            .context()
            .set_language(Some(&pango::Language::from_string(language)));
        layout.set_auto_dir(false);
        layout.set_alignment(alignment);
        // Notices stay readable: long text wraps and is never ellipsized.
        layout.set_ellipsize(pango::EllipsizeMode::None);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_width(if body { width * pango::SCALE } else { -1 });
        layout.set_spacing(LINE_SPACING_PX * pango::SCALE);
        let mut font = pango::FontDescription::from_string(match role {
            TextRole::Body if self.right_to_left => ARABIC_FONT,
            TextRole::Body => FONT,
            TextRole::ShortcutKeys => KEY_FONT,
            TextRole::ShortcutIcon => "emoji 12",
        });
        if role == TextRole::ShortcutIcon && bundled_fonts {
            font.set_family(ICON_FAMILY);
            font.set_size(14 * pango::SCALE);
            // Keep the shared emoji codepoints while drawing the bundled glyphs.
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrInt::new_fallback(false));
            layout.set_attributes(Some(&attributes));
        }
        layout.set_font_description(Some(&font));
        layout
    }
}

impl MeasureText for PangoText<'_> {
    fn measure(&mut self, text: &str, role: TextRole, max_width: i32) -> (i32, i32) {
        self.layout(text, role, max_width).pixel_size()
    }
}

fn new_surface(width: i32, height: i32) -> Option<cairo::ImageSurface> {
    cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()
}

/// Sizes and places everything but the live bar heights.
pub(super) fn plan(view: &OverlayView, dpi: u32) -> Option<Panel> {
    if view.is_empty() {
        return None;
    }
    let surface = new_surface(1, 1)?;
    let context = cairo::Context::new(&surface).ok()?;
    let mut text = PangoText {
        context: &context,
        right_to_left: view.locale == crate::localization::Locale::Ar,
    };
    let available = (MAX_WIDTH as i32, MAX_HEIGHT as i32);
    Some(layout(view, dpi, available, &mut text))
}

fn with_canvas(surface: &mut cairo::ImageSurface, paint: impl FnOnce(&mut Canvas)) -> Option<()> {
    surface.flush();
    let stride = surface.stride() as usize / 4;
    let mut data = surface.data().ok()?;
    // SAFETY: Cairo aligns ARGB32 rows to 32-bit pixels, and every bit pattern
    // is a valid u32.
    let (before, pixels, after) = unsafe { data.align_to_mut::<u32>() };
    if !before.is_empty() || !after.is_empty() {
        return None;
    }
    paint(&mut Canvas { pixels, stride });
    Some(())
}

pub(super) fn render_surface(panel: &Panel, waveform: u32) -> Option<cairo::ImageSurface> {
    let mut surface = new_surface(panel.width, panel.height)?;
    with_canvas(&mut surface, |canvas| canvas.paint_frame(panel))?;
    {
        let context = cairo::Context::new(&surface).ok()?;
        let ink = palette(panel.look).ink;
        let channel = |shift: u32| f64::from((ink >> shift) & 255) / 255.0;
        context.set_source_rgb(channel(16), channel(8), channel(0));
        let text = PangoText {
            context: &context,
            right_to_left: panel.right_to_left,
        };
        for item in &panel.text {
            let layout = text.layout(&item.text, item.role, item.rect.width);
            context.move_to(f64::from(item.rect.x), f64::from(item.rect.y));
            pangocairo::functions::show_layout(&context, &layout);
        }
    }
    paint_bars(&mut surface, panel, waveform)?;
    Some(surface)
}

/// Updates a rendered surface without shaping its text again.
pub(super) fn paint_bars(
    surface: &mut cairo::ImageSurface,
    panel: &Panel,
    waveform: u32,
) -> Option<()> {
    with_canvas(surface, |canvas| canvas.paint_bars(panel, waveform))
}

/// Renders without a compositor, for tests and screenshots.
pub(super) fn render_preview(view: &OverlayView, _dpi: u32, waveform: u32) -> Option<PreviewImage> {
    // The layer surface is drawn at scale 1 and scaled by the compositor.
    let panel = plan(view, 96)?;
    let mut surface = render_surface(&panel, waveform)?;
    let mut image = PreviewImage {
        width: panel.width as u32,
        height: panel.height as u32,
        pixels: Vec::new(),
    };
    with_canvas(&mut surface, |canvas| {
        image.pixels = canvas
            .pixels
            .chunks(canvas.stride)
            .flat_map(|row| &row[..panel.width as usize])
            .copied()
            .collect();
    })?;
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::super::overlay_model::Look;
    use super::super::overlay_model::{
        pack_waveform, NoticeLevel, OverlayPrimary, RecordingIndicators,
    };
    use super::*;
    use crate::localization::Locale;
    use pango::prelude::FontExt;

    fn view(primary: OverlayPrimary, notice: &str, locale: Locale) -> OverlayView {
        OverlayView::new(
            primary,
            Some((NoticeLevel::Info, notice)),
            RecordingIndicators::default(),
            locale,
        )
    }

    #[test]
    fn every_theme_is_opaque_with_a_closed_outline_and_bars() {
        for look in Look::ALL {
            let mut view = view(OverlayPrimary::Recording, "Next page · ready", Locale::En);
            view.look = look;
            let image = render_preview(&view, 96, pack_waveform(1.0)).unwrap();
            let pixel = |x: u32, y: u32| image.pixels[(y * image.width + x) as usize] & 0xff_ffff;
            let colors = palette(look);
            for x in 0..image.width {
                assert_eq!(pixel(x, 0), colors.outline);
                assert_eq!(pixel(x, image.height - 1), colors.outline);
            }
            assert_eq!(pixel(image.width - 1, 5), colors.outline);
            assert_eq!(pixel(2, 2), colors.background);
            assert!(image.pixels.iter().all(|pixel| pixel >> 24 == 255));
            assert!(image
                .pixels
                .iter()
                .any(|pixel| pixel & 0xff_ffff == colors.bars));
        }
    }

    #[test]
    fn shortcut_icons_use_the_bundled_font_without_clipping() {
        let bindings = crate::shortcuts::ACTIONS
            .iter()
            .map(|action| (action.id.to_owned(), "Meta+Ctrl+Shift+Z".to_owned()))
            .collect();
        let surface = new_surface(1, 1).unwrap();
        let context = cairo::Context::new(&surface).unwrap();
        for locale in [Locale::En, Locale::Ar] {
            let mut view = view(OverlayPrimary::Recording, "", locale);
            view.add_shortcuts(&crate::shortcuts::summary(&bindings, locale));
            let panel = plan(&view, 96).unwrap();
            assert!(panel.height < MAX_HEIGHT as i32);
            let text = PangoText {
                context: &context,
                right_to_left: panel.right_to_left,
            };
            let mut icons = 0;
            for item in &panel.text {
                assert!(item.rect.x >= 0 && item.rect.right() <= panel.width);
                let layout = text.layout(&item.text, item.role, item.rect.width);
                assert_eq!(layout.unknown_glyphs_count(), 0, "{}", item.text);
                if item.role == TextRole::ShortcutIcon {
                    icons += 1;
                    let line = layout.lines().into_iter().next().unwrap();
                    let font = line.runs()[0].item().analysis().font();
                    assert_eq!(font.describe().family().as_deref(), Some(ICON_FAMILY));
                }
            }
            assert_eq!(icons, bindings_count(&view));
        }
    }

    fn bindings_count(view: &OverlayView) -> usize {
        view.shortcuts.matches(" \u{2066}[").count()
    }

    #[test]
    fn arabic_font_and_bidi_render_without_missing_glyphs() {
        let surface = new_surface(1, 1).unwrap();
        let context = cairo::Context::new(&surface).unwrap();
        let text = PangoText {
            context: &context,
            right_to_left: true,
        };
        let layout = text.layout("جارٍ تحميل النموذج — model-q8.gguf", TextRole::Body, 400);
        assert_eq!(layout.unknown_glyphs_count(), 0);
        assert_eq!(layout.context().base_dir(), pango::Direction::Rtl);
        let view = view(OverlayPrimary::Transcribing, "النموذج جاهز", Locale::Ar);
        let panel = plan(&view, 96).unwrap();
        assert!(panel
            .text
            .iter()
            .any(|item| item.text.contains("جارٍ تحويل الكلام")));
        assert!(panel.width <= MAX_WIDTH as i32 && panel.height <= MAX_HEIGHT as i32);
    }
}
