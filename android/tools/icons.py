"""Generate the app's key icons.

Usage: python android/tools/icons.py

Each icon is a few lines on a 24 by 24 grid, in one colour. They become vector drawables, so they
are smooth at every size and Android can tint them. Settings gets those of the rows that can be changed, and the
VR keyboard those of its keys.
"""
from pathlib import Path

RES = Path(__file__).resolve().parents[1] / "app/src/main/res"

# Lines, and with "fill:" in front, solid shapes. The corners are square, like the windows.
GLYPHS = {
    "copy": ["M9 8h11v13H9z", "M15 8V3H4v13h5"],
    "cut": ["M7 3l9.2 13.2", "M17 3L7.8 16.2", "M6 15.5a2.75 2.75 0 1 0 0.01 0z", "M18 15.5a2.75 2.75 0 1 0 0.01 0z"],
    "paste": ["M8 5H4v16h16V5h-4", "M8 3h8v4H8z", "M8 12h8M8 16h8"],
    "select": ["M3 7V3h4M17 3h4v4M21 17v4h-4M7 21H3v-4", "M7 9h10M7 12h10M7 15h6"],
    "undo": ["M8 4L3.5 8.5L8 13", "M4 8.5h10a5.5 5.5 0 0 1 0 11H8"],
    "repeat": ["M17 2l4 4l-4 4", "M3 12V6h17", "M7 22l-4-4l4-4", "M21 12v6H4"],
    "settings": ["M4 6h8M18 6h2M4 12h2M12 12h8M4 18h9M19 18h1", "M12 3.5h5v5h-5z", "M6.5 9.5h5v5h-5z", "M13.5 15.5h5v5h-5z"],
    "shift": ["M12 3.5L3.5 12H8v5h8v-5h4.5z", "M8 21h8"],
    "record": ["M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3z", "M5.5 11a6.5 6.5 0 0 0 13 0", "M12 17.5V21M8 21h8"],
    "stop": ["fill:M5 5h14v14H5z"],
    "delete": ["M8.5 5H21v14H8.5L2.5 12z", "M11.5 9l6 6M17.5 9l-6 6"],
    "back": ["M2.5 5h19v11h-19z", "M6 8.5h1M9.7 8.5h1M13.4 8.5h1M17 8.5h1M8 12.5h8", "M9 19.5l3 2.5l3-2.5"],
    "keyboard": ["M2 6h20v12H2z", "M6 10h1M9.7 10h1M13.4 10h1M17 10h1M8 14h8"],
    "space": ["M4 10v5h16v-5"],
    "enter": ["M20 5v8H5", "M9.5 8L4.5 13l5 5"],
    "send": ["M4 4l17 8L4 20l3-8z", "M7 12h8"],
    "search": ["M10.5 4a6.5 6.5 0 1 0 0.01 0z", "M15.3 15.3L21 21"],
    "go": ["M4 12h15", "M13 6l6 6l-6 6"],
    "done": ["M4 12.5l5.5 5.5L20 6.5"],
    "next": ["M3 12h12", "M10 6.5l5.5 5.5L10 17.5", "M20 5v14"],
    "close": ["M5 5l14 14M19 5L5 19"],
    "minimize": ["M5 18h14"],
    "hand_left": ["M3 3v18", "M21 7H8", "M11.5 3.5L8 7l3.5 3.5", "M7.5 14h5v6h-5zM16 14h5v6h-5z"],
    "full": ["M3 12h18", "M7.5 7.5L3 12l4.5 4.5M16.5 7.5L21 12l-4.5 4.5"],
    "subtitles": ["M3 5h18v14H3z", "M6.5 11.5h4M13 11.5h4.5M6.5 15h7M16 15h1.5"],
    "say": ["M3 4h18v13H11.5L7 21v-4H3z", "M7 8.5h10M7 12.5h6"],
    "lock": ["M5 11h14v10H5z", "M8 11V7.5a4 4 0 0 1 8 0V11", "M12 15v2.5"],
    "screenshot": ["M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5", "M7.5 10.5v3h2l3 2.5v-8l-3 2.5z", "M15.5 9.5a3.5 3.5 0 0 1 0 5"],
    "screenshot_copy": ["M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5", "M10.5 10.5H17V17h-6.5z", "M13.5 10.5V7H7v6.5h3.5"],
    "play": ["fill:M6 4l14 8L6 20z"],
    "pause": ["fill:M6 4h4v16H6zM14 4h4v16h-4z"],
    "previous": ["fill:M20 4v16L8 12z", "M5 4v16"],
    "share": ["M8 9H5v12h14V9h-3", "M12 15V3", "M8 6.5L12 2.8l4 3.7"],
    "emoji": ["M12 3a9 9 0 1 0 0.01 0z", "M8 14.5c2 2.7 6 2.7 8 0", "fill:M8 8.5h2v2.5H8zM14 8.5h2v2.5h-2z"],
    "clipboard": ["M8 5H4v16h7M16 5h4v5", "M8 3h8v4H8z", "M17 12a4.5 4.5 0 1 0 0.01 0z", "M17 14.2v2.5h2"],
    "key": ["M7.5 8a4 4 0 1 0 0.01 0z", "M11.5 12H21v4M17 12v3"],
    "pin": ["M8 3h8M9.5 3v7L6 14h12l-3.5-4V3", "M12 14v7"],
    "menu": ["fill:M4 10.5h3v3H4zM10.5 10.5h3v3h-3zM17 10.5h3v3h-3z"],
    "size": ["M4 10V4h6M4 4l7 7", "M20 14v6h-6M20 20l-7-7"],
    "recent": ["M12 3.5a8.5 8.5 0 1 0 0.01 0z", "M12 7.5V12l3.5 2"],
    "people": ["M8 12V6.5a1.3 1.3 0 0 1 2.6 0V11V4.8a1.3 1.3 0 0 1 2.6 0V11V6a1.3 1.3 0 0 1 2.6 0v6V8.8a1.3 1.3 0 0 1 2.6 0V15a6 6 0 0 1-6 6c-3 0-4.5-1.5-6-4l-2.3-4a1.3 1.3 0 0 1 2.2-1.4z"],
    "animals": ["M12 12c-2.5 0-5 3-5 5.2c0 3 3 2 5 2s5 1 5-2c0-2.2-2.5-5.2-5-5.2z", "M5.5 9.5v2M9.5 5.5v2.5M14.5 5.5v2.5M18.5 9.5v2"],
    "food": ["M4 10a8 5.5 0 0 1 16 0z", "M3.5 13.5h17", "M4.5 17h15v1a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"],
    "travel": ["M4 17v-5l2-5.5h12l2 5.5v5z", "M4 12h16", "M6 17v2.5M18 17v2.5M7.5 14.5h1M15.5 14.5h1"],
    "activities": ["M12 3.5a8.5 8.5 0 1 0 0.01 0z", "M12 8.5l3.5 2.5l-1.3 4h-4.4l-1.3-4z", "M12 3.5v5M4 10l4.5 1M20 10l-4.5 1M7 19l2.8-4M17 19l-2.8-4"],
    "objects": ["M9 17c0-2.5-3-3.5-3-7.5a6 6 0 0 1 12 0c0 4-3 5-3 7.5z", "M9.5 20.5h5"],
    "symbols": ["M12 20C5 15 3.5 12 3.5 8.8a4.3 4.3 0 0 1 8.5-1.3a4.3 4.3 0 0 1 8.5 1.3C20.5 12 19 15 12 20z"],
    "flags": ["M5 21V4h13l-2.5 4.5L18 13H5"],
    "go_back": ["M20 12H5", "M11 6l-6 6l6 6"],
    "shift_on": ["fill:M12 3.5L3 12.5H8V17h8v-4.5h5z"],
    "shift_lock": ["fill:M12 2.5L3 11.5H8V16h8v-4.5h5zM8 18.5h8v2.5H8z"],
    "download": ["M12 3v12", "M7 10.5l5 5l5-5", "M4 20h16"],
}

# Keys that only the desktop's keyboard in VR has.
SPEAKER = "fill:M2.5 9h4l5-4.5v15L6.5 15h-4z"
LENS = ["M10 4a6.5 6.5 0 1 0 0.01 0z", "M15 15L21 21"]
DESKTOP = {
    "volume_down": [SPEAKER, "M15 9.5a3.5 3.5 0 0 1 0 5"],
    "volume_up": [SPEAKER, "M15 9.5a3.5 3.5 0 0 1 0 5", "M17.5 6.5a7.5 7.5 0 0 1 0 11"],
    "mute": [SPEAKER, "M15.5 9.5l5 5M20.5 9.5l-5 5"],
    "play_pause": ["fill:M3 5l9 7l-9 7z", "fill:M14 5h2.5v14H14zM18.5 5H21v14h-2.5z"],
    "windows": ["fill:M3 3h8v8H3zM13 3h8v8h-8zM3 13h8v8H3zM13 13h8v8h-8z"],
    "print_screen": ["M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5", "M12 8.5a3.5 3.5 0 1 0 0.01 0z"],
    "menu_key": ["M5 3h14v18H5z", "M8.5 8h7M8.5 12h7M8.5 16h7"],
    "smaller": [*LENS, "M7 10.5h6"],
    "larger": [*LENS, "M7 10.5h6M10 7.5v6"],
    "narrower": ["M12 4v16", "M2 12h6.5M5.5 8.5L9 12l-3.5 3.5", "M22 12h-6.5M18.5 8.5L15 12l3.5 3.5"],
    "wider": ["M12 4v16", "M9 12H2.5M5.5 8.5L2 12l3.5 3.5", "M15 12h6.5M18.5 8.5L22 12l-3.5 3.5"],
    # A checkerboard is what pictures show behind them where they are transparent.
    "fainter": ["M4 4h16v16H4z", "fill:M4 4h5.3v5.3H4zM14.7 4H20v5.3h-5.3zM9.3 9.3h5.4v5.4H9.3zM4 14.7h5.3V20H4zM14.7 14.7H20V20h-5.3z"],
    "clearer": ["fill:M3 3h18v18H3z"],
    "reset": ["M4.5 3.5v5.5H10", "M5 9a7.7 7.7 0 1 1-0.6 5"],
    "flatter": ["M3 8h18v8.5H3z"],
    "bent": ["M3 5.5c5.5 3.5 12.5 3.5 18 0v10c-5.5 3.5-12.5 3.5-18 0z"],
    "float": ["M3 4h14v9H3z", "M20.500 9v10.500H8"],
    "watch": ["M6.5 7h11v10h-11z", "M9 7V2.5h6V7M9 17v4.5h6V17", "M12 9.8V12.2h2.2"],
    "lock": ["M5 11h14v9.5H5z", "M8 11V7.500a4 4 0 0 1 8 0V11"],
    "unlock": ["M5 11h14v9.5H5z", "M8 11V7a4 4 0 0 1 7.700-1.500"],
    "move": ["M12 3v18M3 12h18", "M9 5.5l3-3l3 3M9 18.5l3 3l3-3M5.5 9l-3 3l3 3M18.5 9l3 3l-3 3"],
}

# These are other icons turned around.
MIRRORED = {"redo": "undo", "hand_right": "hand_left", "skip": "previous"}

# The buttons of the rows that can be changed (`android.top_bar`, `vr.keyboard_bar`) and are pictures.
BUTTONS = {
    "talk": "record", "repeat": "repeat", "emoji": "emoji", "clipboard": "clipboard", "hand_left": "hand_left",
    "hand_right": "hand_right", "settings": "settings", "undo": "undo", "redo": "redo", "select_all": "select",
    "cut": "cut", "copy": "copy", "paste": "paste", "win": "windows", "print_screen": "print_screen",
    "menu": "menu_key", "play_pause": "play_pause", "previous": "previous", "next": "skip", "mute": "mute",
    "volume_down": "volume_down", "volume_up": "volume_up",
}
# What the VR keyboard draws.
IN_VR = [
    "record", "repeat", "emoji", "undo", "redo", "select", "cut", "copy", "paste", "delete", "shift", "shift_on",
    "shift_lock", "menu", "enter", "space", "keyboard", "close", "search", "subtitles", "previous", "skip",
    "recent", "people", "animals", "food", "travel", "activities", "objects", "symbols", "flags", *DESKTOP,
]
VR = Path(__file__).resolve().parents[2] / "vr/src/key_icons.rs"
SETTINGS = Path(__file__).resolve().parents[2] / "settings/src/key_icons.rs"


def lines(name: str) -> list[str]:
    name = MIRRORED.get(name, name)
    return GLYPHS.get(name) or DESKTOP[name]


def path(line: str) -> str:
    if line.startswith("fill:"):
        return f'<path android:fillColor="#ffffff" android:pathData="{line[5:]}" />'
    return (f'<path android:strokeColor="#ffffff" android:strokeWidth="1.8" android:strokeLineCap="square" '
            f'android:strokeLineJoin="miter" android:pathData="{line}" />')


def write_glyph(name: str, file: str = "", color: str = "#ffffff") -> None:
    shapes = "\n        ".join(path(line) for line in GLYPHS[MIRRORED.get(name, name)]).replace("#ffffff", color)
    turn = ' android:pivotX="12" android:scaleX="-1"' if name in MIRRORED else ""
    (RES / "drawable" / f"{file or 'key_' + name}.xml").write_text(f'''<!-- Drawn in android/tools/icons.py. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
    <group{turn}>
        {shapes}
    </group>
</vector>
''', encoding="utf-8", newline="\n")


def svg(name: str) -> str:
    def shape(line: str) -> str:
        if line.startswith("fill:"):
            return f'<path d="{line[5:]}" fill="currentColor"/>'
        return f'<path d="{line}" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="square"/>'
    body = "".join(map(shape, lines(name)))
    return f'<g transform="translate(24 0) scale(-1 1)">{body}</g>' if name in MIRRORED else body


def write_settings() -> None:
    icons = "".join(f"""    Icon {{
        name: "{button}",
        view: 24.0,
        body: r#"{svg(name)}"#,
    }},
""" for button, name in BUTTONS.items())
    SETTINGS.write_text(f"""//! Made by android/tools/icons.py: the pictures on the buttons above the letters.
use rune::Icon;

pub static KEY_ICONS: &[Icon] = &[
{icons}];
""", encoding="utf-8", newline="\n")


def write_vr() -> None:
    def icon(name: str) -> str:
        shapes = "".join(f'        ({str(line.startswith("fill:")).lower()}, "{line.removeprefix("fill:")}"),\n'
                         for line in lines(name))
        return (f"pub static {name.upper()}: Icon = Icon {{\n    mirrored: {str(name in MIRRORED).lower()},\n"
                f"    lines: &[\n{shapes}    ],\n}};\n")
    VR.write_text("//! Made by android/tools/icons.py: the pictures on the keys, the same as on the phone.\n"
                  "use crate::icons::Icon;\n\n" + "".join(map(icon, IN_VR)), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    write_vr()
    write_settings()
    for old in (RES / "drawable").glob("key_*.xml"):
        old.unlink()
    for each in (*GLYPHS, *MIRRORED):
        write_glyph(each)
    # The app icon of Type to talk.
    write_glyph("say", "talk_icon", "#22508A")
