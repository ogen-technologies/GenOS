from dataclasses import replace
import hashlib
from pathlib import Path
import struct
import sys
import unittest
import zlib

BOARD = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(BOARD))
import ram_image as ram
from device_support.boot_image import parse_header
from device_support.probe_image import verify_probe_bytes


def fixture():
    raw = bytearray(8192)
    struct.pack_into("<IIQQQ", raw, 0, 0x14000010, 0, 0x80000, 65536, 0xa)
    raw[56:60] = b"ARM\x64"
    dtb = bytearray(104)
    struct.pack_into(">10I", dtb, 0, 0xd00dfeed, len(dtb), 56, 72, 40, 17, 16, 0, 32, 16)
    contract = replace(ram.profile(), board_dtb_sha256=ram.sha256(dtb))
    return bytes(raw), bytes(dtb), contract


class RamHandoffTests(unittest.TestCase):
    def test_loader_copy_places_exact_dtb_at_tags_and_retains_only_native_executable(self):
        raw, dtb, contract = fixture()
        image = ram.assemble_ram(raw, dtb, contract)
        info = parse_header(image[:1660], len(image))
        kernel, buffer = (info["components"][key] for key in ("kernel", "ramdisk"))
        # Model the observed fastboot memcpy arguments independently from the
        # packager: page + align_up(kernel_size, page), ramdisk_addr, size.
        ks, ka, rs, ra = struct.unpack_from("<4I", image, 8)
        source = 2048 + (ks + 2047) // 2048 * 2048
        self.assertEqual(source, buffer["offset"])
        self.assertEqual(ra, info["declared_tags_address"])
        self.assertEqual((ra, rs), (0x54000000, 0x80000))
        self.assertEqual(image[source:source + len(dtb)], dtb)
        self.assertEqual(image[source + len(dtb):source + rs], bytes(rs - len(dtb)))
        self.assertEqual(zlib.decompress(image[2048:2048 + ks], 31), raw)
        self.assertEqual(ka, 0x40080000)
        self.assertLessEqual(ka + contract.maximum_memory_bytes, ra)
        self.assertLessEqual(ra + rs, 0x54400000)  # next observed reserved firmware area
        self.assertLess(ra + rs, 0x56000000)  # no overlap with LK or compressed source
        identifier = hashlib.sha1(usedforsecurity=False)
        identifier.update(image[kernel["offset"]:kernel["offset"] + ks])
        identifier.update(struct.pack("<I", ks))
        identifier.update(image[source:source + rs])
        identifier.update(struct.pack("<III", rs, 0, 0))
        self.assertEqual(image[576:596], identifier.digest())
        self.assertEqual(ram.verify_bytes(image, contract), ram.sha256(raw))
        self.assertEqual(image, ram.assemble_ram(raw, dtb, contract))

    def test_experimental_container_cannot_be_sent_as_a_standard_or_recovery_probe(self):
        raw, dtb, contract = fixture()
        image = ram.assemble_ram(raw, dtb, contract)
        for recovery in (True, False):
            with self.subTest(recovery=recovery), self.assertRaises(ValueError):
                verify_probe_bytes(image, contract, recovery=recovery)

    def test_every_address_id_command_line_and_both_dtb_copies_are_checked(self):
        raw, dtb, contract = fixture()
        image = ram.assemble_ram(raw, dtb, contract)
        info = parse_header(image[:1660], len(image))
        k = info["components"]["kernel"]
        r = info["components"]["ramdisk"]
        for offset in (12, 16, 20, 24, 28, 32, 36, 40, 44, 64, 576, 596,
                       1632, 1644, 1648, 2048, k["offset"] + k["bytes"] - 1,
                       r["offset"], r["offset"] + len(dtb), len(image) - 1):
            damaged = bytearray(image)
            damaged[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                ram.verify_bytes(damaged, contract)
        for damaged in (image[:-1], image + bytes(2048), image[:2048]):
            with self.assertRaises(ValueError):
                ram.verify_bytes(damaged, contract)

    def test_unknown_bootloader_board_footprint_or_tree_cannot_change_the_contract(self):
        raw, dtb, contract = fixture()
        for changed in (replace(contract, device="other"), replace(contract, load_address=0x50000000),
                        replace(contract, bootloader_version="unknown"),
                        replace(contract, maximum_memory_bytes=0x200000),
                        replace(contract, board_dtb_sha256="0" * 64)):
            with self.assertRaises(ValueError):
                ram.assemble_ram(raw, dtb, changed)
        for invalid in (dtb + b"extra", dtb[:39], b"bad!" + dtb[4:], bytes(ram.FDT_CAPACITY + 1)):
            with self.assertRaises(ValueError):
                ram.assemble_ram(raw, invalid, contract)
        oversized = bytearray(raw)
        struct.pack_into("<Q", oversized, 16, 0x10000000)
        with self.assertRaises(ValueError):
            ram.assemble_ram(oversized, dtb, contract)


if __name__ == "__main__":
    unittest.main()
