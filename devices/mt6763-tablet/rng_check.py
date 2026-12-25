"""Recover the RNG call ABI from the exact saved stock kernel, offline only.

Matches argument instructions and the four-register SMCCC return helper. No
third-party executable is linked to OGEN; no firmware or device is modified.
"""
import hashlib
import json
import struct
import sys
import zlib

import port
sys.path.insert(0, str(port.ROOT / "scripts"))
from device_support.boot_image import parse_header
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.probe_profile import ProbeProfile

PREFIX = struct.pack("<7I", 0x52800000 | (0x238 << 5), 0x52800001 | (0x6e67 << 5),
                     0x72a00000 | (0xc200 << 5), 0x72a00001 | (0x7472 << 5),
                     0xaa1f03e2, 0xaa1f03e3, 0xaa1f03e4)
HELPER = struct.pack("<8I", 0xd4000003, 0xb4000045, 0xf90000a1, 0xb4000046,
                     0xf90000c2, 0xb4000047, 0xf90000e3, 0xd65f03c0)


def inspect_native(raw):
    if len(raw) > 64 * 1024 * 1024:
        raise ValueError("Kernel exceeds the bounded code reader")
    calls = []
    cursor = 0
    while True:
        at = raw.find(PREFIX, cursor)
        if at < 0:
            break
        cursor = at + 4
        if at % 4 or at + 44 > len(raw):
            continue
        branch = struct.unpack_from("<I", raw, at + 40)[0]
        if branch & 0xfc000000 != 0x94000000:
            continue
        offset = branch & 0x3ffffff
        if offset & (1 << 25):
            offset -= 1 << 26
        target = at + 40 + offset * 4
        if 0 <= target <= len(raw) - len(HELPER) and raw[target:target + len(HELPER)] == HELPER:
            calls.append({"caller_offset": at, "helper_offset": target})
        if len(calls) > 8:
            raise ValueError("Ambiguous firmware RNG call contract")
    if not calls or len({call["helper_offset"] for call in calls}) != 1:
        raise ValueError("Exact firmware RNG arguments and SMCCC helper not established")
    return calls


def original_kernel(snapshot):
    profile = ProbeProfile.load(load("mt6763-tablet"))
    stock = read(snapshot / "boot.img", profile.boot_partition_bytes)
    if len(stock) != profile.boot_partition_bytes or hashlib.sha256(stock).hexdigest() != profile.stock_boot_sha256:
        raise ValueError("Exact original kernel snapshot required before the firmware RNG call")
    part = parse_header(stock[:1660], len(stock))["components"]["kernel"]
    payload = stock[part["offset"]:part["offset"] + part["bytes"]]
    decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
    raw = decoder.decompress(payload, 64 * 1024 * 1024 + 1)
    if not decoder.eof or len(raw) > 64 * 1024 * 1024 or raw[56:60] != b"ARMd":
        raise ValueError("Exact bounded ARM64 original kernel required")
    return profile, raw


def run(snapshot):
    profile, raw = original_kernel(snapshot)
    calls = inspect_native(raw)
    report = {"schema": 1, "device": profile.device, "kind": "original-kernel-RNG-call-contract",
              "original_boot_sha256": profile.stock_boot_sha256,
              "kernel_image_sha256": hashlib.sha256(raw).hexdigest(), "calls": calls,
              "command": 0xc2000238, "magic": 0x74726e67, "return_registers": ["x0", "x1", "x2", "x3"],
              "device_mutations": False, "entropy_quality_attested": False, "native_rng_verified": False}
    destination = port.ROOT / "artifacts" / "devices" / profile.device / "firmware-rng-contract.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2) + "\n")
    return report
