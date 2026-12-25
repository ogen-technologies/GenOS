from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from rng_check import PREFIX, HELPER, inspect_native


class FirmwareRngContractTests(unittest.TestCase):
    def fixture(self, target=256):
        raw = bytearray(512)
        raw[:len(PREFIX)] = PREFIX
        struct.pack_into("<I", raw, 40, 0x94000000 | ((target - 40) // 4))
        raw[256:256 + len(HELPER)] = HELPER
        return raw

    def test_arguments_and_actual_smc_return_helper_must_agree(self):
        self.assertEqual(inspect_native(self.fixture()), [{"caller_offset": 0, "helper_offset": 256}])
        for index in (0, 4, 8, 12, 16, 40, 256, 260, 264, 284):
            raw = self.fixture()
            raw[index] ^= 1
            with self.assertRaises(ValueError):
                inspect_native(raw)
        with self.assertRaises(ValueError):
            inspect_native(self.fixture(target=252))


if __name__ == "__main__":
    unittest.main()
