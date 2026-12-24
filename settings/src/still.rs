//! Rune's elements, with every change shown at once.
//!
//! `El::instant_changes` covers places and sizes; colours follow each element's own spring.

use rune::{El, IntoTextStr, Spring};

pub fn el() -> El {
    rune::el().motion(Spring::NONE)
}
pub fn row() -> El {
    rune::row().motion(Spring::NONE)
}
pub fn col() -> El {
    rune::col().motion(Spring::NONE)
}
pub fn text(content: impl IntoTextStr) -> El {
    rune::text(content).motion(Spring::NONE)
}
