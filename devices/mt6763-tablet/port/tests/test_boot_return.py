from argparse import Namespace
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import boot_return_trial
import core_preview
import retained_trial

class BootReturn(unittest.TestCase):
    def test_an_initial_bootloader_endpoint_cannot_count_as_a_native_return(self):
        clock=[0.0]
        def sleep(seconds):clock[0]+=seconds
        with patch.object(retained_trial.time,'monotonic',side_effect=lambda:clock[0]),\
             patch.object(retained_trial.time,'sleep',side_effect=sleep):
            from unittest.mock import Mock
            transport=Mock();transport.present.side_effect=[True,True,False]
            retained_trial.await_native_departure(transport,45)
            self.assertGreaterEqual(clock[0],45)
            transport=Mock();transport.present.return_value=True
            with self.assertRaisesRegex(RuntimeError,'did not depart'):retained_trial.await_native_departure(transport,45)
    def test_return_marker_cannot_be_downgraded_to_a_read_only_preview(self):
        marker=b'OGEN_NATIVE_FASTBOOT_RETURN_ENABLED_V1'
        core_preview.require_return_mode(marker,True)
        for raw,declared in ((marker,False),(b'',True),(marker*2,True)):
            with self.assertRaises(ValueError):core_preview.require_return_mode(raw,declared)
    def test_interrupted_return_trial_is_consumed_and_never_rebooted_automatically(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);path=root/'ready.json';ready={'phase':'prepared','image':str(root/'image')}
            path.write_text(json.dumps(ready))
            def boot(*args,**kwargs):
                self.assertEqual(json.loads(path.read_text())['phase'],'running');raise RuntimeError('interrupted')
            with patch.object(boot_return_trial.lab,'host_tools'),\
                 patch.object(boot_return_trial,'find_ready',return_value=(path,ready)),\
                 patch.object(retained_trial,'run',side_effect=boot) as run:
                with self.assertRaisesRegex(RuntimeError,'interrupted'):boot_return_trial.run(Namespace(snapshot=root,serial='selected',return_timeout=900))
                run.assert_called_once()
            self.assertEqual(json.loads(path.read_text())['phase'],'needs-restoration')

if __name__=='__main__':unittest.main()
