#!/usr/bin/env python3
"""Compile the supplied PNG into a bounded header sprite, offline only.

Normal Cargo builds use the checked-in RGBA asset and never need Pillow or PNG
decoding. Keep the source artwork byte-for-byte unchanged in assets/brand.
"""
import hashlib
import json
from pathlib import Path

from PIL import Image, __version__ as pillow_version

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "crates/ui/assets/brand"
SIZE = 28


def main():
    source = ASSETS / "ogen-technologies.png"
    with Image.open(source) as image:
        source_size = image.size
        if source_size[0] != source_size[1]:
            raise ValueError("The header mark must be square; never distort the source logo")
        # Premultiplied-alpha filtering preserves the transparent outline without
        # mixing hidden RGB values into the visible edge. Store straight RGBA.
        sprite = image.convert("RGBa").resize((SIZE, SIZE), Image.Resampling.LANCZOS).convert("RGBA")
        pixels = sprite.tobytes()
        for density in (3,5):
            large=image.convert("RGBa").resize((SIZE*density,SIZE*density),Image.Resampling.LANCZOS).convert("RGBA")
            (ASSETS / f"ogen-header-{density}x.rgba").write_bytes(large.tobytes())
    (ASSETS / "ogen-header.rgba").write_bytes(pixels)
    (ASSETS / "manifest.json").write_text(json.dumps({
        "source": source.name,
        "provenance": "Logo supplied by the project owner",
        "source_size": source_size,
        "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
        "sprite": "ogen-header.rgba",
        "size": [SIZE, SIZE],
        "format": "RGBA8, straight alpha, row-major",
        "bytes": len(pixels),
        "sha256": hashlib.sha256(pixels).hexdigest(),
        "pillow": pillow_version,
    }, indent=2) + "\n")
    print(f"Header logo: {SIZE}x{SIZE}, {len(pixels)} bytes, no runtime PNG decoder")


if __name__ == "__main__":
    main()
