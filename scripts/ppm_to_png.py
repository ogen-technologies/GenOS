#!/usr/bin/env python3
"""Lossless conversion of the P6 screenshots produced by Gen OS/QEMU."""
from pathlib import Path
import struct
import sys
import zlib


def read_ppm(path):
    data = Path(path).read_bytes()
    tokens = []
    cursor = 0
    while len(tokens) < 4:
        if data[cursor:cursor + 1] == b"#":
            cursor = data.index(b"\n", cursor) + 1
            continue
        if data[cursor:cursor + 1] in (b" ", b"\t", b"\n", b"\r"):
            cursor += 1
            continue
        start = cursor
        while cursor < len(data) and data[cursor] not in b" \t\r\n":
            cursor += 1
        if cursor == start:
            raise ValueError("truncated PPM")
        tokens.append(data[start:cursor])
    assert tokens[0] == b"P6" and tokens[3] == b"255"
    width, height = map(int, tokens[1:3])
    assert 0 < width <= 4096 and 0 < height <= 4096
    cursor += 2 if data[cursor:cursor + 2] == b"\r\n" else 1
    rgb = data[cursor:]
    assert len(rgb) == width * height * 3
    return width, height, rgb


def convert(source, destination):
    width, height, rgb = read_ppm(source)
    def chunk(name, payload):
        return struct.pack(">I", len(payload)) + name + payload + struct.pack(">I", zlib.crc32(name + payload) & 0xffffffff)
    rows = b"".join(b"\0" + rgb[y * width * 3:(y + 1) * width * 3] for y in range(height))
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
    Path(destination).write_bytes(png)


if __name__ == "__main__":
    convert(sys.argv[1], sys.argv[2])
