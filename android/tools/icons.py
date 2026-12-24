"""Generate the app's key icons.

Usage: python android/tools/icons.py

Each icon is a few lines on a 24 by 24 grid, in one colour. They become vector drawables, so they
are smooth at every size and Android can tint them.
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
    "lock": ["M5 11h14v10H5z", "M8 11V7.5a4 4 0 0 1 8 0V11", "M12 15v2.5"],
    "screenshot": ["M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5", "M7.5 10.5v3h2l3 2.5v-8l-3 2.5z", "M15.5 9.5a3.5 3.5 0 0 1 0 5"],
    "screenshot_copy": ["M3 8V3h5M16 3h5v5M21 16v5h-5M8 21H3v-5", "M10.5 10.5H17V17h-6.5z", "M13.5 10.5V7H7v6.5h3.5"],
    "play": ["fill:M6 4l14 8L6 20z"],
    "pause": ["fill:M6 4h4v16H6zM14 4h4v16h-4z"],
    "previous": ["fill:M20 4v16L8 12z", "M5 4v16"],
    "share": ["M8 9H5v12h14V9h-3", "M12 15V3", "M8 6.5L12 2.8l4 3.7"],
    "download": ["M12 3v12", "M7 10.5l5 5l5-5", "M4 20h16"],
}

# These are other icons turned around.
MIRRORED = {"redo": "undo", "hand_right": "hand_left", "skip": "previous"}


def path(line: str) -> str:
    if line.startswith("fill:"):
        return f'<path android:fillColor="#ffffff" android:pathData="{line[5:]}" />'
    return (f'<path android:strokeColor="#ffffff" android:strokeWidth="1.8" android:strokeLineCap="square" '
            f'android:strokeLineJoin="miter" android:pathData="{line}" />')


def write_glyph(name: str) -> None:
    shapes = "\n        ".join(path(line) for line in GLYPHS[MIRRORED.get(name, name)])
    turn = ' android:pivotX="12" android:scaleX="-1"' if name in MIRRORED else ""
    (RES / "drawable" / f"key_{name}.xml").write_text(f'''<!-- Drawn in android/tools/icons.py. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
    <group{turn}>
        {shapes}
    </group>
</vector>
''', encoding="utf-8", newline="\n")


if __name__ == "__main__":
    for old in (RES / "drawable").glob("key_*.xml"):
        old.unlink()
    for each in (*GLYPHS, *MIRRORED):
        write_glyph(each)
