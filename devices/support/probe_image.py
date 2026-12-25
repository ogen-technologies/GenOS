"""Package an original Rust ARM64 probe in this board's observed boot format.

The stock kernel is discarded. Only the board DTB and the container metadata
are retained as firmware inputs; the private original is never overwritten.
"""
import gzip
import hashlib
import json
from pathlib import Path
import struct
import zlib

from .boot_image import parse_header
from .probe_profile import ProbeProfile
from .probe_session import extract as diagnostic_session


def board_dtb(stock, profile):
    if hashlib.sha256(stock).hexdigest() != profile.stock_boot_sha256:
        raise ValueError("The template must be the exact backed-up boot image of this board")
    description = parse_header(stock[:1660], len(stock))
    if (description["format"] != "legacy-boot-v1" or description["page_bytes"] != 2048
            or set(description["components"]) != {"kernel"}
            or description["components"]["kernel"]["declared_load_address"] != profile.load_address):
        raise ValueError("Unexpected stock boot layout")
    component = description["components"]["kernel"]
    compressed = stock[component["offset"]:component["offset"] + component["bytes"]]
    decoder = zlib.decompressobj(31)
    original = decoder.decompress(compressed, 64 * 1024 * 1024)
    if not decoder.eof or decoder.unconsumed_tail or original[56:60] != b"ARM\x64":
        raise ValueError("Stock ARM64 gzip stream rejected")
    dtb = decoder.unused_data
    if len(dtb) < 40 or dtb[:4] != b"\xd0\x0d\xfe\xed" or struct.unpack_from(">I", dtb, 4)[0] != len(dtb):
        raise ValueError("Expected one exact appended board DTB")
    if hashlib.sha256(dtb).hexdigest() != profile.board_dtb_sha256:
        raise ValueError("Appended board DTB differs from the BSP evidence")
    return dtb


def assemble(raw, dtb, template_header, profile, recovery_dtbo=b""):
    if (len(raw) < 64 or raw[56:60] != b"ARM\x64"
            or struct.unpack_from("<Q", raw, 8)[0] != 0x80000
            or not len(raw) <= struct.unpack_from("<Q", raw, 16)[0] <= profile.maximum_memory_bytes
            or struct.unpack_from("<Q", raw, 24)[0] != 0xa):
        raise ValueError("Native probe ARM64 header or memory footprint rejected")
    if len(template_header) != 2048:
        raise ValueError("Unexpected container page")
    header = bytearray(template_header)
    # Remove installed-system options/IDs, but retain the BSP's firmware mode
    # selector: LK consumes bootopt *before* passing control to our ARM64 code.
    header[64:1632] = bytes(1568)
    command_line = profile.firmware_command_line.encode("ascii")
    header[64:64 + len(command_line)] = command_line
    compressed = gzip.compress(raw, compresslevel=9, mtime=0)
    # Some firmware reads a fixed window ending at the aligned kernel end.
    # The minimum belongs to the board contract, never to the native kernel.
    # Pad *before* the DTB so discovery still finds it at the tail, aligned.
    tree_offset = (max(len(compressed), profile.minimum_kernel_bytes - len(dtb)) + 7) & ~7
    payload = compressed + bytes(tree_offset - len(compressed)) + dtb
    struct.pack_into("<I", header, 8, len(payload))
    overlay_offset = (2048 + len(payload) + 2047) & ~2047
    struct.pack_into("<IQ", header, 1632, len(recovery_dtbo), overlay_offset if recovery_dtbo else 0)
    legacy_id = hashlib.sha1(payload + struct.pack("<I", len(payload)) + bytes(8)
                            + recovery_dtbo + struct.pack("<I", len(recovery_dtbo)), usedforsecurity=False).digest()
    header[576:596] = legacy_id
    image = bytes(header) + payload
    image += bytes((-len(image)) % 2048)
    if recovery_dtbo:
        image += recovery_dtbo
        image += bytes((-len(image)) % 2048)
    if len(image) > min(profile.maximum_transfer_bytes, profile.boot_partition_bytes,
                        profile.recovery_partition_bytes):
        raise ValueError("Diagnostic container exceeds the board transfer/partition bound")
    parse_header(image[:1660], len(image))
    return image


def decode_kernel(payload, profile):
    """Decode bounded native bytes and the exact DTB across zero padding.

    Callers must reassemble canonically to validate header, ID and exact padding
    length. This shared decoder also serves board-specific container adapters.
    """
    if not profile.minimum_kernel_bytes <= len(payload) <= profile.maximum_transfer_bytes:
        raise ValueError("Native kernel container size rejected")
    decoder = zlib.decompressobj(31)
    try:
        raw = decoder.decompress(payload, profile.maximum_memory_bytes + 1)
    except zlib.error as error:
        raise ValueError("Invalid compressed native probe") from error
    if not decoder.eof or decoder.unconsumed_tail or len(raw) > profile.maximum_memory_bytes:
        raise ValueError("Unbounded or incomplete native probe")
    dtb = decoder.unused_data.lstrip(b"\0")
    if (not dtb or (len(payload) - len(dtb)) % 8
            or hashlib.sha256(dtb).hexdigest() != profile.board_dtb_sha256):
        raise ValueError("Unexpected board DTB or alignment in native probe")
    return raw, dtb


def verify_probe_bytes(image, profile, *, recovery=False):
    """Validate executable bytes as well as the manifest, before any transfer."""
    info = parse_header(image[:1660], len(image))
    expected = {"kernel", "recovery_dtbo"} if recovery else {"kernel"}
    if (info["format"] != "legacy-boot-v1" or info["page_bytes"] != 2048
            or set(info["components"]) != expected
            or info["payload_end"] != len(image)
            or info["components"]["kernel"]["declared_load_address"] != profile.load_address):
        raise ValueError("Unexpected probe container layout")
    kernel = info["components"]["kernel"]
    raw, dtb = decode_kernel(image[kernel["offset"]:kernel["offset"] + kernel["bytes"]], profile)
    overlay = b""
    if recovery:
        part = info["components"]["recovery_dtbo"]
        overlay = image[part["offset"]:part["offset"] + part["bytes"]]
        if hashlib.sha256(overlay).hexdigest() != profile.recovery_dtbo_sha256:
            raise ValueError("Unexpected recovery overlay")
    if assemble(raw, dtb, image[:2048], profile, overlay) != image:
        raise ValueError("Noncanonical probe header, command line, ID or padding")
    return hashlib.sha256(raw).hexdigest()


def package_probe(device, raw_path, stock_path, output, *, stock_recovery=None, mode="visual", trace_workload_seconds=0):
    if mode not in ("visual", "trace"):
        raise ValueError("Unknown diagnostic mode")
    if (type(trace_workload_seconds) is not int or not 0 <= trace_workload_seconds <= 60
            or (mode != "trace" and trace_workload_seconds != 0)):
        raise ValueError("Invalid bounded trace workload duration")
    profile = ProbeProfile.load(device)
    raw_path, stock_path, output = map(Path, (raw_path, stock_path, output))
    if output.exists() or output.with_suffix(".json").exists():
        raise FileExistsError("Choose new diagnostic output paths; image and metadata are immutable")
    stock = stock_path.read_bytes()
    raw = raw_path.read_bytes()
    session = diagnostic_session(raw)
    dtb = board_dtb(stock, profile)
    overlay = b""
    if stock_recovery is not None:
        recovery = Path(stock_recovery).read_bytes()
        if hashlib.sha256(recovery).hexdigest() != profile.stock_recovery_sha256:
            raise ValueError("Recovery template differs from this board's original")
        component = parse_header(recovery[:1660], len(recovery))["components"]["recovery_dtbo"]
        overlay = recovery[component["offset"]:component["offset"] + component["bytes"]]
    image = assemble(raw, dtb, stock[:2048], profile, overlay)
    verify_probe_bytes(image, profile, recovery=stock_recovery is not None)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("xb") as stream:
        stream.write(image)
    metadata = {"schema": 1, "device": device.id, "kind": "native-diagnostic-probe",
                "sha256": hashlib.sha256(image).hexdigest(), "bytes": len(image),
                "native_payload_sha256": hashlib.sha256(raw).hexdigest(),
                "board_dtb_sha256": hashlib.sha256(dtb).hexdigest(),
                "stock_template_sha256": profile.stock_boot_sha256,
                "boot_path": "recovery" if stock_recovery is not None else "temporary",
                "diagnostic_mode": mode,
                "diagnostic_session": session,
                "firmware_command_line": profile.firmware_command_line,
                "load_address": profile.load_address, "persistent_installation": False,
                "native_boot_observed": False,
                "minimum_kernel_bytes": profile.minimum_kernel_bytes,
                "trace_workload_seconds": trace_workload_seconds,
                "auto_reset_seconds": 45 if mode == "visual" else profile.trace_reset_seconds + trace_workload_seconds}
    with output.with_suffix(".json").open("x") as stream:
        stream.write(json.dumps(metadata, indent=2) + "\n")
    return metadata
