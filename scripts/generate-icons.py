#!/usr/bin/env python3
"""Generates the true-code icon files and the terminal logo bitmap.

The logo is the white SVG mark from the project. This script rasterises the same
polygon into a gradient app icon (PNG and multi-size ICO) and prints the bitmap
that the TUI uses on its welcome and boot screens, so all three stay identical.

Requires Pillow (only when regenerating the assets; true-code itself needs no
Python).

    python scripts/generate-icons.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"

# Polygon of the true-code mark, in the 138 x 138 viewBox of assets/logo.svg.
POLYGON = [
    (0, 53),
    (41, 53),
    (0, 85),
    (0, 138),
    (94, 106),
    (41, 106),
    (41, 53),
    (138, 53),
    (138, 0),
    (0, 0),
]

# Gradient endpoints; they match the "midnight" theme accent and accent_alt.
GRADIENT_FROM = (56, 189, 248)
GRADIENT_TO = (167, 139, 250)
BACKGROUND = (14, 17, 23)


def gradient(t: float) -> tuple[int, int, int]:
    t = max(0.0, min(1.0, t))
    return tuple(
        round(GRADIENT_FROM[i] + (GRADIENT_TO[i] - GRADIENT_FROM[i]) * t) for i in range(3)
    )


def inside(x: float, y: float) -> bool:
    """Even-odd point-in-polygon test."""
    result = False
    count = len(POLYGON)
    for i in range(count):
        x1, y1 = POLYGON[i]
        x2, y2 = POLYGON[(i + 1) % count]
        if (y1 > y) != (y2 > y):
            x_cross = (x2 - x1) * (y - y1) / (y2 - y1) + x1
            if x < x_cross:
                result = not result
    return result


def render_icon(size: int) -> Image.Image:
    scale = 4
    big = size * scale
    image = Image.new("RGBA", (big, big), BACKGROUND + (255,))
    pixels = image.load()
    cell = big / 138.0
    for py in range(big):
        for px in range(big):
            x = (px + 0.5) / cell
            y = (py + 0.5) / cell
            if inside(x, y):
                pixels[px, py] = gradient((x + y) / 276.0) + (255,)

    # Rounded corners on the tile itself.
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, big - 1, big - 1], radius=big // 5, fill=255)
    image.putalpha(mask)
    return image.resize((size, size), Image.LANCZOS)


def terminal_bitmap(width: int = 16, height: int = 16) -> list[str]:
    rows = []
    for py in range(height):
        line = ""
        y = (py + 0.5) * 138.0 / height
        for px in range(width):
            x = (px + 0.5) * 138.0 / width
            line += "#" if inside(x, y) else "."
        rows.append(line)
    return rows


def half_blocks(rows: list[str]) -> list[str]:
    """Turns a bitmap into rows of upper/lower half-block characters."""
    out = []
    for index in range(0, len(rows), 2):
        top = rows[index]
        bottom = rows[index + 1] if index + 1 < len(rows) else ""
        line = ""
        for column in range(len(top)):
            upper = top[column] == "#"
            lower = column < len(bottom) and bottom[column] == "#"
            line += "█" if upper and lower else "▀" if upper else "▄" if lower else " "
        out.append(line)
    return out


def main() -> None:
    ASSETS.mkdir(exist_ok=True)
    icon = render_icon(512)
    icon.save(ASSETS / "icon.png")
    sizes = [16, 24, 32, 48, 64, 128, 256]
    icon.save(ASSETS / "icon.ico", sizes=[(size, size) for size in sizes])

    rows = terminal_bitmap()
    print("PIXELS:")
    for row in rows:
        print(f'    "{row}",')
    print("HALF_BLOCKS:")
    for row in half_blocks(rows):
        print(f'    "{row}",')
    print("ASCII:")
    for row in rows:
        print(f'    "{row}",')


if __name__ == "__main__":
    main()
