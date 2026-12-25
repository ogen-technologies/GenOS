from pathlib import Path
from contextlib import redirect_stdout
import io
import subprocess
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from retained_trial import decode_progress, request_recovery


class RetainedEvidenceTests(unittest.TestCase):
    def test_unplug_signal_is_available_before_a_slow_or_failed_journal_sync(self):
        transport = Mock()
        transport.run.return_value = subprocess.CompletedProcess([], 0, "", "OKAY [ 0.001s ]")
        journal = Mock()
        output = io.StringIO()

        def sync(*args, **kwargs):
            self.assertIn("UNPLUG_USB_NOW", output.getvalue())
            raise OSError("host journal sync unavailable")

        journal.event.side_effect = sync
        with redirect_stdout(output), self.assertRaisesRegex(OSError, "sync unavailable"):
            request_recovery(transport, Mock(recovery_command=("oem", "reboot-recovery")), journal)
        transport.run.assert_called_once_with(["oem", "reboot-recovery"])

    def test_a_rejected_reboot_never_requests_usb_disconnect(self):
        transport = Mock()
        transport.run.return_value = subprocess.CompletedProcess([], 0, "", "FAILED (remote)")
        output, journal = io.StringIO(), Mock()
        with redirect_stdout(output), self.assertRaises(RuntimeError):
            request_recovery(transport, Mock(recovery_command=("oem", "reboot-recovery")), journal)
        self.assertEqual(output.getvalue(), "")
        journal.event.assert_not_called()

    def test_normal_header_is_not_native_execution(self):
        self.assertFalse(decode_progress("ram console header, hw_status: 5, fiq step 0.\n")["ogen_marker"])

    def test_native_marker_carries_stage_and_privilege(self):
        data = decode_progress(f"ram console header, hw_status: 5, fiq step {0x4f470401}.\n")
        self.assertTrue(data["ogen_marker"])
        self.assertEqual((data["stage"], data["el"]), (0x40, 1))

    def test_bad_header_or_unrelated_code_never_confirms_execution(self):
        for text in ("", "fiq step 1", "ram console header, hw_status: 5, fiq step 4294967296."):
            with self.assertRaises(ValueError):
                decode_progress(text)
        for word in (0x4f470403, 0x4f471401, 0xaeedead1):
            self.assertFalse(decode_progress(f"ram console header, hw_status: 5, fiq step {word}.")["ogen_marker"])


if __name__ == "__main__":
    unittest.main()
