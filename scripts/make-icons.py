#!/usr/bin/env python3
"""Draws the app icon from the website's mark (website/assets/mark.svg), so the app and the
site carry the same picture. Writes packaging/icon/: a 1024 px master, a 256 px PNG used as the
window icon, downrange.icns for macOS and downrange.ico for Windows. Needs Pillow.

The mark is 32x32 pixel art. It is scaled by whole pixels so its edges stay crisp, and set on a
rounded square the way desktop icons are.
"""
import re
import sys
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "packaging/icon"
svg = (ROOT / "website/assets/mark.svg").read_text()


def art():
    """The mark's pixels: (x, y, w, h, colour), leaving out its full-size background."""
    rects = []
    for group_fill, body in re.findall(r'<g fill="(#[0-9a-f]{6})">(.*?)</g>', svg):
        for x, y, w, h in re.findall(r'<rect x="(\d+)" y="(\d+)" width="(\d+)" height="(\d+)"/>', body):
            rects.append((int(x), int(y), int(w), int(h), group_fill))
    outside = re.sub(r"<g .*?</g>", "", svg)
    for attrs in re.findall(r"<rect ([^>]*)/>", outside):
        a = dict(re.findall(r'(\w+)="([^"]*)"', attrs))
        if "x" in a:
            rects.append((int(a["x"]), int(a["y"]), int(a["width"]), int(a["height"]), a["fill"]))
    bg = re.search(r'<rect width="32" height="32" fill="(#[0-9a-f]{6})"/>', svg).group(1)
    return bg, rects


def icon(size, margin, radius):
    bg, rects = art()
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    inner = size - 2 * margin
    tile = Image.new("RGBA", (inner, inner), bg)
    # Whole-pixel scale for the 32-unit art, its drawn part centred in the tile.
    unit = max(1, int(inner * 0.80) // 32)
    x0, y0 = min(r[0] for r in rects), min(r[1] for r in rects)
    x1, y1 = max(r[0] + r[2] for r in rects), max(r[1] + r[3] for r in rects)
    ox = (inner - (x1 - x0) * unit) // 2 - x0 * unit
    oy = (inner - (y1 - y0) * unit) // 2 - y0 * unit
    d = ImageDraw.Draw(tile)
    for x, y, w, h, colour in rects:
        d.rectangle([ox + x * unit, oy + y * unit, ox + (x + w) * unit - 1, oy + (y + h) * unit - 1], fill=colour)
    mask = Image.new("L", (inner, inner), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, inner - 1, inner - 1], radius=radius, fill=255)
    img.paste(tile, (margin, margin), mask)
    return img


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    # macOS draws icons on a 1024 grid with an 824 px rounded square in the middle.
    mac = icon(1024, 100, 185)
    mac.save(OUT / "downrange.png")
    mac.save(OUT / "downrange.icns")
    # Windows and Linux icons fill more of their square.
    full = icon(1024, 24, 200)
    full.resize((256, 256), Image.LANCZOS).save(OUT / "downrange-256.png")
    full.save(OUT / "downrange.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    for p in sorted(OUT.iterdir()):
        print(p.relative_to(ROOT), p.stat().st_size)


if __name__ == "__main__":
    sys.exit(main())
