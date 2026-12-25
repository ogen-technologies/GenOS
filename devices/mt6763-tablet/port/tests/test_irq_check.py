from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from irq_check import validate_output

OUTPUT = "IRQ_VECTOR_START entry_el=2 sre=f\nIRQ_VECTOR_PASS entry_el=2 count=100 elapsed=62500000 hz=62500000 unexpected=0\n"


class IrqCpuEvidenceTests(unittest.TestCase):
    def test_architectural_counter_and_irq_completion_are_required(self):
        self.assertEqual(validate_output(OUTPUT, 2)["interrupts"], 100)
        for output in (OUTPUT.replace("count=100", "count=0"), OUTPUT.replace("elapsed=62500000", "elapsed=0"),
                       OUTPUT.replace("unexpected=0", "unexpected=1"), OUTPUT + OUTPUT,
                       OUTPUT + "IRQ_VECTOR_FAIL panic\n", OUTPUT.replace("entry_el=2", "entry_el=1")):
            with self.assertRaises(RuntimeError):
                validate_output(output, 2)


if __name__ == "__main__":
    unittest.main()
