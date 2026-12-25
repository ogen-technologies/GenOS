from contextlib import ExitStack
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

BOARD = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(BOARD))
import ram_trial as trial


class RamTrialTests(unittest.TestCase):
    def environment(self, folder, stack):
        # These transport tests start after admission; rejection ordering is
        # exercised separately in test_safety_admission.py without this mock.
        stack.enter_context(patch('device_support.lab_safety.require', return_value={'fixture':'admitted'}))
        journal = Mock(path=Path(folder) / "session.json")
        transport = Mock()
        patches = {
            "require_no_pending_restore": Mock(), "connect": Mock(),
            "root_normal": Mock(), "require_originals": Mock(),
            "require_trace_layout": Mock(), "require_battery": Mock(),
            "trace_records": Mock(return_value=[]), "Journal": Mock(return_value=journal),
            "Fastboot": Mock(return_value=transport), "enter_bootloader": Mock(), "wait_normal": Mock(),
            "checked_shell": Mock(return_value="1"),
        }
        for name, value in patches.items():
            stack.enter_context(patch.object(trial, name, value))
        stack.enter_context(patch.object(trial.shutil, "which", return_value="/test/fastboot"))
        stack.enter_context(patch.object(trial.ram_image, "validate_artifact", return_value=(
            trial.ram_image.profile(), b"verified-immutable-payload", {"sha256": "fixture", "diagnostic_mode": "trace"})))
        return journal, transport, patches

    def test_success_transfers_only_verified_snapshot_and_never_means_native_execution(self):
        with tempfile.TemporaryDirectory() as folder, ExitStack() as stack:
            journal, transport, patches = self.environment(folder, stack)

            def boot(path):
                self.assertEqual(path.read_bytes(), b"verified-immutable-payload")
                self.assertEqual(path.stat().st_mode & 0o777, 0o400)
                return "Booting OKAY"

            transport.boot.side_effect = boot
            trial.run(Path(folder) / "source-changed-after-validation.img", "selected")
            transport.boot.assert_called_once()
            transport.reboot.assert_not_called()
            self.assertEqual(patches["require_originals"].call_count, 2)
            self.assertEqual(journal.event.call_args.args[0], "normal_return_verified")
            for event in journal.event.call_args_list:
                self.assertFalse(event.kwargs.get("native_execution_observed", False))
                self.assertFalse(event.kwargs.get("partition_writes", False))
            self.assertEqual({call[0] for call in transport.mock_calls}, {"require_board", "boot"})

    def test_pending_recovery_or_different_originals_block_reboot_and_transfer(self):
        for gate in ("require_no_pending_restore", "require_originals"):
            with tempfile.TemporaryDirectory() as folder, ExitStack() as stack:
                _, transport, patches = self.environment(folder, stack)
                patches[gate].side_effect = RuntimeError("baseline rejected")
                with self.assertRaisesRegex(RuntimeError, "baseline rejected"):
                    trial.run("unused.img", "selected")
                patches["enter_bootloader"].assert_not_called()
                transport.boot.assert_not_called()

    def test_uncertain_boot_is_never_retried_but_normal_return_is_still_checked(self):
        for present in (False, True):
            with tempfile.TemporaryDirectory() as folder, ExitStack() as stack:
                journal, transport, patches = self.environment(folder, stack)
                transport.boot.side_effect = RuntimeError("uncertain boot reply")
                transport.present.return_value = present
                with self.assertRaisesRegex(RuntimeError, "uncertain boot reply"):
                    trial.run("unused.img", "selected")
                transport.boot.assert_called_once()
                self.assertEqual(transport.reboot.call_count, int(present))
                patches["wait_normal"].assert_called_once()
                self.assertEqual(patches["require_originals"].call_count, 2)
                self.assertEqual(journal.event.call_args.args[0], "normal_return_verified")

    def test_post_boot_readback_failure_never_records_a_verified_return(self):
        with tempfile.TemporaryDirectory() as folder, ExitStack() as stack:
            journal, _, patches = self.environment(folder, stack)
            patches["require_originals"].side_effect = [None, RuntimeError("readback changed")]
            with self.assertRaisesRegex(RuntimeError, "readback changed"):
                trial.run("unused.img", "selected")
            self.assertEqual(journal.event.call_args.args[0], "normal_return_unverified")


if __name__ == "__main__":
    unittest.main()
