from argparse import Namespace
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock,patch
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import normal_boot_trial as boot
import retained_trial
from device_support.recovery_trial import Journal


class MemoryJournal:
    def __init__(self):self.data={}
    def event(self,phase,**fields):self.data.update(phase=phase,**fields)


class NormalBoot(unittest.TestCase):
    def test_only_exact_immutable_boot_bytes_can_reach_the_fixed_boot_writer(self):
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder)/'image';raw=b'R'*2048;path.write_bytes(raw);digest=hashlib.sha256(raw).hexdigest()
            transport=Mock();transport.getvar.return_value='0x100000';profile=Namespace(boot_partition_bytes=4096)
            def transfer(args,timeout):
                self.assertEqual(args[:2],['flash','boot']);self.assertEqual(timeout,60)
                staged=Path(args[2]);self.assertEqual(staged.read_bytes(),raw);self.assertEqual(staged.stat().st_mode&0o777,0o400)
                return subprocess.CompletedProcess([],0,"Writing 'boot' OKAY",'')
            transport.run.side_effect=transfer;boot.write_boot(transport,profile,path,digest);transport.run.assert_called_once()
            transport.run.reset_mock()
            with self.assertRaises(ValueError):boot.write_boot(transport,profile,path,'00'*32)
            transport.run.assert_not_called()

    def test_boot_rollback_is_not_complete_until_both_original_hashes_pass(self):
        p=Namespace(stock_boot_sha256='11'*32,stock_recovery_sha256='22'*32)
        for valid in (False,True):
            journal=MemoryJournal();transport=Mock()
            hashes=[p.stock_boot_sha256,p.stock_recovery_sha256 if valid else 'bad']
            with patch.object(boot,'wait_transport',side_effect=[None,Mock()]),patch.object(boot,'require_recovery_board') as identity,\
                 patch.object(boot,'write_boot',return_value='OKAY') as write,patch.object(boot,'reboot_original'),\
                 patch.object(boot,'root_normal',side_effect=lambda _d,_s,a:a),patch.object(boot,'remote_hash',side_effect=hashes):
                if valid:boot.restore(Mock(),p,Path('/exact-original'),'selected',transport,journal)
                else:
                    with self.assertRaisesRegex(RuntimeError,'readback'):boot.restore(Mock(),p,Path('/exact-original'),'selected',transport,journal)
                identity.assert_called_once_with(transport,p)
                write.assert_called_once_with(transport,p,Path('/exact-original'),p.stock_boot_sha256)
            self.assertEqual(journal.data['restore_pending'],not valid)

    def test_boot_journals_cannot_be_consumed_by_the_recovery_restorer_or_another_unit(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);path=root/'state/devices/mt6763-tablet/trials/one/session.json';path.parent.mkdir(parents=True)
            value={'schema':1,'device':'mt6763-tablet','kind':boot.KIND,'original_sha256':'11'*32,
                   'unit_selector_sha256':hashlib.sha256(b'selected').hexdigest(),'artifact_kind':core_preview.KIND,
                   'boot_path':'boot','image_sha256':'22'*32,'diagnostic_session':'33'*16}
            path.write_text(json.dumps(value));profile=Namespace(stock_boot_sha256='11'*32)
            with patch.object(boot.port,'ROOT',root),patch.object(boot.core_preview,'contract',return_value=profile):
                boot.BootJournal.open(path,'mt6763-tablet','selected')
                with self.assertRaises(ValueError):boot.BootJournal.open(path,'mt6763-tablet','other-unit')
                value['boot_path']='recovery';path.write_text(json.dumps(value))
                with self.assertRaises(ValueError):boot.BootJournal.open(path,'mt6763-tablet','selected')
            with patch('device_support.recovery_trial.ROOT',root):
                with self.assertRaises(ValueError):Journal.open(path,'mt6763-tablet','selected')

    def test_recovery_entry_rejects_a_normal_container_before_any_usb_operation(self):
        with patch.object(retained_trial,'require_no_pending_restore'),patch.object(retained_trial.port,'require_isolated_profile'),\
             patch.object(core_preview,'validate',return_value=(Mock(),Path('/image'),{'boot_path':'boot'})),\
             patch.object(retained_trial,'connect') as usb:
            with self.assertRaisesRegex(ValueError,'Recovery trial'):retained_trial.run.__wrapped__(Path('/image'),Path('/snapshot'),'selected',core_preview=True)
            usb.assert_not_called()

    def test_normal_arming_marker_cannot_be_hidden_in_recovery_metadata(self):
        marker=b'OGEN_NATIVE_FASTBOOT_EARLY_ARM_V1';core_preview.require_normal_mode(marker,True)
        for raw,declared in ((marker,False),(b'',True),(marker*2,True)):
            with self.assertRaises(ValueError):core_preview.require_normal_mode(raw,declared)

if __name__=='__main__':unittest.main()
