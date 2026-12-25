"""Failure-log collection binds one launched attempt and grants no restoration."""
from contextlib import ExitStack
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock,patch
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import reference_probe as probe
import owned_probe

class RetainedSelection(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name);self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.stack.enter_context(patch.object(probe.port,'ROOT',self.root))
        self.image=self.root/'state/devices/mt6763-tablet/updates/frozen/qualification.img'
        self.image.parent.mkdir(parents=True);self.image.write_bytes(b'frozen trial')
        self.trial={'probe':'system-soak','bootloader_launch_acknowledged':True,
                    'attempt_id':'12'*16,'diagnostic_session':'34'*16,'image':str(self.image),
                    'sha256':hashlib.sha256(self.image.read_bytes()).hexdigest()}
        self.journal=Mock(data={'phase':'awaiting_owned_probe_return',
                               'boot_write_pending':False,'owned_probe':self.trial})
        self.rollback={'image':'reserved.img','sha256':'56'*32}
        self.current=self.stack.enter_context(patch.object(owned_probe,'current',return_value=(self.journal,self.rollback)))
    def selected(self):return probe.selected_reference('unit','journal','retained-ogen')
    def test_current_attempt_is_selected_without_changing_its_reserved_rollback(self):
        j,rollback,selected,binding=self.selected()
        self.assertIs(j,self.journal);self.assertIs(rollback,self.rollback)
        self.assertEqual(selected['sha256'],self.trial['sha256'])
        self.assertEqual(binding,{'retained_session':'34'*16,'retained_attempt':'12'*16,
                                  'retained_image_sha256':self.trial['sha256']})
        self.current.assert_called_once_with('unit','journal',preparation=True)
        self.assertEqual(j.data['phase'],'awaiting_owned_probe_return')
    def test_foreign_incomplete_or_unlaunched_attempt_cannot_receive_this_collector(self):
        for key,value in (('probe','gpu-dma'),('bootloader_launch_acknowledged',False),
                          ('attempt_id','foreign'),('diagnostic_session','')):
            with self.subTest(key=key),patch.dict(self.trial,{key:value}),self.assertRaisesRegex(ValueError,'exact launched'):
                self.selected()
        for key,value in (('phase',owned_probe.HELD),('boot_write_pending',True)):
            with self.subTest(key=key),patch.dict(self.journal.data,{key:value}),self.assertRaisesRegex(ValueError,'exact launched'):
                self.selected()
        self.image.write_bytes(b'changed candidate')
        with self.assertRaisesRegex(ValueError,'image changed'):self.selected()

if __name__=='__main__':unittest.main()
