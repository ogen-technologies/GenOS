"""T40-only, experimental LK RAM handoff. No USB or partition operations.

This firmware's fastboot handler copies its ramdisk to ramdisk_addr, then
passes tags_addr to boot_linux_fdt without preparing that buffer. Supply the
exact board DTB there through that existing copy operation. The 'ramdisk' is
only a bounded DTB buffer, never executable installed-system content.
Static analysis motivates this experiment; it does not prove native boot.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys

import port

sys.path.insert(0, str(port.ROOT / "scripts"))
from device_support.boot_image import parse_header
from device_support.catalog import load
from device_support.probe_image import assemble, board_dtb, decode_kernel
from device_support.probe_profile import ProbeProfile

LK_SHA256 = "bd3fef353f8114362427b82586079ccaabf1b2abe286dfa08f48bf8330c8415e"
LK_VERSION = "k63v2_64_bsp-12d4dc0-20251226153316-20251226160911"
FDT_ADDRESS = 0x54000000
FDT_CAPACITY = 0x80000
PAGE = 2048
MAX_IMAGE = 2 * 1024 * 1024
KIND = "t40-experimental-ram-dtb-handoff"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def profile():
    value = ProbeProfile.load(load("mt6763-tablet"))
    if (value.bootloader_version != LK_VERSION or value.load_address != 0x40080000
            or value.maximum_memory_bytes != 0x180000):
        raise ValueError("The statically inspected T40 handoff contract changed")
    return value


def header():
    # Exact observed v1 layout; installed-system command line and identifiers
    # are not copied. os_version is firmware metadata retained from the stock.
    result = bytearray(PAGE)
    result[:8] = b"ANDROID!"
    struct.pack_into("<10I", result, 8, 1, 0x40080000, 0, 0x55000000,
                     0, 0x40f00000, FDT_ADDRESS, PAGE, 1, 0x12000195)
    struct.pack_into("<I", result, 1644, 1648)
    return result


def assemble_ram(raw, dtb, contract):
    if (contract.device != "mt6763-tablet" or contract.bootloader_version != LK_VERSION
            or contract.load_address != 0x40080000 or contract.maximum_memory_bytes != 0x180000
            or not 40 <= len(dtb) <= FDT_CAPACITY or dtb[:4] != b"\xd0\x0d\xfe\xed"
            or struct.unpack_from(">I", dtb, 4)[0] != len(dtb)
            or sha256(dtb) != contract.board_dtb_sha256):
        raise ValueError("Unverified board, native load window or FDT buffer")
    base = assemble(raw, dtb, header(), contract)
    result = bytearray(base)
    tree_buffer = dtb + bytes(FDT_CAPACITY - len(dtb))
    struct.pack_into("<II", result, 16, FDT_CAPACITY, FDT_ADDRESS)
    kernel_size = struct.unpack_from("<I", result, 8)[0]
    # Legacy v1 identifier: each unpadded component followed by its u32 size.
    digest = hashlib.sha1(usedforsecurity=False)
    for component in (result[PAGE:PAGE + kernel_size], tree_buffer, b"", b""):
        digest.update(component)
        digest.update(struct.pack("<I", len(component)))
    result[576:596] = digest.digest()
    result += tree_buffer
    if len(result) > MAX_IMAGE:
        raise ValueError("Experimental handoff exceeds its bounded transfer size")
    return bytes(result)


def verify_bytes(image, contract):
    if not PAGE <= len(image) <= MAX_IMAGE:
        raise ValueError("Invalid handoff size")
    info = parse_header(image[:1660], len(image))
    if (info["format"] != "legacy-boot-v1" or info["page_bytes"] != PAGE
            or info["payload_end"] != len(image)
            or info["declared_tags_address"] != FDT_ADDRESS
            or set(info["components"]) != {"kernel", "ramdisk"}):
        raise ValueError("Unexpected RAM handoff layout")
    kernel, buffer = (info["components"][name] for name in ("kernel", "ramdisk"))
    if (kernel["declared_load_address"] != 0x40080000
            or buffer["declared_load_address"] != FDT_ADDRESS or buffer["bytes"] != FDT_CAPACITY):
        raise ValueError("RAM handoff load address or capacity changed")
    raw, dtb = decode_kernel(image[PAGE:PAGE + kernel["bytes"]], contract)
    # Reassembly checks both DTB copies, zero-filled capacity, *all* header
    # fields, component sizes, identifier and padding. No free load addresses.
    if assemble_ram(raw, dtb, contract) != image:
        raise ValueError("Noncanonical or corrupted RAM handoff")
    return sha256(raw)


def read_bounded(path, maximum):
    with Path(path).open("rb") as stream:
        data = stream.read(maximum + 1)
    if len(data) > maximum:
        raise ValueError("Input exceeds its bound: " + str(path))
    return data


def prepare(raw_path, snapshot, lk_path, output, mode):
    port.require_isolated_profile()
    if mode not in ("trace", "visual"):
        raise ValueError("Unknown diagnostic mode")
    contract = profile()
    if sha256(read_bounded(lk_path, 2 * 1024 * 1024)) != LK_SHA256:
        raise ValueError("Exact privately inspected LK image required")
    stock = read_bounded(Path(snapshot) / "boot.img", contract.boot_partition_bytes)
    dtb = board_dtb(stock, contract)
    raw = read_bounded(raw_path, contract.maximum_memory_bytes)
    image = assemble_ram(raw, dtb, contract)
    payload_hash = verify_bytes(image, contract)
    metadata = {"schema": 1, "device": contract.device, "kind": KIND,
                "sha256": sha256(image), "bytes": len(image), "native_payload_sha256": payload_hash,
                "board_dtb_sha256": contract.board_dtb_sha256, "lk_sha256": LK_SHA256,
                "bootloader_version": LK_VERSION, "fdt_address": FDT_ADDRESS, "fdt_capacity": FDT_CAPACITY,
                "diagnostic_mode": mode, "partition_writes": False, "native_execution_confirmed": False}
    output = Path(output)
    if output.suffix != ".img" or output.exists() or output.with_suffix(".json").exists():
        raise ValueError("Choose new .img and .json paths; existing artifacts are never replaced")
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("xb") as stream:
        stream.write(image)
    with output.with_suffix(".json").open("x") as stream:
        json.dump(metadata, stream, indent=2)
        stream.write("\n")
    return metadata


def validate_artifact(path):
    contract = profile()
    path = Path(path)
    if path.suffix != ".img":
        raise ValueError("Expected an experimental .img artifact")
    image = read_bounded(path, MAX_IMAGE)
    meta = json.loads(read_bounded(path.with_suffix(".json"), 16384))
    expected = {"schema": 1, "device": contract.device, "kind": KIND, "sha256": sha256(image),
                "bytes": len(image), "native_payload_sha256": verify_bytes(image, contract),
                "board_dtb_sha256": contract.board_dtb_sha256, "lk_sha256": LK_SHA256,
                "bootloader_version": LK_VERSION, "fdt_address": FDT_ADDRESS, "fdt_capacity": FDT_CAPACITY,
                "partition_writes": False, "native_execution_confirmed": False}
    if any(meta.get(key) != value for key, value in expected.items()) or meta.get("diagnostic_mode") not in ("visual", "trace"):
        raise ValueError("Experimental image metadata differs from its verified bytes/board")
    # Return the actual verified bytes, not a pathname that a later build can
    # replace before USB opens it.
    return contract, image, meta
