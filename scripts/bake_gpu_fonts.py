#!/usr/bin/env python3
"""Offline GPU atlases, using the same licensed Lato sources and glyph order.

Only generated A8 pixels and integer coordinates enter the OS. Ordinary builds
need neither Pillow nor a font parser. Each density is packed with a transparent
border to prevent bilinear sampling from leaking a neighbouring glyph.
"""
import argparse
import hashlib
import json
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
from bake_ui_fonts import CHARS, CLOCK_CHARS, STYLES, ROOT


def bake(fonts, density, destination):
    width = 2048
    x = y = row = 2
    glyphs, images = [], []
    for name, weight, size in STYLES:
        font = ImageFont.truetype(str(fonts / f"Lato-{weight}.ttf"), size * density)
        for char in CLOCK_CHARS if name == "Clock" else CHARS:
            left, top, right, bottom = font.getbbox(char, anchor="ls")
            w, h = right - left, bottom - top
            if x + w + 2 > width:
                x, y, row = 2, y + row + 4, 0
            image = Image.new("L", (max(1, w), max(1, h)))
            if w and h:
                ImageDraw.Draw(image).text((-left, -top), char, font=font, fill=255, anchor="ls")
                images.append((image, x, y))
            glyphs.append((x, y, w, h))
            x += w + 4
            row = max(row, h)
    height = (y + row + 5) // 4 * 4
    assert height <= 8192
    atlas = Image.new("L", (width, height))
    for image, x, y in images:
        atlas.paste(image, (x, y))
    data = atlas.tobytes()
    (destination / f"font-{density}x.a8").write_bytes(data)
    source = f"pub const WIDTH: u32 = {width};\npub const HEIGHT: u32 = {height};\n"
    source += "pub const GLYPHS: &[(u16,u16,u16,u16)] = &[\n"
    source += "\n".join(str(g).replace(" ", "") + "," for g in glyphs) + "\n];\n"
    (destination / f"font-{density}x.rs").write_text(source)
    return {"density": density, "width": width, "height": height, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fonts", type=Path, default=Path("/usr/share/fonts/truetype/lato"))
    args = parser.parse_args()
    destination = ROOT / "crates/ui/assets/gpu"
    destination.mkdir(exist_ok=True)
    records = [bake(args.fonts, scale, destination) for scale in (1, 3, 5)]
    (destination / "manifest.json").write_text(json.dumps(records, indent=2) + "\n")
    from bake_system_icons import bake as bake_icons
    bake_icons()
    print(json.dumps(records))
