#!/usr/bin/env python3
"""Generates the true-code website favicons and Open Graph image.

The website uses the Mesh brand palette from design/tokens.css. The vector
favicon lives in site/assets/icon.svg; this script rasterises the same mark for
PNG/ICO fallbacks, the Apple touch icon, the web app manifest and the
1200x630 Open Graph card so every preview matches.

Requires Pillow (only when regenerating the assets; true-code itself needs no
Python).

    python scripts/generate-site-assets.py
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "site" / "assets"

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

# Mesh brand gradient: amber -> jade -> azure, sampled from the logo.
GRADIENT_STOPS = [
    (0.0, (255, 107, 107)),  # coral
    (0.18, (255, 209, 102)),  # amber
    (0.56, (5, 214, 161)),  # jade
    (1.0, (18, 138, 179)),  # azure
]

BACKGROUND = (9, 9, 12)  # #09090c

GLOWS = [
    # (x, y, radius, colour, alpha) in fractions of the canvas
    (-0.05, -0.10, 0.62, (255, 107, 107), 150),
    (0.28, -0.16, 0.58, (255, 209, 102), 130),
    (0.78, 0.04, 0.62, (18, 138, 179), 175),
    (1.02, 0.56, 0.56, (5, 214, 161), 150),
    (0.56, 1.04, 0.62, (89, 166, 166), 120),
    (-0.04, 0.76, 0.60, (179, 77, 153), 140),
]


def gradient(t: float) -> tuple[int, int, int]:
    t = max(0.0, min(1.0, t))
    for (t0, c0), (t1, c1) in zip(GRADIENT_STOPS, GRADIENT_STOPS[1:]):
        if t <= t1:
            span = t1 - t0
            local = 0.0 if span == 0 else (t - t0) / span
            return tuple(round(c0[i] + (c1[i] - c0[i]) * local) for i in range(3))
    return GRADIENT_STOPS[-1][1]


def gradient_field(size: int, start: tuple[float, float], end: tuple[float, float]) -> Image.Image:
    """A diagonal multi-stop gradient image of size x size."""
    small = 192
    image = Image.new("RGB", (small, small))
    pixels = image.load()
    dx = end[0] - start[0]
    dy = end[1] - start[1]
    denom = dx * dx + dy * dy or 1.0
    for y in range(small):
        for x in range(small):
            px = (x + 0.5) / small
            py = (y + 0.5) / small
            t = ((px - start[0]) * dx + (py - start[1]) * dy) / denom
            pixels[x, y] = gradient(t)
    return image.resize((size, size), Image.BICUBIC)


def add_glows(image: Image.Image) -> Image.Image:
    width, height = image.size
    base = image.convert("RGBA")
    for fx, fy, fr, colour, alpha in GLOWS:
        layer = Image.new("RGBA", image.size, (0, 0, 0, 0))
        draw = ImageDraw.Draw(layer)
        cx = fx * width
        cy = fy * height
        radius = fr * min(width, height)
        draw.ellipse((cx - radius, cy - radius, cx + radius, cy + radius), fill=colour + (alpha,))
        layer = layer.filter(ImageFilter.GaussianBlur(radius * 0.42))
        base = Image.alpha_composite(base, layer)
    return base


def mark_mask(width: int, height: int, translate: tuple[float, float], scale: float) -> Image.Image:
    """White mark on a transparent mask, points of POLYGON scaled and moved."""
    mask = Image.new("L", (width, height), 0)
    points = [(translate[0] + x * scale, translate[1] + y * scale) for x, y in POLYGON]
    ImageDraw.Draw(mask).polygon(points, fill=255)
    return mask


def render_tile(size: int, *, radius_ratio: float = 0.22, mark_ratio: float = 0.60) -> Image.Image:
    """Rounded dark tile with the Mesh gradient mark."""
    supersample = 4
    big = size * supersample

    base = Image.new("RGBA", (big, big), BACKGROUND + (255,))
    base = add_glows(base)
    # Keep glows subtle on the small icon so the mark stays readable at 16 px.
    base.putalpha(255)
    dim = Image.new("RGBA", (big, big), BACKGROUND + (0,))
    _ = dim

    mark = (big * mark_ratio) / 138.0
    offset = (big - 138.0 * mark) / 2.0
    mask = mark_mask(big, big, (offset, offset), mark)
    field = gradient_field(big, (0.08, 0.0), (0.92, 1.0)).convert("RGBA")
    field.putalpha(mask)
    base = Image.alpha_composite(base, field)

    if radius_ratio > 0:
        rounded = Image.new("L", (big, big), 0)
        ImageDraw.Draw(rounded).rounded_rectangle(
            (0, 0, big - 1, big - 1), radius=round(big * radius_ratio), fill=255
        )
        base.putalpha(rounded)

    # A subtle inner rim, visible on both light and dark browser chrome.
    rim = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    rim_draw = ImageDraw.Draw(rim)
    if radius_ratio > 0:
        rim_draw.rounded_rectangle(
            (0, 0, big - 1, big - 1),
            radius=round(big * radius_ratio),
            outline=(255, 255, 255, 26),
            width=max(1, big // 128),
        )
    else:
        rim_draw.rectangle((0, 0, big - 1, big - 1), outline=(255, 255, 255, 26), width=max(1, big // 128))
    base = Image.alpha_composite(base, rim)

    return base.resize((size, size), Image.LANCZOS)


def font(name: str, size: int) -> ImageFont.FreeTypeFont:
    candidates = {
        "bold": ["C:/Windows/Fonts/segoeuib.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"],
        "regular": ["C:/Windows/Fonts/segoeui.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"],
        "mono": ["C:/Windows/Fonts/consola.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"],
    }[name]
    for path in candidates:
        if Path(path).exists():
            return ImageFont.truetype(path, size=size)
    return ImageFont.load_default()


def draw_tracking(draw: ImageDraw.ImageDraw, xy: tuple[float, float], text: str, fnt, fill, tracking: float = 0):
    x, y = xy
    for char in text:
        draw.text((x, y), char, font=fnt, fill=fill)
        x += draw.textlength(char, font=fnt) + tracking


def render_og() -> Image.Image:
    width, height = 1200, 630
    canvas = Image.new("RGBA", (width, height), BACKGROUND + (255,))
    canvas = add_glows(canvas)

    # Subtle dot grid to echo the site background.
    grid = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    grid_draw = ImageDraw.Draw(grid)
    for gy in range(36, height, 34):
        for gx in range(36, width, 34):
            grid_draw.point((gx, gy), fill=(255, 255, 255, 18))
    canvas = Image.alpha_composite(canvas, grid)

    draw = ImageDraw.Draw(canvas)
    margin = 72

    # Brand row: tile + wordmark.
    icon = render_tile(84, radius_ratio=0.24, mark_ratio=0.62)
    canvas.alpha_composite(icon, (margin - 6, margin - 10))
    draw = ImageDraw.Draw(canvas)
    word_font = font("bold", 58)
    draw_tracking(draw, (margin + 92, margin - 6), "true-code", word_font, (247, 247, 248), tracking=-2.4)

    # Headline.
    headline_font = font("bold", 80)
    draw.text((margin, 224), "The code harness", font=headline_font, fill=(247, 247, 248))
    draw.text((margin, 316), "that proves its work.", font=headline_font, fill=(247, 247, 248))

    lead_font = font("regular", 34)
    draw.text(
        (margin, 438),
        "Open-source AI coding agent for your terminal, CLI and desktop.",
        font=lead_font,
        fill=(214, 216, 222),
    )

    # Feature pills.
    pill_font = font("mono", 21)
    pills = [
        "verified results",
        "live cost per turn",
        "hard budget cap",
        "any model · local or hosted",
    ]
    x = margin
    y = 506
    for label in pills:
        text_w = int(draw.textlength(label, font=pill_font))
        pad = 18
        box = (x, y, x + text_w + pad * 2, y + 44)
        draw.rounded_rectangle(box, radius=22, fill=(24, 24, 31, 235), outline=(63, 63, 74, 255), width=2)
        draw.text((x + pad, y + 10), label, font=pill_font, fill=(228, 228, 231))
        x = box[2] + 12

    # Footer row.
    mono_font = font("mono", 21)
    draw.text((margin, height - 50), "trc.philipp-paulik.de", font=mono_font, fill=(5, 214, 161))
    right = "MIT · Rust · Windows · macOS · Linux"
    right_w = draw.textlength(right, font=mono_font)
    draw.text((width - margin - right_w, height - 50), right, font=mono_font, fill=(160, 164, 176))

    return canvas.convert("RGB")


def main() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)

    plain = render_tile(512, radius_ratio=0.22, mark_ratio=0.60)
    plain.save(ASSETS / "icon.png")
    plain.save(ASSETS / "icon-512.png")
    plain.resize((192, 192), Image.LANCZOS).save(ASSETS / "icon-192.png")

    # Maskable icon: full-bleed background and a smaller mark inside the safe zone.
    render_tile(512, radius_ratio=0.0, mark_ratio=0.54).save(ASSETS / "icon-maskable-512.png")

    # Apple touch icon: iOS applies its own mask, so use a full-bleed square.
    render_tile(180, radius_ratio=0.0, mark_ratio=0.62).save(ASSETS / "apple-touch-icon.png")

    for size in (16, 32, 48, 96):
        render_tile(size, radius_ratio=0.22, mark_ratio=0.62).save(ASSETS / f"favicon-{size}x{size}.png")

    ico_sizes = [render_tile(size, radius_ratio=0.22, mark_ratio=0.62) for size in (16, 32, 48)]
    ico_sizes[-1].save(ROOT / "site" / "favicon.ico", sizes=[(16, 16), (32, 32), (48, 48)])

    render_og().save(ASSETS / "og-image.png", optimize=True)


if __name__ == "__main__":
    main()
