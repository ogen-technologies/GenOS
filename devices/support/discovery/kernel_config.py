"""Bounded inspection of the installed kernel configuration as advisory data."""
import re
import zlib

MAX_INPUT = 262144
MAX_TEXT = 1024 * 1024


def inspect(data):
    if not 1 <= len(data) <= MAX_INPUT:
        raise ValueError("Kernel configuration input exceeds its bounds")
    decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
    try:
        text = decoder.decompress(data, MAX_TEXT + 1)
    except zlib.error as error:
        raise ValueError("Invalid kernel configuration gzip") from error
    if len(text) > MAX_TEXT or not decoder.eof or decoder.unused_data or decoder.unconsumed_tail:
        raise ValueError("Incomplete or oversized kernel configuration")
    try:
        lines = text.decode("utf-8").splitlines()
    except UnicodeError as error:
        raise ValueError("Invalid kernel configuration text") from error
    if len(lines) > 32768:
        raise ValueError("Kernel configuration line count exceeds its bounds")
    enabled = {}
    for line in lines:
        match = re.fullmatch(r"(CONFIG_[A-Z0-9_]{1,120})=([ym])", line)
        if match:
            if match[1] in enabled:
                raise ValueError("Duplicate kernel configuration feature")
            enabled[match[1]] = match[2]
    # Do not export string configuration values (bootargs, paths, certificates).
    return {"authority": "installed-kernel declaration, not a native hardware test",
            "enabled_features": enabled, "hardware_verified": False}
