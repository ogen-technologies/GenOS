#!/usr/bin/env python3
"""Compile original system SVGs and bake immutable masks for both renderers.

Run after bake_gpu_fonts.py if regenerating fonts. Ordinary OS builds consume
the checked-in assets, with no XML parser, font tool or network dependency.
"""
import itertools
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "crates/ui/assets"
ICONS = ASSETS / "icons/system"
TOOL = ROOT / "target/release/gen-vector-tool"
SIZES = (16, 20, 24, 28, 32, 36, 48, 56)
GPU_SIZE = 56


def render(source, size, destination):
    subprocess.run([str(TOOL), "alpha", str(source), str(destination), str(size), str(size)],
                   check=True, capture_output=True)
    return destination.read_bytes()


def bake():
    names = (ICONS / "order.txt").read_text().splitlines()
    assert len(names) == 39 and len(set(names)) == 39
    masks, records, manifest = bytearray(), [], []
    preview = ROOT / "artifacts/svg-v2/preview"
    preview.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ogen-vectors-") as temp:
        temp = Path(temp)
        for name in names:
            source = ICONS / f"{name}.svg"
            subprocess.run([str(TOOL), "compile", str(source), str(ICONS / f"{name}.ogv")], check=True)
            row = []
            for size in SIZES:
                data = render(source, size, temp / "mask.a8")
                row.append(len(masks))
                masks.extend(data)
            records.append(row)
            manifest.append({"name": name, "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
                             "compiled_bytes": (ICONS / f"{name}.ogv").stat().st_size})
        # CPU masks total less than the shared 512 KiB cache ceiling.
        assert len(masks) <= 512 * 1024
        (ICONS / "masks.a8").write_bytes(masks)
        metadata = f"pub const SIZES: &[usize] = &{list(SIZES)!r};\n"
        metadata += f"pub const OFFSETS: &[[usize; {len(SIZES)}]] = &[\n"
        metadata += "\n".join(f"{r!r}," for r in records) + "\n];\n"
        bases = []
        gpu_records = []
        for density in (1, 3, 5):
            path = ASSETS / f"gpu/font-{density}x.rs"
            source = path.read_text()
            width = int(re.search(r"WIDTH: u32 = (\d+)", source)[1])
            base_height_match = re.search(r"ICON_BASE_HEIGHT: u32 = (\d+)", source)
            base_height = int(base_height_match[1] if base_height_match else re.search(r"HEIGHT: u32 = (\d+)", source)[1])
            glyphs = [tuple(map(int, m)) for m in re.findall(r"\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)", source)]
            base_match = re.search(r"ICON_BASE: usize = (\d+)", source)
            if base_match:
                glyphs = glyphs[:int(base_match[1])]
            base = len(glyphs)
            bases.append(base)
            data_path = path.with_suffix('.a8')
            if data_path.exists():
                original = data_path.read_bytes()[:width * base_height]
            else:
                encoded=path.with_suffix('.rle').read_bytes()
                original=b''.join(bytes([encoded[i+2]])*int.from_bytes(encoded[i:i+2], 'little') for i in range(0,len(encoded),3))[:width*base_height]
            size = GPU_SIZE * density
            x, y, bottom = 2, base_height + 2, base_height
            placed = []
            for name in names:
                if x + size + 2 > width:
                    x, y = 2, y + size + 4
                data = render(ICONS / f"{name}.svg", size, temp / "gpu.a8")
                placed.append((data, x, y))
                glyphs.append((x, y, size, size))
                bottom = y + size + 2
                x += size + 4
            height = (bottom + 3) // 4 * 4
            extra = (height - base_height) * width
            assert extra <= 4 * 1024 * 1024
            atlas = bytearray(original) + bytearray(extra)
            for data, x, y in placed:
                for row in range(size):
                    at = (y + row) * width + x
                    atlas[at:at + size] = data[row * size:(row + 1) * size]
            encoded=bytearray()
            for value,run in itertools.groupby(atlas):
                count=sum(1 for _ in run)
                while count:
                    length=min(count,65535)
                    encoded.extend(length.to_bytes(2,'little'));encoded.append(value);count-=length
            path.with_suffix('.rle').write_bytes(encoded)
            data_path.unlink(missing_ok=True)
            output = f"pub const WIDTH: u32 = {width};\npub const HEIGHT: u32 = {height};\n"
            output += f"pub const ICON_BASE: usize = {base};\npub const ICON_BASE_HEIGHT: u32 = {base_height};\n"
            output += "pub const GLYPHS: &[(u16,u16,u16,u16)] = &[\n"
            output += "\n".join(str(g).replace(" ", "") + "," for g in glyphs) + "\n];\n"
            path.write_text(output)
            gpu_records.append({"density": density, "width": width, "height": height,
                                "bytes": len(atlas), "encoded_bytes": len(encoded), "vector_bytes": extra,
                                "sha256": hashlib.sha256(atlas).hexdigest()})
        assert len(set(bases)) == 1
        metadata += f"pub const GLYPH_BASE: usize = {bases[0]};\n"
        (ICONS / "masks.rs").write_text(metadata)
        (ICONS / "manifest.json").write_text(json.dumps({"profile": "ogen-svg-2", "cpu_bytes": len(masks),
                                                     "gpu": gpu_records, "icons": manifest}, indent=2) + "\n")
        (ASSETS / "gpu/manifest.json").write_text(json.dumps(gpu_records, indent=2) + "\n")
        for theme, bg, fg in (("dark", "#111c29", "#edf4ff"), ("light", "#f3f5fa", "#192638")):
            sheet = Image.new("RGB", (1000, 40 + 100 * ((len(names)+4)//5)), bg)
            draw = ImageDraw.Draw(sheet)
            draw.text((16, 12), "OGEN / SYSTEM / 16 20 24 32 / original SVG", fill=fg)
            for i, name in enumerate(names):
                x, y = 12 + (i % 5) * 200, 42 + (i // 5) * 100
                draw.text((x, y), name, fill=fg)
                for j, size in enumerate(SIZES[:3] + (32,)):
                    at = records[i][SIZES.index(size)]
                    mask = Image.frombytes("L", (size, size), bytes(masks[at:at+size*size]))
                    sheet.paste(Image.new("RGB", mask.size, fg), (x+j*43, y+24), mask)
            sheet.save(preview / f"system-{theme}.png", optimize=True)
    print(f"Baked {len(names)} SVGs; CPU {len(masks)} bytes; GPU max {max(g['vector_bytes'] for g in gpu_records)} bytes")


if __name__ == "__main__":
    bake()
