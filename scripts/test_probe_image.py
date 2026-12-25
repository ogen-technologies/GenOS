import struct
from dataclasses import replace
import hashlib
import unittest
import zlib

from device_support.probe_image import assemble, board_dtb, verify_probe_bytes
from device_support.boot_image import parse_header
from device_support.probe_profile import ProbeProfile
from device_support.catalog import load

PROFILE = ProbeProfile.load(load("mt6763-tablet"))


def native_image():
    raw = bytearray(8192)
    struct.pack_into("<IIQQQ", raw, 0, 0x14000010, 0, 0x80000, 65536, 0xa)
    raw[56:60] = b"ARM\x64"
    return raw


def container_header():
    header = bytearray(2048)
    header[:8] = b"ANDROID!"
    struct.pack_into("<10I", header, 8, 4096, 0x40080000, 0, 0x55000000,
                     0, 0x40f00000, 0x54000000, 2048, 1, 0)
    struct.pack_into("<I", header, 1644, 1648)
    header[64:79] = b"private=fixture"
    return header


class ProbePackagingTests(unittest.TestCase):
    def test_container_retains_only_native_payload_and_board_data(self):
        raw = native_image()
        dtb = b"board-dtb-fixture"
        header = container_header()
        saved_header = bytes(header)
        image = assemble(raw, dtb, header, PROFILE)
        self.assertEqual(bytes(header), saved_header, "never mutate a stock template")
        self.assertNotIn(b"private=fixture", image)
        self.assertEqual(image[64:576].split(b"\0", 1)[0], b"bootopt=64S3,32N2,64N2")
        payload_size = struct.unpack_from("<I", image, 8)[0]
        decoder = zlib.decompressobj(31)
        self.assertEqual(decoder.decompress(image[2048:2048 + payload_size]), raw)
        padding = len(decoder.unused_data) - len(dtb)
        self.assertEqual(decoder.unused_data, bytes(padding) + dtb)
        self.assertGreaterEqual(payload_size, PROFILE.minimum_kernel_bytes)
        self.assertEqual(image.index(dtb) % 8, 0, "DTB alignment is independent of gzip size")
        self.assertEqual(len(image) % 2048, 0)
        self.assertEqual(image, assemble(raw, dtb, header, PROFILE), "reproducible gzip timestamp")

    def test_wrong_native_header_cannot_be_packaged(self):
        for offset, value in ((8, 0x200000), (16, 0x2000000), (16, 8), (24, 0)):
            raw = native_image()
            struct.pack_into("<Q", raw, offset, value)
            with self.subTest(offset=offset, value=value), self.assertRaises(ValueError):
                assemble(raw, b"dtb", container_header(), PROFILE)
        raw = native_image()
        raw[56:60] = b"ELF!"
        with self.assertRaises(ValueError):
            assemble(raw, b"dtb", container_header(), PROFILE)

    def test_fixed_firmware_window_contains_the_entire_aligned_tree(self):
        # Independently reproduce the exact LK read arguments, including its
        # u32 underflow for tiny kernels and a tree whose length is not aligned.
        dtb = b"\xd0\x0d\xfe\xed" + bytes(101453)
        profile = replace(PROFILE, board_dtb_sha256=hashlib.sha256(dtb).hexdigest())
        for minimum in (0, 524288):
            contract = replace(profile, minimum_kernel_bytes=minimum)
            image = assemble(native_image(), dtb, container_header(), contract)
            ks = struct.unpack_from("<I", image, 8)[0]
            offset = ((ks + 4096 - 524288 - 1) & 0xffffffff) & 0xfffff800
            if minimum == 0:
                self.assertGreater(offset, profile.boot_partition_bytes)
                self.assertLess(ks, 524288)
            else:
                tree_start = 2048 + ks - len(dtb)
                self.assertEqual(tree_start % 8, 0)
                self.assertLessEqual(offset, tree_start)
                self.assertGreaterEqual(offset + 524288, tree_start + len(dtb))
                self.assertLessEqual(offset + 524288, len(image))
                self.assertEqual(verify_probe_bytes(image, contract), hashlib.sha256(native_image()).hexdigest())

    def test_extra_padding_corruption_and_truncated_gzip_are_rejected(self):
        dtb = b"fixture-board"
        profile = replace(PROFILE, board_dtb_sha256=hashlib.sha256(dtb).hexdigest())
        image = assemble(native_image(), dtb, container_header(), profile)
        extra = assemble(native_image(), dtb, container_header(), replace(profile, minimum_kernel_bytes=524296))
        with self.assertRaises(ValueError):
            verify_probe_bytes(extra, profile)
        for offset in (4096, 8192, image.index(dtb) - 1, 2048 + 20):
            damaged = bytearray(image)
            damaged[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                verify_probe_bytes(damaged, profile)

    def test_profile_without_fixed_window_keeps_minimal_padding(self):
        profile = replace(PROFILE, minimum_kernel_bytes=0)
        image = assemble(native_image(), b"fixture", container_header(), profile)
        self.assertLess(len(image), 8192)

    def test_other_devices_stock_bytes_are_not_accepted(self):
        with self.assertRaises(ValueError):
            board_dtb(b"unverified firmware", PROFILE)

    def test_recovery_overlay_keeps_its_own_layout_and_is_not_a_ramdisk(self):
        dtb, overlay = b"fixture-board", b"fixture-overlay"
        profile = replace(PROFILE, board_dtb_sha256=hashlib.sha256(dtb).hexdigest(),
                          recovery_dtbo_sha256=hashlib.sha256(overlay).hexdigest())
        raw = native_image()
        image = assemble(raw, dtb, container_header(), profile, overlay)
        info = parse_header(image[:1660], len(image))
        self.assertEqual(set(info["components"]), {"kernel", "recovery_dtbo"})
        part = info["components"]["recovery_dtbo"]
        self.assertEqual(image[part["offset"]:part["offset"] + part["bytes"]], overlay)
        self.assertEqual(verify_probe_bytes(image, profile, recovery=True), hashlib.sha256(raw).hexdigest())
        with self.assertRaises(ValueError):
            verify_probe_bytes(image, profile, recovery=False)

    def test_header_mode_identity_and_padding_corruption_are_rejected(self):
        dtb = b"fixture-board"
        profile = replace(PROFILE, board_dtb_sha256=hashlib.sha256(dtb).hexdigest())
        image = assemble(native_image(), dtb, container_header(), profile)
        self.assertEqual(verify_probe_bytes(image, profile), hashlib.sha256(native_image()).hexdigest())
        for offset in (12, 64, 576, len(image) - 1):
            damaged = bytearray(image)
            damaged[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                verify_probe_bytes(damaged, profile)


if __name__ == "__main__":
    unittest.main()
