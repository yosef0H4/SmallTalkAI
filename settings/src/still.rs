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

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Tx};

    struct Test {
        row: fn() -> El,
        on: bool,
    }
    fn view(s: &Test, _: &mut Cx<Test>) -> El {
        let color = crate::kit::hx(if s.on { 0x0000FF } else { 0xFFFFFF });
        let row = (s.row)().key("row").size(20.0, 20.0).fill(color);
        rune::col()
            .size(40.0, 40.0)
            .child(row.on_press(|s: &mut Test, _: &mut Tx| s.on = true))
            .instant_changes()
    }
    /// What is drawn right after a change of colour, and long after it.
    fn after_change(row: fn() -> El) -> [String; 2] {
        let start = Test { row, on: false };
        let mut window = rune::runtime::Runtime::new(start, view, (40.0, 40.0), Env::default());
        window.frame(0.0);
        window.pointer_down(10.0, 10.0);
        window.pointer_up(10.0, 10.0);
        window.frame(0.0);
        assert!(window.state.on);
        [0.016, 5.0].map(|seconds| {
            window.frame(seconds);
            format!("{:?}", window.instances())
        })
    }
    #[test]
    fn colours_change_at_once() {
        let [soon, late] = after_change(super::row);
        assert_eq!(soon, late);
        let [soon, late] = after_change(rune::row);
        assert_ne!(soon, late, "Rune no longer fades; this module can go");
    }
}
