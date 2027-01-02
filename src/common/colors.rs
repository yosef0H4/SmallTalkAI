//! The app's colours, as 0xRRGGBB. Settings, the dictation overlay and the VR keyboard take them
//! from here. Android has its own copy in Kotlin, and a test below compares the two.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    /// The surface of windows and buttons.
    pub face: u32,
    /// The two light edges of something raised, outside and inside.
    pub hi: u32,
    pub lt: u32,
    /// The two dark edges of something raised, inside and outside.
    pub sh: u32,
    pub dk: u32,
    /// Behind text that can be edited.
    pub field: u32,
    pub ink: u32,
    /// Text that matters less.
    pub off: u32,
    pub blue: u32,
    /// The light blue of a slider's handle.
    pub thumb: u32,
    /// Ctrl, and what it does.
    pub hint: u32,
}
pub const LIGHT: Colors = Colors {
    face: 0xDAD6D0,
    hi: 0xFFFEFA,
    lt: 0xE9E6E1,
    sh: 0x8E8A8C,
    dk: 0x1D1C26,
    field: 0xFFFDF6,
    ink: 0x17161F,
    off: 0x6A666C,
    blue: 0x22508A,
    thumb: 0xB4C9E4,
    hint: 0x22508A,
};
pub const DARK: Colors = Colors {
    face: 0x383746,
    hi: 0x6D6B80,
    lt: 0x494859,
    sh: 0x242330,
    dk: 0x101018,
    field: 0x1F1E2A,
    ink: 0xF7F3EA,
    off: 0xABA8B6,
    blue: 0x3B7AB8,
    thumb: 0xA9C6E6,
    hint: 0x8FC0F2,
};
/// Black, for screens that turn black pixels off. The outer edges are light, or a button would
/// have none below it.
pub const OLED: Colors = Colors {
    face: 0x000000,
    hi: 0x5C5A70,
    lt: 0x1C1B24,
    sh: 0x121118,
    dk: 0x34323F,
    field: 0x000000,
    ink: 0xF7F3EA,
    off: 0x9A97A6,
    blue: 0x2F669E,
    thumb: 0xA9C6E6,
    hint: 0x8FC0F2,
};
pub const ON_BLUE: u32 = 0xFFFDF6;
pub const ON_THUMB: u32 = 0x17161F;
/// Behind something that throws away.
pub const RED: u32 = 0xB8444E;
/// The dot that says a model is in memory, on a light and on a dark surface.
pub const LOADED: u32 = 0x1F8A43;
pub const LOADED_ON_DARK: u32 = 0x4CC36F;

/// How much of pixel (`x`, `y`) of an app icon of `size` pixels the dot covers, and how much the
/// dot together with the gap around it, both 0 to 1. The tray icons of both desktops and the
/// tooltip have the same one.
pub fn loaded_dot(x: i32, y: i32, size: i32) -> (f32, f32) {
    let size = size as f32;
    let (radius, gap) = (size * 0.21, size * 0.07);
    let center = size - radius;
    let distance = (x as f32 + 0.5 - center).hypot(y as f32 + 0.5 - center);
    let covered = |radius: f32| (radius - distance + 0.5).clamp(0.0, 1.0);
    (covered(radius), covered(radius + gap))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `off` is left out: Android's keys are other surfaces, so its value differs.
    #[test]
    fn android_has_the_same_colors() {
        let kotlin = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/android/app/src/main/java/ai/smalltalk/android/Theme.kt"
        ));
        for (name, colors, loaded) in [
            ("light", LIGHT, LOADED),
            ("dark", DARK, LOADED_ON_DARK),
            ("oled", OLED, LOADED_ON_DARK),
        ] {
            let start = kotlin.find(&format!("val {name} = Palette(")).unwrap();
            let palette = &kotlin[start..];
            for (part, color) in [
                ("face", colors.face),
                ("hi", colors.hi),
                ("lt", colors.lt),
                ("sh", colors.sh),
                ("dk", colors.dk),
                ("field", colors.field),
                ("ink", colors.ink),
                ("blue", colors.blue),
                ("thumb", colors.thumb),
                ("loaded", loaded),
            ] {
                let marker = format!(" {part} = c(0x");
                let at = palette.find(&marker).unwrap() + marker.len();
                let theirs = u32::from_str_radix(&palette[at..at + 6], 16).unwrap();
                assert_eq!(theirs, color, "{name} {part}: {theirs:06X} {color:06X}");
            }
        }
        for color in [ON_BLUE, ON_THUMB, RED, DARK.hint] {
            assert!(kotlin.contains(&format!("0xFF{color:06X}")), "{color:06X}");
        }
    }
}
