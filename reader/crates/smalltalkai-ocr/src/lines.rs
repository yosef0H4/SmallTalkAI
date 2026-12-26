//! Puts recognized pieces back into lines. The detector often finds each word of a line on its
//! own, above all in terminals, and finds icons that turn out to have no text.

pub struct Piece {
    pub text: String,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Piece {
    pub fn new(text: String, area: &oar_ocr::processors::BoundingBox) -> Self {
        Self {
            text,
            left: area.x_min(),
            top: area.y_min(),
            right: area.x_max(),
            bottom: area.y_max(),
        }
    }
    /// On the same line, and no further away than a space and a letter the detector missed.
    /// Columns stay apart.
    fn follows(&self, before: &Self) -> bool {
        let height = (self.bottom - self.top).min(before.bottom - before.top);
        let shared = self.bottom.min(before.bottom) - self.top.max(before.top);
        let gap = (self.left - before.right).max(before.left - self.right);
        shared >= height * 0.5 && (-height..=height * 1.5).contains(&gap)
    }
}

/// `pieces` are in reading order: from the top, and from the left within a line.
pub fn join(pieces: Vec<Piece>) -> String {
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        if piece.text.trim().is_empty() {
            continue;
        }
        match lines.last_mut() {
            Some(line) if line.last().is_some_and(|last| piece.follows(last)) => line.push(piece),
            _ => lines.push(vec![piece]),
        }
    }
    let line = |mut line: Vec<Piece>| {
        let (arabic, others): (Vec<_>, Vec<_>) = line
            .iter()
            .filter(|piece| piece.text.chars().any(char::is_alphabetic))
            .partition(|piece| right_to_left(&piece.text));
        if arabic.len() > others.len() {
            line.reverse();
        }
        let words: Vec<_> = line.iter().map(|piece| piece.text.trim()).collect();
        words.join(" ")
    };
    lines.into_iter().map(line).collect::<Vec<_>>().join("\n")
}
fn right_to_left(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff))
}

#[cfg(test)]
mod tests {
    use super::{join, Piece};

    /// Pieces 20 tall: text, left, right and top.
    fn read(pieces: &[(&str, f32, f32, f32)]) -> String {
        let piece = |&(text, left, right, top): &(&str, f32, f32, f32)| Piece {
            text: text.to_owned(),
            left,
            top,
            right,
            bottom: top + 20.0,
        };
        join(pieces.iter().map(piece).collect())
    }

    #[test]
    fn words_of_a_line_are_joined_and_lines_stay_apart() {
        assert_eq!(
            read(&[
                ("Reading", 0.0, 70.0, 0.0),
                ("text", 78.0, 110.0, 2.0),
                ("", 111.0, 114.0, 1.0),
                ("works", 118.0, 160.0, 1.0),
                ("Next line", 0.0, 90.0, 24.0),
            ]),
            "Reading text works\nNext line"
        );
    }
    #[test]
    fn a_missed_letter_does_not_break_the_line() {
        assert_eq!(
            read(&[("Readin", 0.0, 60.0, 0.0), ("text", 86.0, 120.0, 0.0)]),
            "Readin text"
        );
    }
    #[test]
    fn columns_are_not_joined() {
        assert_eq!(
            read(&[("Name", 0.0, 40.0, 0.0), ("Size", 200.0, 240.0, 0.0)]),
            "Name\nSize"
        );
    }
    #[test]
    fn arabic_lines_start_at_the_right() {
        assert_eq!(
            read(&[
                ("العالم", 0.0, 60.0, 0.0),
                ("يا", 68.0, 80.0, 0.0),
                ("مرحبا", 88.0, 140.0, 0.0),
            ]),
            "مرحبا يا العالم"
        );
        assert_eq!(
            read(&[("Hello", 0.0, 60.0, 0.0), ("مرحبا", 68.0, 120.0, 0.0)]),
            "Hello مرحبا"
        );
    }
    #[test]
    fn nothing_readable_is_empty() {
        assert_eq!(read(&[(" ", 0.0, 9.0, 0.0)]), "");
    }
}
