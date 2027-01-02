"""Draws the tray icon that says "a model is in memory": the app's icon with a green dot.

Run it again when ahk/icons/smalltalkai.ico changes. The dot has the place, size and color of
`loaded_dot` and `LOADED_ON_DARK` in src/common/colors.rs, which draws it in the tooltip. Needs Pillow.
"""
import io
import math
import re
import struct
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
ICONS = ROOT / "ahk/icons"


def dotted(image: Image.Image, color: tuple[int, int, int]) -> Image.Image:
    size = image.width
    radius, gap = size * 0.21, size * 0.07
    center = size - radius
    result = image.convert("RGBA")
    pixels = result.load()
    for y in range(size):
        for x in range(size):
            distance = math.hypot(x + 0.5 - center, y + 0.5 - center)
            dot, hole = (min(1, max(0, edge - distance + 0.5)) for edge in (radius, radius + gap))
            if not hole:
                continue
            *old, alpha = pixels[x, y]
            # Around the dot the icon is cut away, so it stands out on every taskbar.
            rest = alpha / 255 * (1 - hole)
            total = dot + rest * (1 - dot)
            mixed = [round((c * dot + o * rest * (1 - dot)) / total) if total else 0 for c, o in zip(color, old)]
            pixels[x, y] = (*mixed, round(total * 255))
    return result


def main() -> None:
    source = (ROOT / "src/common/colors.rs").read_text(encoding="utf-8")
    value = int(re.search(r"LOADED_ON_DARK: u32 = 0x([0-9A-Fa-f_]+)", source)[1].replace("_", ""), 16)
    color = (value >> 16, value >> 8 & 255, value & 255)
    with Image.open(ICONS / "smalltalkai.ico") as icon:
        images = [dotted(icon.ico.getimage(size), color) for size in sorted(icon.ico.sizes())]
    # Written by hand: Pillow would shrink one picture for all sizes, which blurs the small ones.
    parts = []
    for image in images:
        buffer = io.BytesIO()
        image.save(buffer, "PNG", optimize=True)
        parts.append(buffer.getvalue())
    header, offset = struct.pack("<HHH", 0, 1, len(parts)), 6 + 16 * len(parts)
    for image, part in zip(images, parts):
        side = image.width % 256
        header += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(part), offset)
        offset += len(part)
    target = ICONS / "smalltalkai-loaded.ico"
    target.write_bytes(header + b"".join(parts))
    print(f"PASS {target.relative_to(ROOT)}: {len(parts)} sizes")


if __name__ == "__main__":
    main()
