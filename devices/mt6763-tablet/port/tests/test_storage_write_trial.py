from argparse import Namespace
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import lab_calibrate
import storage_write_trial


class WriteExperimentLifecycle(unittest.TestCase):
    def test_preparation_only_can_never_fall_through_to_a_different_native_probe(self):
        for kind in (None,'storage-info','storage-layout'):
            with patch.object(lab_calibrate.core_preview,'prepare') as build:
                with self.assertRaises(ValueError):lab_calibrate.run(Namespace(probe=kind,prepare_only=True))
                build.assert_not_called()

    def test_prepared_scope_is_consumed_before_boot_and_never_automatically_retried(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);reference=root/'reference.json';reference.write_text('{}')
            path=root/'storage-write-ready.json'
            ready={'phase':'prepared','image':str(root/'image.img'),'fixture':str(root/'fixture.json'),'reference':str(reference)}
            path.write_text(json.dumps(ready))
            args=Namespace(serial='selected-unit',snapshot=root,return_timeout=900)
            def boot(*_a,**_kw):
                self.assertEqual(json.loads(path.read_text())['phase'],'running')
                raise RuntimeError('simulated hardware interruption')
            with patch.object(storage_write_trial.lab,'host_tools'), \
                 patch.object(storage_write_trial,'find_ready',return_value=(path,ready)), \
                 patch.object(storage_write_trial,'prepare') as prepare, \
                 patch('retained_trial.run',side_effect=boot) as trial:
                with self.assertRaisesRegex(RuntimeError,'hardware interruption'):storage_write_trial.run(args)
                trial.assert_called_once();prepare.assert_not_called()
            self.assertEqual(json.loads(path.read_text())['phase'],'needs-restoration-or-fixture-cleanup')


if __name__=='__main__':unittest.main()
