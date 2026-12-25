import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from argparse import Namespace
from unittest.mock import patch,Mock
from contextlib import contextmanager, ExitStack
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import native_install as install
import native_update as update
import owned_probe
import installation_check

class NativeUpdate(unittest.TestCase):
    @contextmanager
    def update_fixture(self):
        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            root=Path(directory)
            stack.enter_context(patch.object(install.port,'ROOT',root))
            stack.enter_context(patch.object(install.core_preview,'contract',
                return_value=Namespace(stock_boot_sha256='ab'*32,boot_partition_bytes=4096)))
            old=root/'old.img';old.write_bytes(b'previous owned OGEN')
            previous={'image':str(old),'sha256':hashlib.sha256(old.read_bytes()).hexdigest()}
            unit=hashlib.sha256(b'selected').hexdigest()
            meta={'sha256':previous['sha256'],'ownership':{'id':'same'},
                  'ownership_descriptor_sha256':'34'*32,'installation_mode':'standalone',
                  'system_volume_owned':True,'input_calibration_unit_sha256':unit}
            old.with_suffix('.json').write_text(json.dumps(meta))
            j=install.InstallJournal('selected',{'standalone':previous,
                'snapshot':str(root),'bootloader':str(root/'lk')})
            install.reservation('selected',j)
            j.event('installation_observed',current_ogen_boot=previous,
                    data_conversion_may_have_started=True,boot_write_pending=False)
            stack.enter_context(patch.object(install.installation_check,'require',
                return_value={**meta,'sha256':'cd'*32}))
            stack.enter_context(patch.object(install.lab_safety,'require',return_value={}))
            stack.enter_context(patch.object(install,'require_geometry',return_value={}))
            transport=stack.enter_context(patch.object(install,'transport')).return_value
            transport.present.return_value=True
            transport.run.return_value=Namespace(stdout='OKAY',stderr='',returncode=0)
            flash=stack.enter_context(patch.object(install,'write_boot',return_value='OKAY'))
            departure=stack.enter_context(patch.object(install,'await_native_departure'))
            yield root,j,previous,transport,flash,departure

    def test_interrupted_update_preserves_exact_rollback_and_never_retries_candidate(self):
        for phase in ('write','reboot','departure'):
            with self.subTest(phase=phase),self.update_fixture() as (root,j,old,t,flash,departure):
                fault=flash if phase=='write' else t.run if phase=='reboot' else departure
                fault.side_effect=KeyboardInterrupt('host interrupted')
                with self.assertRaises(KeyboardInterrupt):
                    update.update('selected',j.path,root/'new.img',root/'checks')
                state=install.InstallJournal.open(j.path,'selected').data
                self.assertEqual(state['previous_ogen_boot'],old)
                self.assertEqual(state['pending_ogen_update']['sha256'],'cd'*32)
                self.assertEqual(state['phase'],'update_needs_resume')
                self.assertEqual(state['boot_write_pending'],phase=='write')
                self.assertTrue(state['do_not_boot_legacy'])
                self.assertEqual(flash.call_count,1)
                with self.assertRaises(ValueError):
                    update.update('selected',j.path,root/'new.img',root/'checks')
                self.assertEqual(flash.call_count,1)
                fault.side_effect=None
                update.restore_previous('selected',j.path)
                self.assertEqual(flash.call_args.args[2:],(Path(old['image']),old['sha256']))
                state=install.InstallJournal.open(j.path,'selected').data
                self.assertEqual(state['current_ogen_boot'],old)
                self.assertFalse(state['boot_write_pending'])
                self.assertEqual(state['phase'],'awaiting_update_ui_observation')

    def test_interrupted_rollback_remains_resumable_with_only_the_reserved_image(self):
        with self.update_fixture() as (root,j,old,t,flash,departure):
            j.event('update_needs_resume',previous_ogen_boot=old,boot_write_pending=True)
            flash.side_effect=KeyboardInterrupt('restore acknowledgement lost')
            with self.assertRaises(KeyboardInterrupt):update.restore_previous('selected',j.path)
            state=install.InstallJournal.open(j.path,'selected').data
            self.assertEqual(state['phase'],'ogen_rollback_write_pending')
            self.assertTrue(state['boot_write_pending'])
            self.assertEqual(state['previous_ogen_boot'],old)
            flash.side_effect=None
            with patch.object(install.lab_safety,'require',side_effect=AssertionError('restoration must remain available')):
                update.restore_previous('selected',j.path)
            self.assertTrue(all(call.args[2:]==(Path(old['image']),old['sha256']) for call in flash.call_args_list))

    def test_changed_rollback_is_refused_before_transport(self):
        with self.update_fixture() as (root,j,old,t,flash,departure):
            j.event('update_needs_resume',previous_ogen_boot=old,boot_write_pending=True)
            Path(old['image']).write_bytes(b'foreign image')
            with patch.object(install,'transport') as transport:
                with self.assertRaises(ValueError):update.restore_previous('selected',j.path)
                transport.assert_not_called()
            flash.assert_not_called()

    def test_permanent_native_checks_include_the_watchdog_used_by_the_recovery_proof(self):
        checks = installation_check.expected({'installation_mode': 'standalone',
            'native_graphics_enabled': True, 'resident_charge_enabled': True})
        self.assertIn('original-watchdog-recovery-contract', checks)
        self.assertIn('original-rtc-recovery-guard', checks)
        self.assertNotIn('bounded-full-runtime-lifecycle', checks)
        self.assertNotIn('original-watchdog-recovery-contract',
            installation_check.expected({'installation_mode': 'standalone'}))

    def test_preparation_copies_existing_ownership_and_never_opens_a_usb_transport(self):
        with tempfile.TemporaryDirectory()as temporary:
            root=Path(temporary);old=root/'old';old.mkdir()
            (old/'owned-prefix.img').write_bytes(b'factory prefix')
            (old/'ownership.bin').write_bytes(bytes(128))
            image=old/'ogen.img';image.write_bytes(b'old')
            previous={'image':str(image),'sha256':'ab'*32}
            metadata={'ownership':{'id':'same'},'ownership_descriptor_sha256':'descriptor'}
            image.with_suffix('.json').write_text(json.dumps(metadata))
            j=Namespace(path=root/'session.json',data={'unit_selector_sha256':'unit',
                'plan':{'snapshot':str(root/'snapshot'),'bootloader':str(root/'lk')}})
            factory={'geometry':metadata['ownership'],'descriptor_sha256':'descriptor',
                     'descriptor_path':old/'ownership.bin'}
            def build(_snapshot,path,prefix,_calibration,*,enrollment,native_graphics,release_qualification):
                self.assertFalse(enrollment);self.assertTrue(native_graphics)
                self.assertTrue(release_qualification)
                self.assertEqual(prefix.read_bytes(),b'factory prefix')
                path.write_bytes(b'new native image')
            with patch.object(install.port,'ROOT',root),\
                    patch.object(owned_probe,'current',return_value=(j,previous)),\
                    patch.object(install.installation_image,'validate_prefix',return_value=factory),\
                    patch.object(install.installation_image,'prepare',side_effect=build),\
                    patch.object(install.installation_check,'run'),\
                    patch.object(install.installation_check,'require_receipt')as receipt,\
                    patch.object(install.installation_image,'validate',return_value=(None,None,
                        {**metadata,'input_calibration_unit_sha256':'unit','sha256':'cd'*32,'native_graphics_enabled':True})),\
                    patch.object(install,'transport')as transport:
                plan=update.prepare('selected',root/'session.json',root/'calibration',
                    root/'state/devices/mt6763-tablet/updates/native',graphics='native')
                result=json.loads(plan.read_text())
                self.assertEqual(result['previous'],previous)
                self.assertEqual(result['graphics_backend'],'mali-g71')
                self.assertFalse(result['installation_admitted'])
                self.assertFalse(result['data_reset_allowed'])
                self.assertEqual(result['required_admission'],'permanent')
                transport.assert_not_called()
                receipt.assert_called_once()
                with patch.object(install.installation_check,'require_receipt',side_effect=ValueError('stale check receipt')):
                    with self.assertRaisesRegex(ValueError,'stale check receipt'):
                        update.checked_plan('selected',j.path,plan.parent,graphics='native')
                with self.assertRaises(ValueError):update.prepare('selected',j.path,root/'calibration',graphics='auto')
                with self.assertRaises(ValueError):update.prepare('selected',j.path,root/'calibration',root/'foreign')

    def test_boot_only_update_keeps_owned_volume_and_durable_rollback_before_any_flash(self):
        with tempfile.TemporaryDirectory()as d,patch.object(install.port,'ROOT',Path(d)),patch.object(install.core_preview,'contract',return_value=Namespace(stock_boot_sha256='ab'*32,boot_partition_bytes=4096)):
            old=Path(d)/'old.img';old.write_bytes(b'old ogen');digest=hashlib.sha256(old.read_bytes()).hexdigest()
            unit=hashlib.sha256(b'selected').hexdigest()
            meta={'sha256':digest,'ownership':{'id':'same'},'ownership_descriptor_sha256':'same','installation_mode':'standalone','system_volume_owned':True,'input_calibration_unit_sha256':unit}
            old.with_suffix('.json').write_text(json.dumps(meta))
            j=install.InstallJournal('selected',{'standalone':{'image':str(old),'sha256':digest},'snapshot':str(Path(d)),'bootloader':str(Path(d)/'lk')})
            install.reservation('selected',j);j.event('awaiting_permanent_ui_observation',data_conversion_may_have_started=True)
            candidate=dict(meta,sha256='cd'*32)
            with patch.object(install.installation_check,'require',return_value=candidate),patch.object(install,'transport')as transport:
                with self.assertRaises(ValueError):update.candidate('selected',j.path,Path(d)/'new.img',Path(d)/'checks')
                transport.assert_not_called()
                candidate['ownership']={'id':'foreign'}
                with self.assertRaises(ValueError):update.candidate('selected',j.path,Path(d)/'new.img',Path(d)/'checks',observed_running=True)
                transport.assert_not_called();candidate['ownership']={'id':'same'}
                t=transport.return_value;t.present.return_value=True;t.run.return_value=Namespace(stdout='OKAY',stderr='',returncode=0)
                def flash(_t,_profile,image,sha):
                    state=install.InstallJournal.open(j.path,'selected').data
                    self.assertTrue(state['boot_write_pending']);self.assertEqual(state['previous_ogen_boot']['sha256'],digest)
                    self.assertEqual(image,Path(d)/'new.img');self.assertEqual(sha,'cd'*32);return 'OKAY'
                with patch.object(install.lab_safety,'require',return_value={'fixture':'admitted'}),patch.object(install,'require_geometry',return_value={}),patch.object(install,'write_boot',side_effect=flash),patch.object(install,'await_native_departure'):
                    update.update('selected',j.path,Path(d)/'new.img',Path(d)/'checks',observed_running=True)
                self.assertEqual(install.InstallJournal.open(j.path,'selected').data['phase'],'awaiting_update_ui_observation')
                t.run.assert_called_once_with(['reboot'],timeout=15)
                install.confirm('selected',j.path)
                observed=install.InstallJournal.open(j.path,'selected').data
                self.assertTrue(observed['installation_complete']);self.assertTrue(observed['ogen_updates'][-1]['ui_observed'])
    def test_unknown_or_unowned_installation_never_opens_a_transport(self):
        with tempfile.TemporaryDirectory()as d,patch.object(install.port,'ROOT',Path(d)),patch.object(install.core_preview,'contract',return_value=Namespace(stock_boot_sha256='ab'*32)),patch.object(install,'transport')as t:
            j=install.InstallJournal('selected',{});install.reservation('selected',j)
            with self.assertRaises(ValueError):update.update('selected',j.path,Path(d)/'x',Path(d)/'checks')
            with self.assertRaises(ValueError):update.restore_previous('selected',j.path)
            t.assert_not_called()

    def test_update_from_restored_fastboot_still_requires_exact_rollback_and_permanent_admission(self):
        with tempfile.TemporaryDirectory() as d,patch.object(install.port,'ROOT',Path(d)),\
                patch.object(install.core_preview,'contract',return_value=Namespace(stock_boot_sha256='ab'*32,boot_partition_bytes=4096)),\
                patch.object(install,'transport') as transport:
            old=Path(d)/'old.img';old.write_bytes(b'known OGEN')
            sha=hashlib.sha256(old.read_bytes()).hexdigest();unit=hashlib.sha256(b'selected').hexdigest()
            meta={'sha256':sha,'ownership':{'id':'same'},'ownership_descriptor_sha256':'same',
                  'installation_mode':'standalone','system_volume_owned':True,'persistent_installation':True,
                  'return_to_fastboot':False,'input_calibration_unit_sha256':unit}
            old.with_suffix('.json').write_text(json.dumps(meta))
            entry={'image':str(old),'sha256':sha}
            j=install.InstallJournal('selected',{'standalone':entry,'snapshot':d,'bootloader':str(Path(d)/'lk')})
            install.reservation('selected',j)
            probe={'attempt_id':'12'*16,'diagnostic_session':'34'*16,'rollback':entry}
            j.event(owned_probe.HELD,data_conversion_may_have_started=True,boot_write_pending=False,
                    current_ogen_boot=entry,owned_probe=probe,owned_probe_history=[])
            with patch.object(install.installation_check,'require',return_value={**meta,'sha256':'cd'*32}):
                with self.assertRaises(ValueError):update.candidate('selected',j.path,Path(d)/'new.img',Path(d)/'checks')
                j.event(owned_probe.HELD,owned_probe_history=[{**probe,'bootloader_restore_acknowledged':True}])
                _,_,previous=update.candidate('selected',j.path,Path(d)/'new.img',Path(d)/'checks')
                self.assertEqual(previous,entry)
                with patch.object(install.lab_safety,'require',side_effect=ValueError('permanent qualification missing')) as gate:
                    with self.assertRaisesRegex(ValueError,'permanent qualification'):
                        update.update('selected',j.path,Path(d)/'new.img',Path(d)/'checks')
                    self.assertEqual(gate.call_args.args[2],'permanent')
                j.event(owned_probe.HELD,usb_boot_policy={'pending':True})
                with self.assertRaises(ValueError):update.candidate('selected',j.path,Path(d)/'new.img',Path(d)/'checks')
                transport.assert_not_called()
