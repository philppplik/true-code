#!/usr/bin/env python3
"""Generate the Tauri icon set for the true-code desktop app from assets/icon.png.

Creates PNG sizes, a multi-resolution .ico and a PNG-chunk .icns so the same
source icon works for Windows, macOS and Linux bundles.

Usage: python scripts/generate-desktop-icons.py
"""

from __future__ import annotations

import struct
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "assets" / "icon.png"
OUT = ROOT / "desktop" / "src-tauri" / "icons"

PNG_SIZES = {
    "32x32.png": 32,
    "128x128.png": 128,
    "128x128@2x.png": 256,
    "icon.png": 512,
    "Square30x30Logo.png": 30,
    "Square44x44Logo.png": 44,
    "Square71x71Logo.png": 71,
    "Square89x89Logo.png": 89,
    "Square107x107Logo.png": 107,
    "Square142x142Logo.png": 142,
    "Square150x150Logo.png": 150,
    "Square284x284Logo.png": 284,
    "Square310x310Logo.png": 310,
    "StoreLogo.png": 50,
}

ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]

# ICNS chunk type -> pixel size. PNG data is valid inside these chunks on macOS 10.7+.
ICNS_TYPES = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic13", 128),
    (b"ic14", 256),
]


def png_bytes(image: Image.Image, size: int) -> bytes:
    from io import BytesIO

    resized = image.resize((size, size), Image.LANCZOS)
    buffer = BytesIO()
    resized.save(buffer, format="PNG", optimize=True)
    return buffer.getvalue()


def write_icns(image: Image.Image, path: Path) -> None:
    chunks = b""
    for kind, size in ICNS_TYPES:
        data = png_bytes(image, size)
        chunks += kind + struct.pack(">I", len(data) + 8) + data
    body = b"icns" + struct.pack(">I", len(chunks) + 8) + chunks
    path.write_bytes(body)


def main() -> None:
    if not SOURCE.exists():
        raise SystemExit(f"missing source icon: {SOURCE}")
    OUT.mkdir(parents=True, exist_ok=True)
    image = Image.open(SOURCE).convert("RGBA")

    for name, size in PNG_SIZES.items():
        image.resize((size, size), Image.LANCZOS).save(OUT / name, format="PNG", optimize=True)

    image.save(OUT / "icon.ico", format="ICO", sizes=[(s, s) for s in ICO_SIZES])
    write_icns(image, OUT / "icon.icns")
    print(f"Wrote {len(PNG_SIZES)} PNGs, icon.ico and icon.icns to {OUT}")


if __name__ == "__main__":
    main()
