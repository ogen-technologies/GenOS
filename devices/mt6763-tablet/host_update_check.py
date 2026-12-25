"""Exercise durable update/rollback state under synthetic transport failures."""
from contextlib import redirect_stdout
import importlib.util
import io
from pathlib import Path
import unittest
from unittest.mock import patch

TEST_FILE = Path(__file__).resolve().parent / 'port/tests/test_native_update.py'
CASES = (
    'test_boot_only_update_keeps_owned_volume_and_durable_rollback_before_any_flash',
    'test_update_from_restored_fastboot_still_requires_exact_rollback_and_permanent_admission',
    'test_interrupted_update_preserves_exact_rollback_and_never_retries_candidate',
    'test_interrupted_rollback_remains_resumable_with_only_the_reserved_image',
    'test_changed_rollback_is_refused_before_transport',
)


def run():
    spec = importlib.util.spec_from_file_location('ogen_t40_update_cases', TEST_FILE)
    module = importlib.util.module_from_spec(spec)
    with patch('subprocess.Popen', side_effect=AssertionError('Offline update check cannot start a process')):
        spec.loader.exec_module(module)
        result = unittest.TestResult()
        with redirect_stdout(io.StringIO()):
            unittest.TestSuite(module.NativeUpdate(name) for name in CASES).run(result)
    if (result.testsRun != len(CASES) or not result.wasSuccessful()
            or result.skipped or result.expectedFailures or result.unexpectedSuccesses):
        failures = [case._testMethodName for case, _ in result.errors + result.failures]
        raise ValueError('Host update recovery replay failed: ' + ', '.join(failures))
    return {'schema': 1, 'cases': list(CASES), 'executed': result.testsRun,
            'storage': 'synthetic-temporary-journals', 'transport': 'synthetic-usb',
            'device_mutations': False, 'external_processes_allowed': False,
            'physical_restore_readback_verified': False, 'native_hardware_tested': False}
