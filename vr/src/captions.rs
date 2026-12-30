//! Live subtitles in front of the eyes. They look as in the settings, and rest while the head
//! moves a little.
use crate::openvr::{flag, OpenVr};
use crate::panel::Panel;
use crate::pose::{Follow, Pose};
use crate::texture::Card;
use anyhow::Result;
use smalltalkai::config::AppConfig;
use smalltalkai::subtitles::live::Caption;
use smalltalkai::subtitles::panel::Look;
use smalltalkai::subtitles::rows::Rows;
use smalltalkai::subtitles::window::render;
use smalltalkai::subtitles::Words;

const WIDE: u32 = 1000;
const HIGH: u32 = 400;
/// About 40 letters fit in a line, each as high as 1.5 degrees of the view.
const TEXT_SIZE: u32 = 33;
/// As wide as this many times the distance: 34 degrees.
const WIDTH: f32 = 0.62;
/// The user's own words are this many degrees below the subtitles.
const BELOW: f32 = 7.0;

pub struct Captions {
    words: Words,
    panel: Panel,
    follow: Follow,
    caption: Caption,
    rows: Rows,
    look: Look,
    moving: bool,
    pixels: Vec<u32>,
}
/// The user's colours and edges, but the size that fits a headset.
fn look(config: &AppConfig, words: Words) -> Look {
    let subtitles = words.of(config);
    Look {
        text_size: TEXT_SIZE,
        lines: (subtitles.lines as usize).min(if words == Words::Own { 2 } else { 5 }),
        // The headset's own transparency is for the whole panel.
        transparency: 0,
        locked: true,
        ..Look::new(subtitles, "")
    }
}
/// All lines have their place at the lower edge of the panel, so no word jumps when one is added.
fn paint(rows: &mut Rows, caption: &Caption, look: &Look, into: &mut Vec<u32>) -> bool {
    into.clear();
    into.resize((WIDE * HIGH) as usize, 0);
    let Some((wide, high, pixels)) = render(rows, caption, look, WIDE as i32, false) else {
        return false;
    };
    let skipped = high.saturating_sub(HIGH);
    let top = HIGH.saturating_sub(high);
    let rows = pixels.chunks(wide as usize).skip(skipped as usize);
    for (row, line) in into.chunks_mut(WIDE as usize).skip(top as usize).zip(rows) {
        let count = line.len().min(row.len());
        row[..count].copy_from_slice(&line[..count]);
    }
    true
}

impl Captions {
    pub fn new(vr: &OpenVr, card: &Card, config: &AppConfig, words: Words) -> Result<Self> {
        let overlay = vr.create(
            match words {
                Words::Others => "smalltalkai.subtitles",
                Words::Own => "smalltalkai.own_words",
            },
            "SmallTalkAI",
        )?;
        vr.set_flag(overlay, flag::PREMULTIPLIED, true)?;
        let mut captions = Self {
            words,
            panel: Panel::new(vr, card, overlay, (WIDE, HIGH), 10)?,
            follow: Follow::default(),
            caption: Caption::default(),
            rows: Rows::default(),
            look: look(config, words),
            moving: false,
            pixels: Vec::new(),
        };
        captions.configure(vr, card, config)?;
        Ok(captions)
    }
    pub fn configure(&mut self, vr: &OpenVr, card: &Card, config: &AppConfig) -> Result<()> {
        let far = config.vr.subtitles_distance as f32 / 100.0;
        let size = config.vr.subtitles_size as f32 / 100.0;
        self.panel.set_width(vr, WIDTH * far * size)?;
        self.panel
            .set_transparency(vr, config.vr.subtitles_transparency)?;
        let look = look(config, self.words);
        if self.look != look {
            self.look = look;
            self.redraw(vr, card)?;
        }
        Ok(())
    }
    pub fn show(&mut self, vr: &OpenVr, card: &Card, caption: Caption) -> Result<()> {
        if self.caption == caption {
            return Ok(());
        }
        self.caption = caption;
        self.redraw(vr, card)
    }
    fn redraw(&mut self, vr: &OpenVr, card: &Card) -> Result<()> {
        if paint(&mut self.rows, &self.caption, &self.look, &mut self.pixels) {
            self.panel.draw(vr, card, &self.pixels, (0, HIGH))?;
        } else {
            self.panel.show(vr, false)?;
        }
        Ok(())
    }
    pub fn is_shown(&self) -> bool {
        self.panel.is_shown()
    }
    pub fn is_moving(&self) -> bool {
        self.moving
    }
    pub fn step(&mut self, vr: &OpenVr, head: &Pose, config: &AppConfig, ms: f64) -> Result<()> {
        if self.caption.is_empty() {
            return Ok(());
        }
        if !self.panel.is_shown() {
            // Begins where the eyes are now.
            self.follow = Follow::default();
        }
        let far = config.vr.subtitles_distance as f32 / 100.0;
        // The last line is at this height, and the others are above it.
        let half =
            WIDTH * config.vr.subtitles_size as f32 / 100.0 * HIGH as f32 / WIDE as f32 / 2.0;
        let height = config.vr.subtitles_height as f32
            - match self.words {
                Words::Others => 0.0,
                Words::Own => BELOW,
            };
        let above = height.to_radians() + half.atan();
        let seconds = (ms / 1000.0).min(0.1) as f32;
        let (pose, moved) = self.follow.step(head, far, above, seconds);
        self.moving = moved;
        if moved {
            self.panel.place(vr, pose)?;
        }
        self.panel.show(vr, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_line_does_not_move_the_first_one() {
        let look = look(&AppConfig::default(), Words::Others);
        let rows = |text: &str| {
            let caption = Caption {
                settled: text.into(),
                unsure: String::new(),
            };
            let mut pixels = Vec::new();
            assert!(paint(&mut Rows::default(), &caption, &look, &mut pixels));
            let drawn: Vec<usize> = pixels
                .chunks(WIDE as usize)
                .enumerate()
                .filter(|(_, row)| row.iter().any(|pixel| pixel >> 24 > 0))
                .map(|(at, _)| at)
                .collect();
            (drawn[0], drawn[drawn.len() - 1])
        };
        let one = rows("hello there");
        let two = rows(&"hello there ".repeat(6));
        assert!(
            one.1 + 30 < two.1,
            "there is no second line: {one:?} {two:?}"
        );
        assert!(one.0.abs_diff(two.0) <= 12, "{one:?} {two:?}");
        assert!(two.1 as u32 > HIGH - 60);
    }
}
