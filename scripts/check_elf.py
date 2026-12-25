#!/usr/bin/env python3
"""Check the image itself, not just linker-script intentions. No third-party tools."""
import struct
import argparse
from pathlib import Path


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def check(path, *, device=None):
    from device_support.catalog import load
    device = device or load()
    device.require_buildable()
    return check_window(path, device.kernel.load_start, device.kernel.load_end, name=device.id, architecture=device.architecture)


def check_window(path, start, end, *, name="diagnostic",architecture="aarch64"):
    """Structural ELF check for an explicit window; never promotes a BSP."""
    label = name
    require(type(start) is int and type(end) is int and 0 < start < end <= 2**32
            and start % 4096 == end % 4096 == 0, "invalid ELF validation window")
    image = Path(path).read_bytes()
    require(len(image) >= 64 and image[:7] == b"\x7fELF\x02\x01\x01", "expected ELF64 little-endian")
    fields = struct.unpack_from("<HHIQQQIHHHHHH", image, 16)
    kind, machine, _, entry, phoff, shoff, _, _, phsize, phcount, shsize, shcount, _ = fields
    require(architecture in ("aarch64","x86_64") and kind==2 and machine=={"aarch64":183,"x86_64":62}[architecture], "ELF CPU differs from BSP")
    require(phsize == 56 and shsize == 64, "invalid ELF table entry sizes")
    require(0 < phcount <= 64 and phoff + phcount * phsize <= len(image), "invalid ELF load table")
    require(0 < shcount <= 4096 and shoff + shcount * shsize <= len(image), "invalid ELF section table")
    segments = []
    for i in range(phcount):
        ptype, flags, offset, va, pa, filesz, memsz, align = struct.unpack_from("<IIQQQQQQ", image, phoff + i * phsize)
        if ptype != 1 or not memsz:
            continue
        require(not (flags & 1 and flags & 2), "writable and executable ELF segment")
        require(va == pa and start <= va < va + memsz <= end,
                "ELF load segment outside the selected BSP reservation")
        require(filesz <= memsz and offset + filesz <= len(image), "invalid ELF file segment")
        require(align >= 4096 and va % 4096 == 0, "unaligned segment")
        segments.append((va, va + memsz, flags))
    require(any(start <= entry < end and flags == 5 for start, end, flags in segments), "entry outside RX")
    for previous, following in zip(sorted(segments), sorted(segments)[1:]):
        require(previous[1] <= following[0], "overlapping segments")
    sections = [struct.unpack_from("<IIQQQQIIQQ", image, shoff + i * shsize) for i in range(shcount)]
    symbols = {}
    for section in sections:
        if section[1] != 2:
            continue
        require(section[6] < len(sections), "invalid ELF string table index")
        strings = sections[section[6]]
        require(strings[4] + strings[5] <= len(image), "invalid ELF string table")
        names = image[strings[4]:strings[4] + strings[5]]
        require(section[9] == 24 and section[5] % 24 == 0
                and section[4] + section[5] <= len(image), "invalid ELF symbol table")
        for offset in range(section[4], section[4] + section[5], 24):
            name, _, _, _, value, _ = struct.unpack_from("<IBBHQQ", image, offset)
            end = names.find(b"\0", name)
            require(name < len(names) and end >= name, "invalid ELF symbol name")
            symbols[names[name:end].decode("utf-8")] = value
    for symbol in ["__text_start", "__text_end", "__rodata_start", "__rodata_end", "__data_start", "__data_end", "__stack_guard", "__stack_bottom", "__stack_top"]:
        require(symbol in symbols and symbols[symbol] % 4096 == 0, f"bad symbol {symbol}")
    require(symbols["__stack_bottom"] - symbols["__stack_guard"] == 4096, "invalid stack guard")
    require(symbols["__stack_top"] - symbols["__stack_bottom"] >= 65536, "invalid stack size")
    require(symbols.get("_start") == entry, "invalid entry symbol")
    print(f"ELF OK: {label}, {architecture}, {len(image):,} bytes, {len(segments)} separated load segments, guarded stack")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image")
    parser.add_argument("--device", default="qemu-virt")
    args = parser.parse_args()
    from device_support.catalog import load
    try:
        check(args.image, device=load(args.device))
    except (ValueError, OSError) as error:
        parser.error(str(error))
