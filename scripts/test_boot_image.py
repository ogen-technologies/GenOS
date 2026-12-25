import struct
import unittest

from device_support.boot_image import parse_header


def header(version=1):
    result = bytearray(1660)
    result[:8] = b"ANDROID!"
    struct.pack_into("<10I", result, 8, 4096, 0x40080000, 0, 0, 0, 0, 0x54000000, 2048, version, 0)
    struct.pack_into("<I", result, 1644, (1632, 1648, 1660)[version])
    return result


class BootImageTests(unittest.TestCase):
    def test_stock_layout_is_evidence_not_native_boot_authorization(self):
        for version in (0, 1, 2):
            result = parse_header(header(version), 8192)
            self.assertEqual(result["components"]["kernel"], {
                "offset": 2048, "bytes": 4096, "declared_load_address": 0x40080000})
            self.assertNotIn("ramdisk", result["components"])
            self.assertFalse(result["native_boot_compatible"])

    def test_size_magic_version_and_alignment_are_checked(self):
        mutations = [(0, b"NOTBOOT!"), (8, struct.pack("<I", 0)),
                     (8, struct.pack("<I", 0xffffffff)), (36, struct.pack("<I", 2050)),
                     (40, struct.pack("<I", 4)), (1644, struct.pack("<I", 1))]
        for offset, replacement in mutations:
            data = header()
            data[offset:offset + len(replacement)] = replacement
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                parse_header(data, 8192)
        for data, size in ((header()[:1000], 8192), (header(), 4096), (header(), 256 * 1024**2)):
            with self.assertRaises(ValueError):
                parse_header(data, size)

    def test_dtbo_offset_cannot_point_into_another_component(self):
        data = header()
        struct.pack_into("<IQ", data, 1632, 2048, 2048)
        with self.assertRaisesRegex(ValueError, "recovery_dtbo"):
            parse_header(data, 8192)
        struct.pack_into("<IQ", data, 1632, 2048, 6144)
        result = parse_header(data, 8192)
        self.assertEqual(result["payload_end"], 8192)
        self.assertEqual(result["components"]["recovery_dtbo"]["offset"], 6144)

    def test_v2_dtb_is_bounded(self):
        data = header(2)
        struct.pack_into("<IQ", data, 1648, 2048, 0x54000000)
        self.assertEqual(parse_header(data, 8192)["components"]["dtb"]["offset"], 6144)
        with self.assertRaises(ValueError):
            parse_header(data, 6144)


if __name__ == "__main__":
    unittest.main()
