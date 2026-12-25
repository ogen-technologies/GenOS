import argparse
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

from device_support import lab_maintenance
from device_support.catalog import ROOT


class MaintenanceDispatch(unittest.TestCase):
    def test_operation_flag_does_not_shadow_the_top_level_command(self):
        parser = argparse.ArgumentParser()
        sub = parser.add_subparsers(dest='action', required=True)
        lab_maintenance.arguments(sub.add_parser('maintenance'))
        args = parser.parse_args(['maintenance', '--action', 'inspect', '--device', 'mt6763-tablet',
                                  '--serial', 'selected', '--journal', 'session.json'])
        self.assertEqual(args.action, 'maintenance')
        self.assertEqual(args.maintenance_action, 'inspect')
        command = lab_maintenance.command(args)
        self.assertEqual(command[2:], ['inspect', '--serial', 'selected', '--journal', 'session.json'])

    def test_public_entry_dispatches_only_to_registered_maintenance(self):
        namespace = runpy.run_path(str(ROOT / 'tools/device-lab/main.py'), run_name='device_lab_test_entry')
        with patch.object(sys, 'argv', ['device-lab', 'maintenance', '--action', 'finish',
                '--device', 'mt6763-tablet', '--serial', 'selected', '--journal', 'session.json']), \
                patch.object(lab_maintenance, 'run') as run:
            self.assertEqual(namespace['main'](), 0)
            self.assertEqual(run.call_args.args[0].maintenance_action, 'finish')

    def test_unknown_board_is_rejected_without_a_subprocess(self):
        args = argparse.Namespace(device='untrusted', serial='selected', journal=Path('session.json'),
                                  maintenance_action='reference-recovery')
        with patch.object(lab_maintenance.subprocess, 'run') as process:
            with self.assertRaisesRegex(ValueError, 'reviewed maintenance'):
                lab_maintenance.run(args)
            process.assert_not_called()

    def test_physical_observation_arguments_cannot_attach_to_other_actions(self):
        args=argparse.Namespace(device='mt6763-tablet',serial='selected',journal=Path('session.json'),
                                maintenance_action='watch-rescue',reference_observation=Path('result.json'),screen=None)
        self.assertEqual(lab_maintenance.command(args)[-2:],['--reference-observation','result.json'])
        args.maintenance_action='inspect'
        with self.assertRaises(ValueError):lab_maintenance.command(args)
        args.maintenance_action='confirm-rescue';args.reference_observation=None
        with self.assertRaises(ValueError):lab_maintenance.command(args)
        args.screen='uncertain'
        self.assertEqual(lab_maintenance.command(args)[-2:],['--screen','uncertain'])


if __name__ == '__main__':
    unittest.main()
