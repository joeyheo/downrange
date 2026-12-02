#!/usr/bin/env python3
"""Re-encode a z/x/y tile folder's JPEG and PNG tiles as WebP, in place, to make packs smaller.

    python3 scripts/recode-tiles.py FOLDER [QUALITY]

At quality 70, USGS orthoimagery tiles come out at about 46% of their JPEG size (measured on
the 260 tiles the templates used in December 2026: 5.4 MB to 2.5 MB). Needs Pillow; without
it the tiles are left as they are and the pack is just bigger.
"""

import os
import sys

try:
    from PIL import Image
except ImportError:
    print("recode-tiles: Pillow not installed; leaving the tiles as JPEG (pip install pillow)")
    sys.exit(0)

folder = sys.argv[1]
quality = int(sys.argv[2]) if len(sys.argv) > 2 else 70
before = after = count = 0
for root, _, files in os.walk(folder):
    for name in files:
        stem, ext = os.path.splitext(name)
        if ext.lower() not in (".jpg", ".jpeg", ".png"):
            continue
        src = os.path.join(root, name)
        dst = os.path.join(root, stem + ".webp")
        before += os.path.getsize(src)
        Image.open(src).convert("RGB").save(dst, "WEBP", quality=quality, method=6)
        after += os.path.getsize(dst)
        os.remove(src)
        count += 1
if count:
    print(f"recode-tiles: {count} tiles, {before / 1e6:.2f} MB to {after / 1e6:.2f} MB")
