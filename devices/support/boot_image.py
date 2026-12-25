"""Inspect legacy boot containers without executing or repackaging their code.

This is host-side format evidence, not an Android dependency of OGEN. Addresses
in a stock image never constitute a safe native memory map by themselves.
Layout reference: platform/system/tools/mkbootimg/include/bootimg/bootimg.h.
"""
from pathlib import Path
import struct

MAX_IMAGE_BYTES = 128 * 1024 * 1024


def parse_header(header, file_size):
    if not 1632 <= file_size <= MAX_IMAGE_BYTES or len(header) < 1632 or header[:8] != b"ANDROID!":
        raise ValueError("Conteneur boot historique absent, tronqué ou trop volumineux")
    kernel_size, kernel_address, ramdisk_size, ramdisk_address, second_size, second_address, \
        tags_address, page_size, version, _ = struct.unpack_from("<10I", header, 8)
    if version not in (0, 1, 2):
        raise ValueError("Version de conteneur non prise en charge ; aucune interprétation supposée")
    if page_size not in (2048, 4096, 8192, 16384, 32768, 65536) or not kernel_size:
        raise ValueError("Page ou noyau invalide dans le conteneur boot")
    header_size = (1632, 1648, 1660)[version]
    if len(header) < header_size:
        raise ValueError("En-tête boot tronqué")
    if version and struct.unpack_from("<I", header, 1644)[0] != header_size:
        raise ValueError("Taille d'en-tête incompatible avec sa version")
    cursor = page_size
    components = {}

    def append(name, size, address=None):
        nonlocal cursor
        if size:
            end = cursor + size
            aligned = (end + page_size - 1) // page_size * page_size
            if end > file_size or aligned > file_size:
                raise ValueError(f"Composant {name} hors de l'image")
            components[name] = {"offset": cursor, "bytes": size}
            if address is not None:
                components[name]["declared_load_address"] = address
            cursor = aligned

    append("kernel", kernel_size, kernel_address)
    append("ramdisk", ramdisk_size, ramdisk_address)
    append("second", second_size, second_address)
    if version:
        dtbo_size, dtbo_offset = struct.unpack_from("<IQ", header, 1632)
        if (dtbo_size and dtbo_offset != cursor) or (not dtbo_size and dtbo_offset != 0):
            raise ValueError("Position recovery_dtbo incohérente")
        append("recovery_dtbo", dtbo_size)
    if version == 2:
        dtb_size, dtb_address = struct.unpack_from("<IQ", header, 1648)
        append("dtb", dtb_size, dtb_address)
    return {"format": f"legacy-boot-v{version}", "page_bytes": page_size,
            "container_bytes": file_size, "payload_end": cursor,
            "declared_tags_address": tags_address, "components": components,
            "native_boot_compatible": False,
            "note": "Inspection de format uniquement ; ABI CPU, réservations, pilotes et récupération restent à valider"}


def inspect_image(path):
    path = Path(path)
    with path.open("rb") as stream:
        description = parse_header(stream.read(1660), path.stat().st_size)
        stream.seek(description["components"]["kernel"]["offset"])
        start = stream.read(64)
    description["kernel_encoding"] = (
        "gzip" if start.startswith(b"\x1f\x8b") else
        "aarch64-image" if start[56:60] == b"ARM\x64" else "unidentified")
    return description
