"""The factory volume never inherits the smaller diagnostic's authority."""
import hashlib
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
import zlib
from device_support import lab_fixture,lab_volume,lab_checks
from test_device_lab_fixture import packet

TOKEN='42'*16
def manifest():
    return {'reference':{'sectors':61071360,'table_crc32':[0xce949110,0xce949110]},
            'partition':{'first':15630336,'sectors':884736,'guid':'a5'*16,'index':33},
            'file_lba':15908864,'rca':1,'token':TOKEN,'preimage_sha3_256':'ab'*32}

class FactoryVolume(unittest.TestCase):
    def test_volume_mapping_has_a_separate_version_and_fixed_size(self):
        p=packet();p[:8]=b'OVLFIX01'
        for at in (8,88):struct.pack_into('<Q',p,at,lab_volume.FILE_BYTES)
        struct.pack_into('<I',p,100,lab_volume.FILE_BYTES//512+8)
        self.assertEqual(lab_fixture.decode(p,TOKEN,volume=True)['bytes'],lab_volume.FILE_BYTES)
        with self.assertRaises(ValueError):lab_fixture.decode(p,TOKEN)
        with self.assertRaises(ValueError):lab_fixture.decode(packet(),TOKEN,volume=True)
    def test_plan_cannot_expand_or_remove_either_guard_even_with_a_new_crc(self):
        p=lab_volume.encode(manifest());scope=lab_volume.decode_plan(p)
        self.assertEqual((scope['first'],scope['last'],scope['max_writes']),(15908872,15910919,512))
        for at,fmt,value in ((8,'Q',2**32),(16,'Q',2**64-1),(32,'Q',16515064),
                             (40,'I',4096),(44,'I',0),(48,'I',65536),(56,'I',513),(60,'I',129)):
            bad=bytearray(p);struct.pack_into('<'+fmt,bad,at,value);struct.pack_into('<I',bad,128,zlib.crc32(bad[:128]))
            with self.assertRaises(ValueError):lab_volume.decode_plan(bad)
    def test_guard_failure_prevents_crypto_verifier_and_file_output(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);image=root/'initial';image.write_bytes(bytes(lab_volume.VOLUME_BYTES))
            raw=bytearray(lab_volume.image_bytes(image,TOKEN));raw[-1]^=1
            with patch.object(lab_volume,'tool') as verify:
                with self.assertRaisesRegex(ValueError,'guard'):lab_volume.verify_readback('unused',raw,TOKEN,root/'reset')
                verify.assert_not_called();self.assertFalse((root/'reset').exists())
    def test_reset_capture_is_idempotent_but_cannot_overwrite_a_different_image(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);image=root/'initial';image.write_bytes(bytes(lab_volume.VOLUME_BYTES))
            raw=lab_volume.image_bytes(image,TOKEN);out=root/'reset'
            proof={'encrypted_store_verified':True,'crypto_release':'7.0.0','aad_binding_verified':True}
            with patch.object(lab_volume,'tool',return_value=proof):
                for _ in range(2):self.assertTrue(lab_volume.verify_readback('unused',raw,TOKEN,out)['guard_bytes_verified'])
                out.write_bytes(b'other')
                with self.assertRaises(ValueError):lab_volume.verify_readback('unused',raw,TOKEN,out)
    def test_volume_flag_requires_the_extra_write_check(self):
        from argparse import Namespace
        from device_support.lab_adapters import ADAPTERS
        import json
        with tempfile.TemporaryDirectory() as folder:
            image=Path(folder)/'image.img';image.with_suffix('.json').write_text(json.dumps({'storage_volume_probe':True}))
            adapter=ADAPTERS['mt6763-tablet']
            self.assertEqual(lab_checks.checks_for(Namespace(image=image),adapter),adapter.offline_checks|adapter.write_offline_checks)

    def test_fastboot_return_requires_its_own_rtc_contract_and_actual_observation(self):
        from argparse import Namespace
        from device_support.lab_adapters import ADAPTERS
        from device_support import lab_probe
        import json
        with tempfile.TemporaryDirectory() as folder:
            image=Path(folder)/'image.img';image.with_suffix('.json').write_text(json.dumps({'return_to_fastboot':True}))
            adapter=ADAPTERS['mt6763-tablet']
            self.assertEqual(lab_checks.checks_for(Namespace(image=image),adapter),adapter.offline_checks|adapter.return_offline_checks)
        value={'fresh_native_session':True,'restoration_verified':True,'observation':{
            'shared_core_main_loop':True,'preview_duration_completed':True,'fault_stage':None,
            'fastboot_return_prepared':True,'fastboot_return_observed':True}}
        self.assertTrue(lab_probe.verified_boot_return(value))
        value['observation']['fastboot_return_observed']=False
        self.assertFalse(lab_probe.verified_boot_return(value))

    def test_verified_measurements_survive_other_probes_without_crossing_units(self):
        import copy
        from device_support import lab_probe
        unit='aa'*32
        basic={'shared_core_main_loop':True,'preview_duration_completed':True,'fault_stage':None}
        old={'schema':1,'kind':'ogen-native-session-results','device':'mt6763-tablet','unit_selector_sha256':unit,
             'diagnostic_sha256':'11'*32,'fresh_native_session':True,'restoration_verified':True,'diagnostic_image_readback_verified':True,
             'observation':{**basic,'storage_card_info':{'complete':True,'configuration_restored':True,'payload_captured':True,
                 'payload_fields_match':True,'flash_writes':False,'block_reads':False,'native_block_available':False},
                 'storage_layout':{'complete':True,'reference_verified':True,'block_reads':True,'flash_writes':False,'native_block_available':False},
                 'storage_volume':{'complete':True,'scope_matches_fixture':True,'post_reset_verified':True,'fixture_removed':True,
                     'factory_block_available':True,'native_block_available':False,'system_volume_owned':False,'power_loss_tested':False,'crypto_suite':0x309}}}
        recent={**old,'diagnostic_sha256':'22'*32,'diagnostic_image_readback_verified':False,
                'observation':{**basic,'fastboot_return_prepared':True,'fastboot_return_observed':True}}
        other=copy.deepcopy(old);other['unit_selector_sha256']='bb'*32
        ledger=lab_probe.collect_verified([recent,other,old],'mt6763-tablet',unit)
        self.assertEqual(ledger['storage-volume']['image_sha256'],'11'*32)
        self.assertEqual(ledger['boot-return']['image_sha256'],'22'*32)
        self.assertNotIn('normal-boot',ledger)
        self.assertEqual(lab_probe.collect_verified([old],'mt6763-tablet','cc'*32),{})
        bad=copy.deepcopy(old);bad['diagnostic_sha256']=None
        self.assertEqual(lab_probe.collect_verified([bad],'mt6763-tablet',unit),{})
        from device_support import lab_workbench
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);path=root/'state/device-lab/session/native-results.json';path.parent.mkdir(parents=True)
            path.write_text(__import__('json').dumps(old))
            with patch.object(lab_workbench,'ROOT',root):
                self.assertIn('storage-volume',lab_workbench.verified_evidence('mt6763-tablet',unit))
                old['fresh_native_session']=False;path.write_text(__import__('json').dumps(old))
                self.assertEqual(lab_workbench.verified_evidence('mt6763-tablet',unit),{})

if __name__=='__main__':unittest.main()
