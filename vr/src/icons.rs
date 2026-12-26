//! Draws the pictures of `key_icons`: lines on a grid of 24 by 24, in one colour.
use crate::draw::Picture;
use zeno::{Cap, Fill, Join, Mask, Stroke, Style, Transform};

const GRID: f32 = 24.0;
const THICK: f32 = 1.8;

#[derive(Debug, PartialEq)]
pub struct Icon {
    pub mirrored: bool,
    /// Whether it is a solid shape rather than a line, and its path as in an SVG file.
    pub lines: &'static [(bool, &'static str)],
}
impl Icon {
    /// Around a middle, `size` pixels high.
    pub fn draw(&self, picture: &mut Picture, middle: (f32, f32), size: f32, color: u32) {
        let pixels = size.ceil().max(1.0) as usize;
        let scale = size / GRID;
        let transform = if self.mirrored {
            Transform::new(-scale, 0.0, 0.0, scale, size, 0.0)
        } else {
            Transform::scale(scale, scale)
        };
        let (left, top) = (
            (middle.0 - size / 2.0).round(),
            (middle.1 - size / 2.0).round(),
        );
        let mut mask = vec![0; pixels * pixels];
        for (solid, path) in self.lines {
            let style: Style = if *solid {
                Fill::NonZero.into()
            } else {
                (*Stroke::new(THICK).cap(Cap::Square).join(Join::Miter)).into()
            };
            mask.fill(0);
            Mask::new(*path)
                .style(style)
                .transform(Some(transform))
                .size(pixels as u32, pixels as u32)
                .render_into(&mut mask, None);
            picture.mask(&mask, pixels, (left, top), color);
        }
    }
}
