from argparse import Namespace
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import storage_volume_trial as trial

class VolumeLifecycle(unittest.TestCase):
    def test_volume_image_cannot_be_declared_read_only_by_its_metadata(self):
        core_preview.require_volume_mode(b'OGEN_NATIVE_VOLUME_ENABLED_V1',True)
        for raw,declared in ((b'OGEN_NATIVE_VOLUME_ENABLED_V1',False),(b'',True),(b'OGEN_NATIVE_VOLUME_ENABLED_V1'*2,True)):
            with self.assertRaises(ValueError):core_preview.require_volume_mode(raw,declared)
    def test_factory_scope_is_consumed_before_boot_and_never_retried_after_interruption(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);reference=root/'reference';reference.write_text('{}')
            ready={'phase':'prepared','image':str(root/'image.img'),'fixture':str(root/'fixture'),'reference':str(reference)}
            path=root/'ready.json';path.write_text(json.dumps(ready))
            def boot(*args,**kwargs):
                self.assertEqual(json.loads(path.read_text())['phase'],'running')
                self.assertIn('volume_fixture',kwargs);raise RuntimeError('interrupted')
            with patch.object(trial.lab,'host_tools'),patch.object(trial,'find_ready',return_value=(path,ready)),\
                patch('retained_trial.run',side_effect=boot) as native:
                with self.assertRaisesRegex(RuntimeError,'interrupted'):trial.run(Namespace(snapshot=root,serial='selected',return_timeout=900))
                native.assert_called_once()
            self.assertEqual(json.loads(path.read_text())['phase'],'needs-restoration-or-fixture-cleanup')

if __name__=='__main__':unittest.main()
