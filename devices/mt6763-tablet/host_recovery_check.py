"""Replay the owned-probe host transaction against synthetic storage/USB only.

These are the same failure scenarios as the regression suite. Image acceptance
binds this runner, the tests, the candidate and the preserved return. No claim
about electrical interruption, flash readback or physical recovery is made.
"""
from contextlib import redirect_stdout
import importlib.util
import io
from pathlib import Path
import unittest
from unittest.mock import patch

TEST_FILE = Path(__file__).resolve().parent / 'port/tests/test_owned_probe.py'
CASES = (
    'test_decoder_failure_keeps_capture_restores_then_replays_without_usb',
    'test_replay_refuses_pending_foreign_changed_or_reassigned_capture',
    'test_unattended_missing_receipt_restores_without_a_second_reboot',
    'test_unattended_uncertain_flash_restores_exact_ogen_and_policy',
    'test_failed_boot_restore_still_restores_the_independent_policy',
    'test_unattended_missing_return_preserves_recovery_intent_without_repeating_writes',
    'test_policy_only_recovery_never_reflashes_or_reboots_an_unchanged_ogen',
    'test_unattended_absent_device_does_not_change_any_device_state',
    'test_power_drop_after_policy_acquisition_only_restores_policy',
    'test_interrupted_write_is_recoverable_without_probe_sources_or_checks',
    'test_legacy_changed_image_or_unknown_unit_is_rejected_before_transport',
    'test_fastboot_hold_restores_boot_without_reboot_and_resume_never_reflashes',
)


def run():
    spec = importlib.util.spec_from_file_location('ogen_t40_recovery_cases', TEST_FILE)
    module = importlib.util.module_from_spec(spec)
    # An accidentally unmocked subprocess must fail instead of touching USB.
    with patch('subprocess.Popen', side_effect=AssertionError('Offline recovery check cannot start a process')):
        spec.loader.exec_module(module)
        suite = unittest.TestSuite(module.OwnedProbe(name) for name in CASES)
        result = unittest.TestResult()
        with redirect_stdout(io.StringIO()):
            suite.run(result)
    if (result.testsRun != len(CASES) or not result.wasSuccessful()
            or result.skipped or result.expectedFailures or result.unexpectedSuccesses):
        failed = [case._testMethodName for case, _ in result.errors + result.failures]
        raise ValueError('Host recovery replay incomplete or failed: ' + ', '.join(failed))
    return {'schema': 1, 'cases': list(CASES), 'executed': result.testsRun,
            'storage': 'synthetic-temporary-journals', 'transport': 'synthetic-usb',
            'external_processes_allowed': False, 'device_mutations': False,
            'physical_restore_readback_verified': False, 'native_hardware_tested': False}
