"""The acceptance batch cannot turn skipped tests or live USB into a pass."""
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace
import subprocess
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import host_recovery_check as check


class HostRecoveryCheck(unittest.TestCase):
    def injected(self, method):
        case = type('InjectedCase', (unittest.TestCase,), {name: method for name in check.CASES})
        stack = ExitStack()
        self.addCleanup(stack.close)
        spec = SimpleNamespace(loader=SimpleNamespace(exec_module=Mock()))
        stack.enter_context(patch.object(check.importlib.util, 'spec_from_file_location', return_value=spec))
        stack.enter_context(patch.object(check.importlib.util, 'module_from_spec', return_value=SimpleNamespace(OwnedProbe=case)))

    def test_real_recovery_scenarios_execute_without_physical_claims(self):
        result = check.run()
        self.assertEqual(result['executed'], 12)
        self.assertIn('test_decoder_failure_keeps_capture_restores_then_replays_without_usb', result['cases'])
        self.assertIn('test_replay_refuses_pending_foreign_changed_or_reassigned_capture', result['cases'])
        self.assertEqual(tuple(result['cases']), check.CASES)
        self.assertFalse(result['device_mutations'])
        self.assertFalse(result['physical_restore_readback_verified'])

    def test_skipped_case_is_not_qualification(self):
        def skipped(_self):
            raise unittest.SkipTest('missing prerequisite')
        self.injected(skipped)
        with self.assertRaisesRegex(ValueError, 'incomplete or failed'):
            check.run()

    def test_expected_failure_is_not_qualification(self):
        @unittest.expectedFailure
        def failed(self):
            self.fail('known missing recovery path')
        self.injected(failed)
        with self.assertRaisesRegex(ValueError, 'incomplete or failed'):
            check.run()

    def test_unmocked_external_process_is_refused(self):
        def external(_self):
            subprocess.run(['fastboot', 'devices'], check=True)
        self.injected(external)
        with self.assertRaisesRegex(ValueError, 'incomplete or failed'):
            check.run()

    def test_assertion_failure_cannot_be_reported_as_passed(self):
        def failed(self):
            self.fail('simulated recovery did not restore the original')
        self.injected(failed)
        with self.assertRaisesRegex(ValueError, 'incomplete or failed'):
            check.run()


if __name__ == '__main__':
    unittest.main()
