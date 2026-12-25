import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

from device_support import storage_model_check as model


class StorageModelCheck(unittest.TestCase):
    def output(self):
        return ('\n'.join(f'test {name} ... ok' for name in model.CASES)
                + '\ntest result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n').encode()

    def test_only_the_fixed_ram_disk_suite_runs_without_hardware_claims(self):
        with patch.object(model.subprocess,'run',return_value=subprocess.CompletedProcess([],0,self.output())) as run:
            result=model.run(Path('/project'))
        self.assertEqual(run.call_args.args[0],
            ['cargo','test','--offline','--locked','-p','gen-storage','--test','power_loss'])
        self.assertEqual(run.call_args.kwargs,{'cwd':Path('/project'),'capture_output':True,'check':True,'timeout':120})
        self.assertEqual(result['executed'],4)
        self.assertFalse(result['device_mutations'])
        self.assertFalse(result['physical_power_loss_tested'])

    def test_truncated_filtered_skipped_or_failed_output_does_not_prove_storage(self):
        valid=self.output()
        for output in (b'',valid.split(b'\n',1)[1],valid.replace(b'0 ignored',b'1 ignored'),
                       valid.replace(b'0 filtered out',b'1 filtered out'),
                       valid.replace(b' ... ok',b' ... FAILED',1),
                       valid+b'test unexpected ... ok\n'):
            with self.subTest(output=output),patch.object(model.subprocess,'run',
                    return_value=subprocess.CompletedProcess([],0,output)):
                with self.assertRaises(ValueError):model.run(Path('/project'))

    def test_process_failure_or_timeout_is_preserved(self):
        for failure in (subprocess.CalledProcessError(1,['cargo']),subprocess.TimeoutExpired(['cargo'],120)):
            with self.subTest(failure=failure),patch.object(model.subprocess,'run',side_effect=failure):
                with self.assertRaises(type(failure)):model.run(Path('/project'))
