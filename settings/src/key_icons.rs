//! Made by android/tools/icons.py: the pictures on the buttons above the letters.
use rune::Icon;

pub static KEY_ICONS: &[Icon] = &[
    Icon {
        name: "talk",
        view: 24.0,
        body: r#"<path d="M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M5.5 11a6.5 6.5 0 0 0 13 0" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M12 17.5V21M8 21h8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "repeat",
        view: 24.0,
        body: r#"<path d="M17 2l4 4l-4 4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M3 12V6h17" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M7 22l-4-4l4-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M21 12v6H4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "emoji",
        view: 24.0,
        body: r#"<path d="M12 3a9 9 0 1 0 0.01 0z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M8 14.5c2 2.7 6 2.7 8 0" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M8 8.5h2v2.5H8zM14 8.5h2v2.5h-2z" fill="currentColor"/>"#,
    },
    Icon {
        name: "clipboard",
        view: 24.0,
        body: r#"<path d="M8 5H4v16h7M16 5h4v5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M8 3h8v4H8z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M17 12a4.5 4.5 0 1 0 0.01 0z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M17 14.2v2.5h2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "hand_left",
        view: 24.0,
        body: r#"<path d="M3 3v18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M21 7H8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M11.5 3.5L8 7l3.5 3.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M7.5 14h5v6h-5zM16 14h5v6h-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "hand_right",
        view: 24.0,
        body: r#"<g transform="translate(24 0) scale(-1 1)"><path d="M3 3v18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M21 7H8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M11.5 3.5L8 7l3.5 3.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M7.5 14h5v6h-5zM16 14h5v6h-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/></g>"#,
    },
    Icon {
        name: "settings",
        view: 24.0,
        body: r#"<path d="M4 6h8M18 6h2M4 12h2M12 12h8M4 18h9M19 18h1" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M12 3.5h5v5h-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M6.5 9.5h5v5h-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M13.5 15.5h5v5h-5z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "undo",
        view: 24.0,
        body: r#"<path d="M8 4L3.5 8.5L8 13" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M4 8.5h10a5.5 5.5 0 0 1 0 11H8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "redo",
        view: 24.0,
        body: r#"<g transform="translate(24 0) scale(-1 1)"><path d="M8 4L3.5 8.5L8 13" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M4 8.5h10a5.5 5.5 0 0 1 0 11H8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/></g>"#,
    },
    Icon {
        name: "select_all",
        view: 24.0,
        body: r#"<path d="M3 7V3h4M17 3h4v4M21 17v4h-4M7 21H3v-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M7 9h10M7 12h10M7 15h6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "cut",
        view: 24.0,
        body: r#"<path d="M7 3l9.2 13.2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M17 3L7.8 16.2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M6 15.5a2.75 2.75 0 1 0 0.01 0z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M18 15.5a2.75 2.75 0 1 0 0.01 0z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "copy",
        view: 24.0,
        body: r#"<path d="M9 8h11v13H9z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M15 8V3H4v13h5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
    Icon {
        name: "paste",
        view: 24.0,
        body: r#"<path d="M8 5H4v16h16V5h-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M8 3h8v4H8z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/><path d="M8 12h8M8 16h8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>"#,
    },
];
