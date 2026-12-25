import argparse
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

from device_support import lab_reference
from device_support.catalog import ROOT


class ReferenceDispatch(unittest.TestCase):
    def args(self,**kwargs):
        return argparse.Namespace(**({'device':'mt6763-tablet','serial':'selected','journal':Path('session.json'),
            'step':'prepare','output':Path('result'),'plan':None}|kwargs))

    def test_only_registered_collector_with_separate_prepare_and_run_inputs(self):
        command=lab_reference.command(self.args())
        self.assertEqual(command[2:],['prepare','--serial','selected','--journal','session.json','--output','result'])
        for changed in ({'device':'unknown'},{'step':'flash'},{'output':None},
                        {'plan':Path('unexpected')},{'step':'run','plan':Path('prepared')},
                        {'observation':Path('raw.txt')},{'step':'results','output':None,'plan':Path('prepared')}):
            with self.subTest(changed=changed),patch.object(lab_reference.subprocess,'run') as process:
                with self.assertRaises(ValueError): lab_reference.run(self.args(**changed))
                process.assert_not_called()

    def test_replay_dispatch_has_no_usb_operation_or_image_argument(self):
        command=lab_reference.command(self.args(step='results',output=None,plan=Path('prepared'),
                                                observation=Path('raw.txt')))
        self.assertTrue(command[1].endswith('reference_result.py'))
        self.assertEqual(command[2:],['--serial','selected','--journal','session.json',
                                      '--plan','prepared','--observation','raw.txt'])

    def test_optional_profiles_are_registered_and_cannot_change_at_execution(self):
        command=lab_reference.command(self.args(profile='charger-readback'))
        self.assertEqual(command[-2:],['--profile','charger-readback'])
        for args in (self.args(profile='arbitrary-register-write'),
                     self.args(step='run',output=None,plan=Path('prepared'),profile='charger-readback'),
                     self.args(step='results',output=None,plan=Path('prepared'),
                               observation=Path('raw'),profile='charger-readback')):
            with self.assertRaises(ValueError):lab_reference.command(args)

    def test_public_dispatch_preserves_the_command_and_selected_step(self):
        namespace=runpy.run_path(str(ROOT/'tools/device-lab/main.py'),run_name='reference_entry_test')
        with patch.object(sys,'argv',['device-lab','reference-probe','--device','mt6763-tablet',
                '--serial','selected','--journal','session.json','--step','run','--plan','prepared.json']), \
                patch.object(lab_reference,'run') as run:
            self.assertEqual(namespace['main'](),0)
            self.assertEqual(run.call_args.args[0].step,'run')
            self.assertEqual(run.call_args.args[0].action,'reference-probe')


if __name__=='__main__': unittest.main()
