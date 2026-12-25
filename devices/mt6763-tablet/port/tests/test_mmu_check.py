import importlib.util
from pathlib import Path
import sys
import unittest

BOARD = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(BOARD))
spec = importlib.util.spec_from_file_location("t40_mmu_check", BOARD / "mmu_check.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

OUTPUT = """T40_MMU_SELFTEST entry_el=1
MMU4K_ON tables=13 bytes=53248
EXPECTED_FAULT kind=1 esr=0x9600004f
EXPECTED_FAULT kind=2 esr=0x96000007
EXPECTED_FAULT kind=3 esr=0x8600000f
MMU4K_PASS entry_el=1 faults=3 el0=denied firmware_neighbors=unmapped
"""


class MmuEvidenceTests(unittest.TestCase):
    def test_success_requires_the_expected_cpu_protection_syndromes(self):
        result = check.validate_output(OUTPUT, 1)
        self.assertTrue(result["passed"])
        self.assertEqual(result["table_bytes"], 53248)

    def test_missing_fault_false_pass_or_wrong_entry_never_count_as_success(self):
        for output in (OUTPUT.replace("esr=0x9600004f", "esr=0x96000007"),
                       OUTPUT.replace("EXPECTED_FAULT kind=2 esr=0x96000007\n", ""),
                       OUTPUT + "MMU4K_FAIL\n", OUTPUT + OUTPUT,
                       OUTPUT.replace("bytes=53248", "bytes=4096"),
                       OUTPUT.replace("entry_el=1", "entry_el=2")):
            with self.subTest(output=output), self.assertRaises(RuntimeError):
                check.validate_output(output, 1)


if __name__ == "__main__":
    unittest.main()
