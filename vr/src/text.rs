//! Draws words. Every word is shaped once and kept, as a keyboard shows the same ones all the time.
use cosmic_text::{
    fontdb, Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
    Wrap,
};
use std::collections::HashMap;

/// A finished word: colour and coverage for each pixel, as 0xAARRGGBB without premultiplying.
pub struct Drawn {
    pub wide: usize,
    pub high: usize,
    pub pixels: Vec<u32>,
}

#[derive(PartialEq, Eq, Hash, Clone)]
struct Style {
    text: String,
    size: u32,
    color: u32,
    most: u32,
}

pub struct Text {
    fonts: FontSystem,
    glyphs: SwashCache,
    drawn: HashMap<Style, Drawn>,
    emoji: bool,
}
const MOST_KEPT: usize = 600;

impl Text {
    pub fn new() -> Self {
        let mut database = fontdb::Database::new();
        for font in [
            include_bytes!("../../assets/fonts/NotoSansArabic-Regular.ttf").as_slice(),
            include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf").as_slice(),
        ] {
            database.load_font_data(font.to_vec());
        }
        let mut family = "JetBrains Mono";
        for name in ["segoeui.ttf", "seguisb.ttf", "seguisym.ttf"] {
            if database.load_font_file(windows_fonts().join(name)).is_ok() {
                family = "Segoe UI";
            }
        }
        if cfg!(not(windows)) {
            database.load_system_fonts();
            family = "Noto Sans";
        }
        database.set_sans_serif_family(family);
        Self {
            fonts: FontSystem::new_with_locale_and_db("en-US".into(), database),
            glyphs: SwashCache::new(),
            drawn: HashMap::new(),
            emoji: cfg!(not(windows)),
        }
    }

    /// The emoji are a large font, so it is only read when there is one to draw.
    fn need_emoji(&mut self, text: &str) {
        let has = |c: char| matches!(c as u32, 0x2600..=0x27bf | 0x1f000..=0x1faff);
        if !self.emoji && text.chars().any(has) {
            self.emoji = true;
            let file = windows_fonts().join("seguiemj.ttf");
            if let Err(error) = self.fonts.db_mut().load_font_file(file) {
                tracing::warn!(%error, "no emoji font");
            }
        }
    }

    /// `most` is the widest it may be; longer text is cut off at its start, where it is oldest.
    pub fn draw(&mut self, text: &str, size: f32, color: u32, most: f32) -> &Drawn {
        let style = Style {
            text: text.to_owned(),
            size: size as u32,
            color,
            most: most as u32,
        };
        if self.drawn.len() > MOST_KEPT {
            self.drawn.clear();
        }
        if !self.drawn.contains_key(&style) {
            self.need_emoji(text);
            let drawn = self.shape(text, size, color, most);
            self.drawn.insert(style.clone(), drawn);
        }
        &self.drawn[&style]
    }

    fn shape(&mut self, text: &str, size: f32, color: u32, most: f32) -> Drawn {
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, (size * 1.3).round()));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, None);
        let weight = if size >= 30.0 {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        };
        let looks = Attrs::new().family(Family::SansSerif).weight(weight);
        buffer.set_text(text, &looks, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.fonts, false);
        let wide = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max)
            .ceil();
        let high = (size * 1.3).round() as usize;
        let shown = wide.min(most).max(1.0) as usize;
        // Right-to-left text is oldest at the right.
        let cut = if wide <= most || buffer.layout_runs().any(|run| run.rtl) {
            0
        } else {
            (wide - most) as i32
        };
        let mut pixels = vec![0u32; shown * high];
        let ink = Color::rgb((color >> 16) as u8, (color >> 8) as u8, color as u8);
        buffer.draw(
            &mut self.fonts,
            &mut self.glyphs,
            ink,
            |x, y, w, h, color| {
                for y in y..y + h as i32 {
                    for x in x - cut..x - cut + w as i32 {
                        if x >= 0 && y >= 0 && (x as usize) < shown && (y as usize) < high {
                            let at = &mut pixels[y as usize * shown + x as usize];
                            if u32::from(color.a()) >= *at >> 24 {
                                *at = color.0;
                            }
                        }
                    }
                }
            },
        );
        Drawn {
            wide: shown,
            high,
            pixels,
        }
    }
}

fn windows_fonts() -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::path::PathBuf::from(root).join("Fonts")
}
