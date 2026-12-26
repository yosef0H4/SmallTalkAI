//! Made by android/tools/icons.py: the pictures on the keys, the same as on the phone.
use crate::icons::Icon;

pub static RECORD: Icon = Icon {
    mirrored: false,
    lines: &[
        (
            false,
            "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3z",
        ),
        (false, "M5.5 11a6.5 6.5 0 0 0 13 0"),
        (false, "M12 17.5V21M8 21h8"),
    ],
};
pub static REPEAT: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M17 2l4 4l-4 4"),
        (false, "M3 12V6h17"),
        (false, "M7 22l-4-4l4-4"),
        (false, "M21 12v6H4"),
    ],
};
pub static EMOJI: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 3a9 9 0 1 0 0.01 0z"),
        (false, "M8 14.5c2 2.7 6 2.7 8 0"),
        (true, "M8 8.5h2v2.5H8zM14 8.5h2v2.5h-2z"),
    ],
};
pub static UNDO: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M8 4L3.5 8.5L8 13"),
        (false, "M4 8.5h10a5.5 5.5 0 0 1 0 11H8"),
    ],
};
pub static REDO: Icon = Icon {
    mirrored: true,
    lines: &[
        (false, "M8 4L3.5 8.5L8 13"),
        (false, "M4 8.5h10a5.5 5.5 0 0 1 0 11H8"),
    ],
};
pub static SELECT: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M3 7V3h4M17 3h4v4M21 17v4h-4M7 21H3v-4"),
        (false, "M7 9h10M7 12h10M7 15h6"),
    ],
};
pub static CUT: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M7 3l9.2 13.2"),
        (false, "M17 3L7.8 16.2"),
        (false, "M6 15.5a2.75 2.75 0 1 0 0.01 0z"),
        (false, "M18 15.5a2.75 2.75 0 1 0 0.01 0z"),
    ],
};
pub static COPY: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M9 8h11v13H9z"), (false, "M15 8V3H4v13h5")],
};
pub static PASTE: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M8 5H4v16h16V5h-4"),
        (false, "M8 3h8v4H8z"),
        (false, "M8 12h8M8 16h8"),
    ],
};
pub static DELETE: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M8.5 5H21v14H8.5L2.5 12z"),
        (false, "M11.5 9l6 6M17.5 9l-6 6"),
    ],
};
pub static SHIFT: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M12 3.5L3.5 12H8v5h8v-5h4.5z"), (false, "M8 21h8")],
};
pub static SHIFT_ON: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M12 3.5L3 12.5H8V17h8v-4.5h5z")],
};
pub static SHIFT_LOCK: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M12 2.5L3 11.5H8V16h8v-4.5h5zM8 18.5h8v2.5H8z")],
};
pub static MENU: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M4 10.5h3v3H4zM10.5 10.5h3v3h-3zM17 10.5h3v3h-3z")],
};
pub static ENTER: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M20 5v8H5"), (false, "M9.5 8L4.5 13l5 5")],
};
pub static SEND: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M4 4l17 8L4 20l3-8z"), (false, "M7 12h8")],
};
pub static SPACE: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M4 10v5h16v-5")],
};
pub static CLOSE: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M5 5l14 14M19 5L5 19")],
};
pub static SEARCH: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M10.5 4a6.5 6.5 0 1 0 0.01 0z"),
        (false, "M15.3 15.3L21 21"),
    ],
};
pub static SUBTITLES: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M3 5h18v14H3z"),
        (false, "M6.5 11.5h4M13 11.5h4.5M6.5 15h7M16 15h1.5"),
    ],
};
pub static PREVIOUS: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M20 4v16L8 12z"), (false, "M5 4v16")],
};
pub static SKIP: Icon = Icon {
    mirrored: true,
    lines: &[(true, "M20 4v16L8 12z"), (false, "M5 4v16")],
};
pub static RECENT: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 3.5a8.5 8.5 0 1 0 0.01 0z"),
        (false, "M12 7.5V12l3.5 2"),
    ],
};
pub static PEOPLE: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M8 12V6.5a1.3 1.3 0 0 1 2.6 0V11V4.8a1.3 1.3 0 0 1 2.6 0V11V6a1.3 1.3 0 0 1 2.6 0v6V8.8a1.3 1.3 0 0 1 2.6 0V15a6 6 0 0 1-6 6c-3 0-4.5-1.5-6-4l-2.3-4a1.3 1.3 0 0 1 2.2-1.4z"),
    ],
};
pub static ANIMALS: Icon = Icon {
    mirrored: false,
    lines: &[
        (
            false,
            "M12 12c-2.5 0-5 3-5 5.2c0 3 3 2 5 2s5 1 5-2c0-2.2-2.5-5.2-5-5.2z",
        ),
        (false, "M5.5 9.5v2M9.5 5.5v2.5M14.5 5.5v2.5M18.5 9.5v2"),
    ],
};
pub static FOOD: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M4 10a8 5.5 0 0 1 16 0z"),
        (false, "M3.5 13.5h17"),
        (false, "M4.5 17h15v1a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"),
    ],
};
pub static TRAVEL: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M4 17v-5l2-5.5h12l2 5.5v5z"),
        (false, "M4 12h16"),
        (false, "M6 17v2.5M18 17v2.5M7.5 14.5h1M15.5 14.5h1"),
    ],
};
pub static ACTIVITIES: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 3.5a8.5 8.5 0 1 0 0.01 0z"),
        (false, "M12 8.5l3.5 2.5l-1.3 4h-4.4l-1.3-4z"),
        (
            false,
            "M12 3.5v5M4 10l4.5 1M20 10l-4.5 1M7 19l2.8-4M17 19l-2.8-4",
        ),
    ],
};
pub static OBJECTS: Icon = Icon {
    mirrored: false,
    lines: &[
        (
            false,
            "M9 17c0-2.5-3-3.5-3-7.5a6 6 0 0 1 12 0c0 4-3 5-3 7.5z",
        ),
        (false, "M9.5 20.5h5"),
    ],
};
pub static SYMBOLS: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 20C5 15 3.5 12 3.5 8.8a4.3 4.3 0 0 1 8.5-1.3a4.3 4.3 0 0 1 8.5 1.3C20.5 12 19 15 12 20z"),
    ],
};
pub static FLAGS: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M5 21V4h13l-2.5 4.5L18 13H5")],
};
pub static VOLUME_DOWN: Icon = Icon {
    mirrored: false,
    lines: &[
        (true, "M2.5 9h4l5-4.5v15L6.5 15h-4z"),
        (false, "M15 9.5a3.5 3.5 0 0 1 0 5"),
    ],
};
pub static VOLUME_UP: Icon = Icon {
    mirrored: false,
    lines: &[
        (true, "M2.5 9h4l5-4.5v15L6.5 15h-4z"),
        (false, "M15 9.5a3.5 3.5 0 0 1 0 5"),
        (false, "M17.5 6.5a7.5 7.5 0 0 1 0 11"),
    ],
};
pub static MUTE: Icon = Icon {
    mirrored: false,
    lines: &[
        (true, "M2.5 9h4l5-4.5v15L6.5 15h-4z"),
        (false, "M15.5 9.5l5 5M20.5 9.5l-5 5"),
    ],
};
pub static PLAY_PAUSE: Icon = Icon {
    mirrored: false,
    lines: &[
        (true, "M3 5l9 7l-9 7z"),
        (true, "M14 5h2.5v14H14zM18.5 5H21v14h-2.5z"),
    ],
};
pub static WINDOWS: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M3 3h8v8H3zM13 3h8v8h-8zM3 13h8v8H3zM13 13h8v8h-8z")],
};
pub static PRINT_SCREEN: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5"),
        (false, "M12 8.5a3.5 3.5 0 1 0 0.01 0z"),
    ],
};
pub static MENU_KEY: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M5 3h14v18H5z"),
        (false, "M8.5 8h7M8.5 12h7M8.5 16h7"),
    ],
};
pub static KEYBOARD: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M2 6h20v12H2z"),
        (false, "M6 10h1M9.7 10h1M13.4 10h1M17 10h1M8 14h8"),
    ],
};
pub static SMALLER: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M10 4a6.5 6.5 0 1 0 0.01 0z"),
        (false, "M15 15L21 21"),
        (false, "M7 10.5h6"),
    ],
};
pub static LARGER: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M10 4a6.5 6.5 0 1 0 0.01 0z"),
        (false, "M15 15L21 21"),
        (false, "M7 10.5h6M10 7.5v6"),
    ],
};
pub static NARROWER: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 4v16"),
        (false, "M2 12h6.5M5.5 8.5L9 12l-3.5 3.5"),
        (false, "M22 12h-6.5M18.5 8.5L15 12l3.5 3.5"),
    ],
};
pub static WIDER: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 4v16"),
        (false, "M9 12H2.5M5.5 8.5L2 12l3.5 3.5"),
        (false, "M15 12h6.5M18.5 8.5L22 12l-3.5 3.5"),
    ],
};
pub static FAINTER: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M4 4h16v16H4z"),
        (true, "M4 4h5.3v5.3H4zM14.7 4H20v5.3h-5.3zM9.3 9.3h5.4v5.4H9.3zM4 14.7h5.3V20H4zM14.7 14.7H20V20h-5.3z"),
    ],
};
pub static CLEARER: Icon = Icon {
    mirrored: false,
    lines: &[(true, "M3 3h18v18H3z")],
};
pub static RESET: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M4.5 3.5v5.5H10"),
        (false, "M5 9a7.7 7.7 0 1 1-0.6 5"),
    ],
};
pub static FLATTER: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M3 8h18v8.5H3z")],
};
pub static BENT: Icon = Icon {
    mirrored: false,
    lines: &[(
        false,
        "M3 5.5c5.5 3.5 12.5 3.5 18 0v10c-5.5 3.5-12.5 3.5-18 0z",
    )],
};
pub static CHAT: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M3 4h18v12.5H11L6.5 21v-4.500H3z"),
        (false, "M7.5 10.3h1M11.5 10.3h1M15.5 10.3h1"),
    ],
};
pub static FLOAT: Icon = Icon {
    mirrored: false,
    lines: &[(false, "M3 4h14v9H3z"), (false, "M20.500 9v10.500H8")],
};
pub static WATCH: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M6.5 7h11v10h-11z"),
        (false, "M9 7V2.5h6V7M9 17v4.5h6V17"),
        (false, "M12 9.8V12.2h2.2"),
    ],
};
pub static LOCK: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M5 11h14v10H5z"),
        (false, "M8 11V7.5a4 4 0 0 1 8 0V11"),
        (false, "M12 15v2.5"),
    ],
};
pub static UNLOCK: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M5 11h14v9.5H5z"),
        (false, "M8 11V7a4 4 0 0 1 7.700-1.500"),
    ],
};
pub static MOVE: Icon = Icon {
    mirrored: false,
    lines: &[
        (false, "M12 3v18M3 12h18"),
        (
            false,
            "M9 5.5l3-3l3 3M9 18.5l3 3l3-3M5.5 9l-3 3l3 3M18.5 9l3 3l-3 3",
        ),
    ],
};
