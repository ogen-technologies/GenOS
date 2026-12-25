from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import lk_memory_check as check


class FirmwareMemoryEvidenceTests(unittest.TestCase):
    def test_captured_log_corroborates_exact_regions_without_ignoring_conflicting_allocations(self):
        log = "\n".join(f"[6613] mblock_reserve-R[{i}].start: 0x{start:x}, sz: 0x{size:x} map: {mapping} name: {name}"
                        for i, (name, (start, size, _, mapping)) in enumerate(check.EXPECTED.items()))
        self.assertTrue(all(check.corroborate(log).values()))
        self.assertFalse(check.corroborate("")["kernel_addr_mb"])
        changed = log + "\nmblock_reserve-R[7].start: 0x40080000, sz: 0x100000 map: 0 name: kernel_addr_mb"
        self.assertFalse(check.corroborate(changed)["kernel_addr_mb"])
        with self.assertRaises(ValueError):
            check.corroborate("x" * (2 * 1024 * 1024 + 1))

    def test_unknown_firmware_never_reaches_emulation(self):
        with self.assertRaises(ValueError):
            check.execute(bytes(2048), bytes(2048))


if __name__ == "__main__":
    unittest.main()
