import hashlib
import json
import struct
from pathlib import Path
import sys
import tempfile
import unittest
import zlib
from argparse import Namespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import native_install as install
import owned_probe as probe
from device_support import lab_owned_probe
from device_support.fastboot import FastbootError


class OwnedProbe(unittest.TestCase):
    def setUp(self):
        # Exercise post-admission transaction failures with synthetic hardware.
        # The real mandatory gate is covered independently by admission tests.
        gate=patch.object(install.lab_safety,'require',return_value={'fixture':'admitted'})
        gate.start();self.addCleanup(gate.stop)
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for target, name, value in [(install.port, 'ROOT', self.root),
                (install.core_preview, 'contract', lambda: Namespace(stock_boot_sha256='ab'*32, boot_partition_bytes=4096))]:
            p = patch.object(target, name, value);p.start();self.addCleanup(p.stop)
        self.old = self.root / 'ogen.img';self.old.write_bytes(b'observed OGEN')
        digest = hashlib.sha256(self.old.read_bytes()).hexdigest()
        self.unit = hashlib.sha256(b'selected').hexdigest()
        self.meta = {'sha256': digest, 'installation_mode': 'standalone',
            'system_volume_owned': True, 'persistent_installation': True,
            'return_to_fastboot': False, 'input_calibration_unit_sha256': self.unit}
        self.old.with_suffix('.json').write_text(json.dumps(self.meta))
        self.entry = {'image': str(self.old), 'sha256': digest, 'checks': 'old immutable acceptance'}
        self.j = install.InstallJournal('selected', {'standalone': self.entry,
            'snapshot': str(self.root), 'bootloader': str(self.root/'lk')})
        install.reservation('selected', self.j)
        self.j.event('installation_observed', data_conversion_may_have_started=True,
            current_ogen_boot=self.entry, previous_ogen_boot={'untouched': True})
        self.plan = {'rollback': self.entry, 'image': str(self.root/'diagnostic.img'),
            'sha256': 'cd'*32, 'diagnostic_session': '12'*16}

    def state(self):return install.InstallJournal.open(self.j.path, 'selected').data

    def test_usb_report_cannot_be_started_without_its_autonomous_policy(self):
        with patch.object(probe,'candidate',return_value=(self.j,{**self.plan,'lab_usb_report':True})), \
                patch.object(install,'transport')as transport:
            with self.assertRaises(ValueError):probe.start('selected',self.j.path,'prepared')
            transport.assert_not_called()

    def autonomous(self, *, receipt=True, uncertain_flash=False, missing_return=False, decoder_failure=False,
                   low_power=False, restore_fails=False, recovery=False):
        from device_support import lab_usb
        from device_support import lab_connection
        import runtime_trial_result
        if decoder_failure or recovery:
            image=Path(self.plan['image']);image.write_bytes(b'public fixture executable')
            self.plan['sha256']=hashlib.sha256(image.read_bytes()).hexdigest()
        plan={**self.plan,'lab_usb_report':True}
        if recovery:
            plan.update(probe='runtime-recovery',recovery_trial_access=True,unit_selector_sha256=self.unit)
        path=self.root/'state/devices/mt6763-tablet/probe/plan.json'
        path.parent.mkdir(parents=True,exist_ok=True)
        with patch.object(probe,'candidate',return_value=(self.j,plan)), \
                patch.object(install,'transport')as factory, \
                patch.object(install,'require_geometry',return_value={}), \
                patch.object(install,'await_native_departure'), \
                patch.object(install,'write_boot')as write, \
                patch.object(lab_usb,'selected_port',return_value='3-2.1'), \
                patch.object(lab_usb,'Reader')as reader, \
                patch.object(lab_usb,'PortTimeline')as timeline, \
                patch.object(lab_usb,'EnumerationLog')as enumeration, \
                patch.object(lab_connection,'inspect')as connection, \
                patch.object(runtime_trial_result,'summarize',return_value={
                    'runtime_verified':True,'recovery_guard':{'owned_latch_cycle_verified':True}}), \
                patch.object(probe.time,'sleep')as sleep, \
                patch.object(probe.time,'monotonic')as clock:
            t=factory.return_value;policy=['1'];commands=[]
            timeline.return_value.result.return_value={'events':[],'native_execution_confirmed':False}
            timeline.return_value.sample.return_value=True
            enumeration.return_value.collect.return_value={'status':'unavailable','events':[]}
            elapsed=[0.0];clock.side_effect=lambda:elapsed[0]
            sleep.side_effect=lambda _delay:elapsed.__setitem__(0,181.0)if missing_return else None
            if recovery:sleep.side_effect=lambda _delay:elapsed.__setitem__(0,60.0)
            t.present.side_effect=[True,True,False,True,True,True]if not uncertain_flash and not low_power else None
            if missing_return:t.present.side_effect=[True,True,False,False]
            if recovery:
                t.present.side_effect=[True,True,False,False,False]
                recovery_connection={'status':'enumerated','unit_selector_sha256':self.unit,
                    'device_mutations':False,'matches':[{'physical_usb_port':'3-2.1','selected_by':'unit-serial',
                    'adb_interface_declared':True,'fastboot_interface_declared':False}]}
                # Native execution is still active at t=0. Recovery first
                # becomes visible after the independently simulated reset.
                connection.side_effect=lambda *_args:recovery_connection if elapsed[0]>=35 else {'status':'absent','matches':[]}
            if uncertain_flash or low_power:t.present.return_value=True
            t.getvar.side_effect=lambda key:{'off-mode-charge':policy[0],
                'battery-voltage':'4000mV','battery-soc-ok':'yes'}[key]
            def command(args,timeout):
                commands.append(args)
                if args[:2]==['oem','off-mode-charge']:policy[0]=args[2]
                return Namespace(stdout='OKAY',stderr='',returncode=0)
            t.run.side_effect=command
            write.return_value='OKAY'
            if uncertain_flash:write.side_effect=[RuntimeError('lost flash reply'), 'OKAY']
            if low_power:write.side_effect=FastbootError("Sending 'boot' (516 KB) FAILED (remote: 'low power, need battery charging.')")
            if restore_fails:write.side_effect=[RuntimeError('lost flash reply'), RuntimeError('restore failed')]
            report={'records':['OGEN_BOOT_V1 id=00050001 stage=00000001 a=1212121212121212 b=1212121212121212']}
            reader.return_value.collect.return_value=report if receipt else None
            if recovery:
                report['records']+=['OGEN_BOOT_V1 id=00050001 stage=000004e3 a=000000000000005d b=0000000000005000',
                                    'OGEN_BOOT_V1 id=00050001 stage=000004e4 a=0000000000000000 b=0000000000000003']
                text=('\n'.join(report['records'])+'\n').encode()
                body=struct.pack('<III',0x43474244,len(text),len(text))+text
                info=b'OGENLAB1'+struct.pack('<II',len(body),zlib.crc32(body))+bytes.fromhex(plan['diagnostic_session'])
                def collect(*,preserve):
                    control=lambda request,offset,size:info if request==0x50 else body[offset:offset+size]
                    return lab_usb.receive(control,plan['diagnostic_session'],preserve=preserve)
                reader.return_value.collect.side_effect=collect
            if decoder_failure:
                text=(report['records'][0]+'\n').encode()
                body=struct.pack('<III',0x43474244,len(text),len(text))+text
                info=b'OGENLAB1'+struct.pack('<II',len(body),zlib.crc32(body))+bytes.fromhex(plan['diagnostic_session'])
                def collect(*,preserve):
                    control=lambda request,offset,size:info if request==0x50 else body[offset:offset+size]
                    with patch.object(lab_usb,'decode_capture',side_effect=ValueError('decoder fixture failure')):
                        return lab_usb.receive(control,plan['diagnostic_session'],preserve=preserve)
                reader.return_value.collect.side_effect=collect
            if receipt and not uncertain_flash and not missing_return and not low_power:probe.run('selected',self.j.path,path,'runtime-recovery' if recovery else 'gpu-dependencies')
            else:
                with self.assertRaises(RuntimeError):probe.run('selected',self.j.path,path)
            if recovery:
                state=self.state()
                self.assertEqual(state['phase'],'awaiting_owned_probe_return')
                self.assertTrue(state['usb_boot_policy']['pending'])
                self.assertEqual(state['current_ogen_boot'],self.entry)
                self.assertEqual(write.call_count,1)
                self.assertEqual(commands,[['oem','off-mode-charge','0'],['reboot']])
                reader.return_value.close.assert_called_once()
                # Confirmation only replays the stored envelope; it cannot
                # close the pending restoration, issue USB or accept a nonce
                # from an earlier attempt. Modified source bytes are refused.
                with patch.object(install,'transport')as unused,patch.object(install,'write_boot')as writer:
                    for observation,expected in [('uncertain',False),('intervened',False),
                                                 ('not-recovery',False),('recovery-without-intervention',True)]:
                        confirmed=probe.confirm_recovery('selected',self.j.path,plan['diagnostic_session'],observation)
                        self.assertIs(confirmed['independent_watchdog_return_verified'],expected)
                        self.assertFalse(confirmed['installation_admitted'])
                    with self.assertRaises(ValueError):probe.confirm_recovery('selected',self.j.path,'ff'*16,'recovery-without-intervention')
                    Path(plan['image']).write_bytes(b'changed')
                    with self.assertRaises(ValueError):probe.confirm_recovery('selected',self.j.path,plan['diagnostic_session'],'recovery-without-intervention')
                    unused.assert_not_called();writer.assert_not_called()
                self.assertEqual(self.state()['phase'],state['phase'])
                self.assertTrue(self.state()['usb_boot_policy']['pending'])
                self.assertNotIn('owned_probe_history',self.state())
                return
            if missing_return:
                self.assertEqual(self.state()['phase'],'awaiting_owned_probe_return')
                self.assertTrue(self.state()['usb_boot_policy']['pending'])
                self.assertEqual(self.state()['current_ogen_boot'],self.entry)
                self.assertFalse(self.state()['usb_run_observation']['returned'])
                self.assertEqual(self.state()['owned_probe']['rollback'],self.entry)
                self.assertNotIn('owned_probe_history',self.state())
                self.assertEqual(policy,['0']);self.assertEqual(write.call_count,1)
                self.assertEqual(commands.count(['reboot']),1)
                reader.return_value.close.assert_called_once()
                return
            if low_power or restore_fails:
                self.assertEqual(self.state()['phase'], 'owned_probe_needs_restore' if low_power else 'owned_probe_restore_pending')
                self.assertTrue(self.state()['boot_write_pending'])
                self.assertIsNone(self.state()['boot_reply'])
                self.assertNotIn('owned_probe_history',self.state())
                self.assertEqual(self.state()['current_ogen_boot'],self.entry)
                self.assertEqual(write.call_count,1 if low_power else 2)
                self.assertEqual(commands.count(['reboot']),0)
                self.assertEqual(policy,['1'])
                self.assertFalse(self.state()['usb_boot_policy']['pending'])
                error=self.state()['owned_probe']['start_error' if low_power else 'restore_error']
                self.assertEqual(error['power_refused'],low_power)
                self.assertEqual(error['operation'],'write-diagnostic-boot' if low_power else 'restore-ogen-boot')
                reader.return_value.close.assert_called_once()
                with self.assertRaises(ValueError):probe.current('selected',self.j.path)
                return
            self.assertEqual(self.state()['phase'],probe.HELD)
            self.assertFalse(self.state()['boot_write_pending'])
            self.assertFalse(self.state()['usb_boot_policy']['pending'])
            self.assertEqual(policy,['1']);self.assertEqual(write.call_count,2)
            self.assertEqual(write.call_args.args[2:],(self.old,self.entry['sha256']))
            self.assertEqual(commands.count(['reboot']),0 if uncertain_flash else 1)
            self.assertFalse(self.state()['owned_probe_history'][-1]['hardware_gpu_qualified'])
            if not uncertain_flash:
                self.assertEqual(self.state()['usb_run_observation']['usb_enumeration']['status'],'unavailable')
            reader.return_value.close.assert_called_once()
            if decoder_failure:
                state=self.state()
                self.assertTrue(state['usb_run_observation']['capture_retained'])
                self.assertFalse(state['usb_run_observation']['report_received'])
                self.assertNotIn('usb_report',state['owned_probe'])
                reader.return_value.collect.assert_called_once()
            if receipt and not uncertain_flash:
                proof=json.loads(Path(self.state()['owned_probe']['usb_report']).read_text())
                self.assertFalse(proof['accelerated_ready']);self.assertIsNone(proof['gpu'])

    def test_unattended_receipt_does_not_promote_gpu_and_restores_policy_and_boot(self):
        self.autonomous()

    def test_watchdog_return_is_passive_and_confirmation_preserves_pending_restore(self):
        self.autonomous(recovery=True)

    def test_both_admissions_precede_the_policy_lease_not_the_reverse(self):
        observations=[]
        def clean_gate(*_args,**_kwargs):
            state=self.state()
            self.assertIsNot(state.get('usb_boot_policy',{}).get('pending'),True)
            self.assertNotIn('owned_probe',state)
            observations.append(state['phase'])
        with patch.object(install.lab_safety,'require',side_effect=clean_gate):
            self.autonomous()
        self.assertEqual(observations,['installation_observed','installation_observed'])

    def test_unattended_missing_receipt_restores_without_a_second_reboot(self):
        self.autonomous(receipt=False)

    def test_decoder_failure_keeps_capture_restores_then_replays_without_usb(self):
        self.autonomous(receipt=False,decoder_failure=True)
        with patch.object(install,'transport') as transport,patch('subprocess.Popen') as process:
            result=probe.replay_capture('selected',self.j.path)
            self.assertEqual(probe.replay_capture('selected',self.j.path),result)
            transport.assert_not_called();process.assert_not_called()
        state=self.state()
        self.assertFalse(state['usb_run_observation']['report_received'])
        self.assertEqual(state['owned_probe']['usb_report'],state['owned_probe_history'][-1]['usb_report'])
        self.assertFalse(result['accelerated_ready']);self.assertIsNone(result['gpu'])

    def test_replay_refuses_pending_foreign_changed_or_reassigned_capture(self):
        self.autonomous(receipt=False,decoder_failure=True)
        state=self.state()
        with patch.object(install,'transport') as transport,patch('subprocess.Popen') as process:
            with self.assertRaises(ValueError):probe.replay_capture('other',self.j.path)
            for changes in ({'boot_write_pending':True},{'usb_boot_policy':{'pending':True}},
                            {'probe_usb_port':'3-3'},
                            {'owned_probe':{**state['owned_probe'],'diagnostic_session':'34'*16}}):
                self.j=install.InstallJournal.open(self.j.path,'selected')
                self.j.event(probe.HELD,**changes)
                with self.subTest(changes=changes),self.assertRaises(ValueError):
                    probe.replay_capture('selected',self.j.path)
                install.save(self.j.path,state)
            path=Path(state['owned_probe']['usb_capture']);path.write_bytes(path.read_bytes()+b' ')
            with self.assertRaises(ValueError):probe.replay_capture('selected',self.j.path)
            transport.assert_not_called();process.assert_not_called()

    def test_corrected_decoder_keeps_original_and_replays_without_device(self):
        self.autonomous(receipt=False,decoder_failure=True)
        with patch.object(install,'transport') as transport,patch('subprocess.Popen') as process:
            original=probe.replay_capture('selected',self.j.path)
            original_path=Path(self.state()['owned_probe']['usb_report'])
            original_bytes=original_path.read_bytes()
            with patch('gpu_result.summarize',return_value={'decoded':'corrected','accelerated_ready':False}):
                corrected=probe.replay_capture('selected',self.j.path)
                derived=self.root/self.state()['usb_report_replayed']['report']['path']
                self.assertNotEqual(derived,original_path)
                self.assertNotEqual(corrected,original)
                self.assertIn('-usb-replay-',derived.name)
                self.assertEqual(probe.replay_capture('selected',self.j.path),corrected)
                self.assertEqual(Path(self.state()['owned_probe']['usb_report']),original_path)
                self.assertEqual(Path(self.state()['owned_probe_history'][-1]['usb_report']),original_path)
                self.assertEqual(original_path.read_bytes(),original_bytes)
                self.assertFalse(corrected['accelerated_ready'])
                derived.write_text('{}')
                with self.assertRaises(ValueError):probe.replay_capture('selected',self.j.path)
            transport.assert_not_called();process.assert_not_called()

    def test_unattended_uncertain_flash_restores_exact_ogen_and_policy(self):
        self.autonomous(uncertain_flash=True)

    def test_remote_power_refusal_never_repeats_transfer_or_reuses_an_old_success(self):
        self.j.event('installation_observed',boot_reply="Writing 'boot' OKAY",
            usb_run_observation={'returned':True,'report_received':True})
        self.autonomous(low_power=True)
        self.assertIsNone(self.state()['usb_run_observation'])

    def test_failed_boot_restore_still_restores_the_independent_policy(self):
        self.autonomous(uncertain_flash=True,restore_fails=True)

    def test_unattended_missing_return_preserves_recovery_intent_without_repeating_writes(self):
        self.autonomous(receipt=False,missing_return=True)

    def test_policy_only_recovery_never_reflashes_or_reboots_an_unchanged_ogen(self):
        self.j.event('installation_observed',usb_boot_policy={'schema':1,'original':'1',
            'target':'0','pending':True,'set_acknowledged':False})
        with patch.object(install,'transport')as factory, \
                patch.object(install,'require_geometry',return_value={}), \
                patch.object(install,'write_boot')as write:
            t=factory.return_value;t.present.return_value=True;t.getvar.side_effect=['0','1']
            t.run.return_value=Namespace(stdout='OKAY',stderr='',returncode=0)
            probe.restore('selected',self.j.path,stay_fastboot=True)
            t.run.assert_called_once_with(['oem','off-mode-charge','1'],timeout=10)
            write.assert_not_called();self.assertFalse(self.state()['usb_boot_policy']['pending'])
            self.assertEqual(self.state()['current_ogen_boot'],self.entry)
            self.assertEqual(self.state()['phase'],'installation_observed')

    def test_unattended_absent_device_does_not_change_any_device_state(self):
        from device_support import lab_usb
        with patch.object(probe,'candidate',return_value=(self.j,{**self.plan,'lab_usb_report':True})), \
                patch.object(install,'transport')as factory,patch.object(lab_usb,'Reader')as reader:
            factory.return_value.present.return_value=False
            with self.assertRaises(RuntimeError):probe.run('selected',self.j.path,'prepared')
            factory.return_value.run.assert_not_called();reader.assert_not_called()
            self.assertNotIn('usb_boot_policy',self.state())

    def test_power_preflight_precedes_every_device_mutation_and_reader(self):
        from device_support import lab_usb
        for autonomous in (False,True):
            with self.subTest(autonomous=autonomous), \
                    patch.object(probe,'candidate',return_value=(self.j,{**self.plan,'lab_usb_report':autonomous})), \
                    patch.object(install,'transport')as factory, \
                    patch.object(install,'require_geometry',return_value={}), \
                    patch.object(install,'write_boot')as write, \
                    patch.object(lab_usb,'Reader')as reader:
                t=factory.return_value;t.present.return_value=True
                t.getvar.side_effect=['3520mV','yes']
                with self.assertRaises(probe.probe_power.PowerPreflightError):
                    (probe.run if autonomous else probe.start)('selected',self.j.path,'prepared')
                t.run.assert_not_called();write.assert_not_called();reader.assert_not_called()
                state=self.state()
                self.assertEqual(state['phase'],'installation_observed')
                self.assertNotIn('usb_boot_policy',state)
                self.assertNotIn('owned_probe',state)
                self.assertEqual(state['probe_power_observation']['diagnostic_session'],self.plan['diagnostic_session'])
                self.assertEqual(state['current_ogen_boot'],self.entry)

    def test_power_drop_after_policy_acquisition_only_restores_policy(self):
        from device_support import lab_usb
        with patch.object(probe,'candidate',return_value=(self.j,{**self.plan,'lab_usb_report':True})), \
                patch.object(install,'transport')as factory, \
                patch.object(install,'require_geometry',return_value={}), \
                patch.object(install,'write_boot')as write, \
                patch.object(lab_usb,'selected_port',return_value='3-2.1'), \
                patch.object(lab_usb,'PortTimeline'),patch.object(lab_usb,'EnumerationLog'), \
                patch.object(lab_usb,'Reader')as reader:
            t=factory.return_value;t.present.return_value=True;policy=['1'];volts=iter(['4000mV','4000mV','3520mV'])
            t.getvar.side_effect=lambda key: next(volts) if key=='battery-voltage' else (
                'yes' if key=='battery-soc-ok' else policy[0])
            def command(args,timeout):
                self.assertEqual(args[:2],['oem','off-mode-charge']);policy[0]=args[2]
                return Namespace(stdout='OKAY',stderr='',returncode=0)
            t.run.side_effect=command
            with self.assertRaises(probe.probe_power.PowerPreflightError):probe.run('selected',self.j.path,'prepared')
            write.assert_not_called();self.assertEqual(policy,['1'])
            self.assertEqual(self.state()['phase'],'installation_observed')
            self.assertFalse(self.state()['usb_boot_policy']['pending'])
            self.assertNotIn('owned_probe',self.state())
            reader.return_value.close.assert_called_once()

    def test_interrupted_write_is_recoverable_without_probe_sources_or_checks(self):
        with patch.object(probe, 'candidate', return_value=(self.j, self.plan)), \
                patch.object(install, 'transport') as factory, \
                patch.object(install, 'require_geometry', return_value={}), \
                patch.object(install, 'await_native_departure'), \
                patch.object(install, 'write_boot') as writer:
            t = factory.return_value;t.present.return_value = True
            t.getvar.side_effect=['4000mV','yes']
            t.run.return_value = Namespace(stdout='OKAY', stderr='', returncode=0)
            def interrupted(*_args):
                s=self.state()
                self.assertTrue(s['boot_write_pending'])
                self.assertEqual(s['owned_probe']['rollback'], self.entry)
                self.assertEqual(s['current_ogen_boot'], self.entry)
                raise RuntimeError('USB detached during flash')
            writer.side_effect = interrupted
            with self.assertRaises(RuntimeError):probe.start('selected', self.j.path, 'prepared')
            self.assertEqual(self.state()['phase'], 'owned_probe_needs_restore')
            t.run.assert_not_called()
            writer.side_effect = None;writer.return_value = 'OKAY'
            probe.restore('selected', self.j.path)
            self.assertEqual(writer.call_args.args[2:], (self.old, self.entry['sha256']))
            self.assertEqual(self.state()['phase'], 'awaiting_update_ui_observation')
            self.assertEqual(self.state()['previous_ogen_boot'], {'untouched': True})
            self.assertEqual(self.state()['current_ogen_boot'], self.entry)
            t.run.assert_called_once_with(['reboot'], timeout=15)

    def test_legacy_changed_image_or_unknown_unit_is_rejected_before_transport(self):
        self.j.event('awaiting_owned_probe_return', owned_probe=self.plan)
        with patch.object(install, 'transport') as transport:
            for key, value in [('installation_mode', 'enrollment'), ('system_volume_owned', False),
                               ('input_calibration_unit_sha256', '00'*32), ('return_to_fastboot', True)]:
                self.old.with_suffix('.json').write_text(json.dumps({**self.meta, key: value}))
                with self.assertRaises(ValueError):probe.restore('selected', self.j.path)
            self.old.with_suffix('.json').write_text(json.dumps(self.meta));self.old.write_bytes(b'changed')
            with self.assertRaises(ValueError):probe.restore('selected', self.j.path)
            with self.assertRaises(ValueError):probe.restore('another-unit', self.j.path)
            transport.assert_not_called()

    def test_pending_probe_cannot_be_replaced_and_visual_evidence_is_session_bound(self):
        self.j.event('awaiting_owned_probe_return', owned_probe=self.plan)
        with self.assertRaises(ValueError):probe.current('selected', self.j.path)
        for session, receipt in [('ab'*4, '0003035F'), ('12'*4, '1003035F'), ('12'*4, 'not-hex')]:
            with self.assertRaises(ValueError):probe.observe('selected', self.j.path, session, receipt)
        report = probe.observe('selected', self.j.path, '12'*4, '0003035F')
        self.assertFalse(report['gpu_identity_measured']);self.assertFalse(report['accelerated_ready'])
        self.assertEqual(self.state()['phase'], 'awaiting_owned_probe_return')

    def test_missing_checks_never_opens_a_transport(self):
        plan={**self.plan, 'schema':1, 'kind':probe.KIND, 'device':'mt6763-tablet',
            'probe':'gpu-dependencies','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':45,
            'gpu_register_access':False,'block_device_available':False,'checks':'missing'}
        path=self.root/'plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'normal_boot_probe':True,'return_to_fastboot':True,
            'sha256':plan['sha256'],'diagnostic_session':plan['diagnostic_session'],
            'input_calibration_unit_sha256':self.unit}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)), \
                patch.object(probe.lab_checks,'require_checks',side_effect=ValueError('stale')), \
                patch.object(install,'transport') as transport:
            with self.assertRaises(ValueError):probe.start('selected',self.j.path,path)
            transport.assert_not_called()
            self.assertEqual(self.state()['phase'],'installation_observed')

    def test_late_observation_updates_only_its_archived_session(self):
        earlier = {**self.plan, 'diagnostic_session': 'ab'*16}
        restored = {**self.plan, 'bootloader_restore_acknowledged': True}
        self.j.event('awaiting_update_ui_observation', owned_probe=self.plan,
                     owned_probe_history=[earlier, restored])
        report = probe.observe('selected', self.j.path, '12'*4, '00430050')
        state = self.state()
        self.assertEqual(state['owned_probe_history'][0], earlier)
        self.assertEqual(state['owned_probe_history'][1]['observation'], report)
        self.assertTrue(state['owned_probe_history'][1]['bootloader_restore_acknowledged'])
        self.assertEqual(state['phase'], 'awaiting_update_ui_observation')

    def test_only_offline_preparation_can_overlap_confirmation_after_exact_restore(self):
        self.j.event('awaiting_update_ui_observation', owned_probe=self.plan,
            owned_probe_history=[{**self.plan, 'bootloader_restore_acknowledged': True}])
        with patch.object(install,'transport') as transport:
            self.assertEqual(probe.current('selected',self.j.path,preparation=True)[1],self.entry)
            with self.assertRaises(ValueError):probe.current('selected',self.j.path)
            self.j.event('awaiting_update_ui_observation',boot_write_pending=True)
            with self.assertRaises(ValueError):probe.current('selected',self.j.path,preparation=True)
            self.j.event('awaiting_update_ui_observation',boot_write_pending=False,owned_probe_history=[])
            with self.assertRaises(ValueError):probe.current('selected',self.j.path,preparation=True)
            transport.assert_not_called()

    def test_repeated_image_observation_cannot_rewrite_an_earlier_attempt(self):
        earlier = {**self.plan, 'attempt_id':'ab'*16, 'observation':{'missed':True}}
        current = {**self.plan, 'attempt_id':'cd'*16}
        self.j.event('awaiting_update_ui_observation', owned_probe=current,
                     owned_probe_history=[earlier,current])
        report=probe.observe('selected',self.j.path,'12'*4,'00430050')
        self.assertEqual(self.state()['owned_probe_history'][0],earlier)
        self.assertEqual(self.state()['owned_probe_history'][1]['observation'],report)

    def test_fastboot_hold_restores_boot_without_reboot_and_resume_never_reflashes(self):
        self.j.event('awaiting_owned_probe_return', owned_probe=self.plan)
        with patch.object(install,'transport') as factory, \
                patch.object(install,'require_geometry',return_value={}), \
                patch.object(install,'await_native_departure') as departed, \
                patch.object(install,'write_boot',return_value='OKAY') as writer:
            t=factory.return_value;t.present.return_value=True
            t.run.return_value=Namespace(stdout='OKAY',stderr='',returncode=0)
            probe.restore('selected',self.j.path,stay_fastboot=True)
            self.assertEqual(self.state()['phase'],probe.HELD)
            self.assertFalse(self.state()['installation_complete'])
            t.run.assert_not_called();departed.assert_not_called()
            self.assertEqual(probe.current('selected',self.j.path)[1],self.entry)
            writer.reset_mock()
            probe.resume('selected',self.j.path)
            writer.assert_not_called()
            t.run.assert_called_once_with(['reboot'],timeout=15)
            self.assertEqual(self.state()['phase'],'awaiting_update_ui_observation')

    def test_uncertain_resume_is_retryable_but_cannot_start_another_probe(self):
        self.j.event(probe.HELD,owned_probe=self.plan,
            owned_probe_history=[{**self.plan,'bootloader_restore_acknowledged':True}])
        with patch.object(install,'transport') as factory, \
                patch.object(install,'require_geometry',return_value={}), \
                patch.object(install,'await_native_departure'), \
                patch.object(install,'write_boot') as writer:
            t=factory.return_value;t.present.return_value=True
            t.run.side_effect=RuntimeError('lost reboot reply')
            with self.assertRaises(RuntimeError):probe.resume('selected',self.j.path)
            self.assertEqual(self.state()['phase'],probe.RESUMING)
            with self.assertRaises(ValueError):probe.current('selected',self.j.path)
            t.run.side_effect=None;t.run.return_value=Namespace(stdout='OKAY',stderr='',returncode=0)
            probe.resume('selected',self.j.path)
            self.assertEqual(self.state()['phase'],'awaiting_update_ui_observation')
            writer.assert_not_called()

    def test_hold_cli_never_applies_to_other_actions(self):
        args=Namespace(device='mt6763-tablet',kind='gpu-identity',step='restore',
            serial='selected',journal=self.j.path,stay_fastboot=True)
        self.assertIn('--stay-fastboot',lab_owned_probe.command(args))
        for step in ('start','resume','prepare'):
            args.step=step
            with self.assertRaises(ValueError):lab_owned_probe.command(args)

    def test_short_lifetime_requires_explicit_usb_preparation(self):
        args=Namespace(device='mt6763-tablet',kind='gpu-dependencies',step='prepare',
            serial='selected',journal=self.j.path,usb_results=True,short_usb=True)
        self.assertIn('--short-usb',lab_owned_probe.command(args))
        for step in ('start','run','restore','resume','status','observe'):
            args.step=step
            with self.assertRaises(ValueError):lab_owned_probe.command(args)
        args.step='prepare';args.usb_results=False
        with self.assertRaises(ValueError):lab_owned_probe.command(args)
        with patch.object(probe,'current') as current:
            for short,usb in ((True,False),(1,True),(None,True)):
                with self.assertRaises(ValueError):probe.prepare('selected',self.j.path,None,usb_results=usb,short_usb=short)
            current.assert_not_called()

    def test_pending_restore_allows_only_offline_preparation_with_the_same_rollback(self):
        self.j.event('owned_probe_restore_pending',boot_write_pending=True,
            owned_probe={**self.plan,'attempt_id':'ab'*16})
        with patch.object(install,'transport') as transport:
            self.assertEqual(probe.current('selected',self.j.path,preparation=True)[1],self.entry)
            with self.assertRaises(ValueError):probe.current('selected',self.j.path)
            with self.assertRaises(ValueError):probe.current('selected',self.j.path,resumption=True)
            self.j.event('owned_probe_restore_pending',owned_probe={**self.plan,'attempt_id':'ab'*16,
                'rollback':{**self.entry,'sha256':'00'*32}})
            with self.assertRaises(ValueError):probe.current('selected',self.j.path,preparation=True)
            transport.assert_not_called()

    def test_short_plan_cannot_silently_relabel_the_lifetime_of_another_image(self):
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':'gpu-dependencies','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':20,
            'block_device_available':False,'lab_usb_report':True,'lab_usb_short':True,'checks':'accepted'}
        path=self.root/'short-plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'normal_boot_probe':True,'return_to_fastboot':True,
            'sha256':plan['sha256'],'diagnostic_session':plan['diagnostic_session'],
            'input_calibration_unit_sha256':self.unit,'lab_usb_report':True,'lab_usb_short':True}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)) as validate, \
                patch.object(probe.lab_checks,'require_checks'), \
                patch.object(install.core_preview,'require_handoff_check'), \
                patch.object(install,'transport') as transport:
            self.assertEqual(probe.candidate('selected',self.j.path,path)[1],plan)
            for changes in ({'lab_usb_short':False},{'auto_reset_seconds':45},
                            {'lab_usb_short':1},{'lab_usb_report':False}):
                path.write_text(json.dumps({**plan,**changes}))
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path)
            path.write_text(json.dumps(plan))
            validate.return_value=(None,None,{**meta,'lab_usb_short':False})
            with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path)
            transport.assert_not_called()

    def test_generic_lab_cannot_supply_an_unknown_adapter_or_command(self):
        args=Namespace(device='unknown',kind='gpu-dependencies',step='start',serial='selected',journal=self.j.path)
        with self.assertRaises(ValueError):lab_owned_probe.command(args)
        args.device='mt6763-tablet';args.kind='arbitrary-register-write'
        with self.assertRaises(ValueError):lab_owned_probe.command(args)
        args.kind='gpu-dependencies'
        cmd=lab_owned_probe.command(args)
        self.assertEqual(cmd[2:5],['start','--serial','selected'])

    def test_read_only_plan_cannot_silently_enable_gpu_power(self):
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':'gpu-dependencies','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':45,
            'gpu_register_access':False,'block_device_available':False,'checks':'unused'}
        path=self.root/'plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'gpu_identity_probe':True,
            'normal_boot_probe':True,'return_to_fastboot':True,
            'sha256':plan['sha256'],'diagnostic_session':plan['diagnostic_session'],
            'input_calibration_unit_sha256':self.unit}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)), \
                patch.object(probe.lab_checks,'require_checks') as checks, \
                patch.object(install,'transport') as transport:
            with self.assertRaises(ValueError):probe.start('selected',self.j.path,path,'gpu-dependencies')
            with self.assertRaises(ValueError):probe.start('selected',self.j.path,path,'gpu-identity')
            checks.assert_not_called();transport.assert_not_called()

    def test_reset_scope_requires_matching_plan_metadata_and_registered_checks(self):
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':'gpu-reset','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':45,
            'gpu_register_access':True,'gpu_reset_access':True,'block_device_available':False,'checks':'accepted'}
        path=self.root/'reset-plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'gpu_identity_probe':True,'gpu_reset_probe':True,
            'normal_boot_probe':True,'return_to_fastboot':True,
            'sha256':plan['sha256'],'diagnostic_session':plan['diagnostic_session'],
            'input_calibration_unit_sha256':self.unit}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)) as validate, \
                patch.object(probe.lab_checks,'require_checks') as checks, \
                patch.object(install.core_preview,'require_handoff_check'), \
                patch.object(install,'transport') as transport:
            self.assertEqual(probe.candidate('selected',self.j.path,path,'gpu-reset')[1],plan)
            checks.assert_called_once();transport.assert_not_called()
            for changes in [{'gpu_reset_probe':False},{'gpu_identity_probe':False},{'gpu_dependency_probe':False},{'gpu_irq_probe':True}]:
                validate.return_value=(None,None,{**meta,**changes})
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-reset')
            validate.return_value=(None,None,meta)
            for flag in (False,1,None):
                path.write_text(json.dumps({**plan,'gpu_reset_access':flag}))
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-reset')
            transport.assert_not_called()

    def test_irq_plan_cannot_reuse_reset_only_acceptance(self):
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':'gpu-irqs','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':45,
            'gpu_register_access':True,'gpu_reset_access':True,'gpu_irq_access':True,
            'block_device_available':False,'checks':'accepted'}
        path=self.root/'irq-plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'gpu_identity_probe':True,'gpu_reset_probe':True,'gpu_irq_probe':True,
            'normal_boot_probe':True,'return_to_fastboot':True,'sha256':plan['sha256'],
            'diagnostic_session':plan['diagnostic_session'],'input_calibration_unit_sha256':self.unit}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)) as validate, \
                patch.object(probe.lab_checks,'require_checks') as checks, \
                patch.object(install.core_preview,'require_handoff_check'), \
                patch.object(install,'transport') as transport:
            self.assertEqual(probe.candidate('selected',self.j.path,path,'gpu-irqs')[1],plan)
            checks.assert_called_once()
            for change in ({'gpu_irq_probe':False},{'gpu_reset_probe':False}):
                validate.return_value=(None,None,{**meta,**change})
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-irqs')
            validate.return_value=(None,None,meta)
            for flag in (False,1,None):
                path.write_text(json.dumps({**plan,'gpu_irq_access':flag}))
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-irqs')
            transport.assert_not_called()


    def test_memory_probe_requires_explicit_scope_and_cannot_widen_earlier_probes(self):
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':'gpu-memory','unit_selector_sha256':self.unit,
            'installation_journal':str(self.j.path),'auto_reset_seconds':45,
            'gpu_register_access':True,'gpu_reset_access':True,'gpu_irq_access':True,
            'gpu_memory_access':True,'block_device_available':False,'checks':'accepted'}
        path=self.root/'memory-plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'gpu_identity_probe':True,'gpu_reset_probe':True,
            'gpu_irq_probe':True,'gpu_memory_probe':True,'normal_boot_probe':True,
            'return_to_fastboot':True,'sha256':plan['sha256'],
            'diagnostic_session':plan['diagnostic_session'],'input_calibration_unit_sha256':self.unit}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)) as validate, \
                patch.object(probe.lab_checks,'require_checks') as checks, \
                patch.object(install.core_preview,'require_handoff_check'), \
                patch.object(install,'transport') as transport:
            self.assertEqual(probe.candidate('selected',self.j.path,path,'gpu-memory')[1],plan)
            checks.assert_called_once()
            for flag in ('gpu_dependency_probe','gpu_identity_probe','gpu_reset_probe','gpu_irq_probe','gpu_memory_probe'):
                validate.return_value=(None,None,{**meta,flag:False})
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-memory')
            validate.return_value=(None,None,meta)
            for flag in (False,1,None):
                path.write_text(json.dumps({**plan,'gpu_memory_access':flag}))
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-memory')
            path.write_text(json.dumps({**plan,'probe':'gpu-irqs','gpu_memory_access':False}))
            with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-irqs')
            transport.assert_not_called()


    def assert_job_plan_scope(self,kind):
        scope=probe.capabilities(kind)
        plan={**self.plan,'schema':1,'kind':probe.KIND,'device':'mt6763-tablet',
            'probe':kind,'unit_selector_sha256':self.unit,'installation_journal':str(self.j.path),
            'auto_reset_seconds':45,'block_device_available':False,'checks':'accepted',
            **{flag:scope[key] for key,flag in probe.ACCESS_FLAGS.items()}}
        path=self.root/'dma-plan.json';path.write_text(json.dumps(plan))
        meta={'gpu_dependency_probe':True,'normal_boot_probe':True,'return_to_fastboot':True,
            'sha256':plan['sha256'],'diagnostic_session':plan['diagnostic_session'],
            'input_calibration_unit_sha256':self.unit,**{key+'_probe':scope[key] for key in probe.ACCESS_FLAGS}}
        with patch.object(install.core_preview,'validate',return_value=(None,None,meta)) as validate, \
                patch.object(probe.lab_checks,'require_checks'), \
                patch.object(install.core_preview,'require_handoff_check'), \
                patch.object(install,'transport') as transport:
            self.assertEqual(probe.candidate('selected',self.j.path,path,kind)[1],plan)
            for key,flag in probe.ACCESS_FLAGS.items():
                for value in (not scope[key],int(scope[key]),None):
                    path.write_text(json.dumps({**plan,flag:value}))
                    with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,kind)
            path.write_text(json.dumps(plan))
            for key in probe.ACCESS_FLAGS:
                validate.return_value=(None,None,{**meta,key+'_probe':not scope[key]})
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,kind)
            validate.return_value=(None,None,meta)
            for declaration in (True,1,None):
                path.write_text(json.dumps({**plan,'lab_usb_report':declaration}))
                with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,kind)
            path.write_text(json.dumps(plan))
            validate.return_value=(None,None,{**meta,'lab_usb_report':True})
            with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,kind)
            validate.return_value=(None,None,meta)
            path.write_text(json.dumps({**plan,'probe':'gpu-memory','gpu_dma_access':False}))
            with self.assertRaises(ValueError):probe.candidate('selected',self.j.path,path,'gpu-memory')
            transport.assert_not_called()

    def test_dma_plan_requires_all_prerequisites_and_rejects_silent_scope_expansion(self):
        self.assert_job_plan_scope('gpu-dma')

    def test_clear_plan_requires_dma_and_its_own_explicit_scope(self):
        self.assert_job_plan_scope('gpu-clear')
        self.assert_job_plan_scope('gpu-job-irqs')

    def test_mmu_fault_is_a_distinct_branch_without_pixel_or_job_irq_privilege(self):
        self.assert_job_plan_scope('gpu-mmu-faults')
        scope=probe.capabilities('gpu-mmu-faults')
        self.assertTrue(scope['gpu_fault'])
        self.assertTrue(scope['gpu_dma'])
        self.assertFalse(scope['gpu_clear'])
        self.assertFalse(scope['gpu_job_irq'])
        for kind in set(probe.KINDS)-{'gpu-mmu-faults'}:self.assertFalse(probe.capabilities(kind)['gpu_fault'])


    def test_shader_scope_reuses_dma_but_does_not_grant_other_diagnostics(self):
        self.assert_job_plan_scope('gpu-shaders')
        scope=probe.capabilities('gpu-shaders')
        self.assertTrue(scope['gpu_shader']);self.assertTrue(scope['gpu_dma'])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault'):self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-shaders','gpu-textures','gpu-effects','gpu-materials','gpu-vertices','gpu-raster'}:self.assertFalse(probe.capabilities(kind)['gpu_shader'])

    def test_sampling_has_separate_authority_without_granting_faults_or_tiler(self):
        self.assert_job_plan_scope('gpu-textures')
        scope=probe.capabilities('gpu-textures')
        for key in ('gpu_shader','gpu_dma','gpu_sampled'):self.assertTrue(scope[key])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault'):self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-textures'}:self.assertFalse(probe.capabilities(kind)['gpu_sampled'])

    def test_system_effects_require_their_own_authority_without_other_branches(self):
        self.assert_job_plan_scope('gpu-effects')
        scope=probe.capabilities('gpu-effects')
        for key in ('gpu_shader','gpu_dma','gpu_effects'):self.assertTrue(scope[key])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault','gpu_sampled'):self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-effects'}:self.assertFalse(probe.capabilities(kind)['gpu_effects'])

    def test_system_materials_require_their_own_authority_without_other_branches(self):
        self.assert_job_plan_scope('gpu-materials')
        scope=probe.capabilities('gpu-materials')
        for key in ('gpu_shader','gpu_dma','gpu_materials'):self.assertTrue(scope[key])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault','gpu_sampled','gpu_effects'):self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-materials'}:self.assertFalse(probe.capabilities(kind)['gpu_materials'])

    def test_vertex_scope_is_explicit_and_cannot_grant_fragment_fault_or_scanout(self):
        self.assert_job_plan_scope('gpu-vertices')
        scope=probe.capabilities('gpu-vertices')
        for key in ('gpu_shader','gpu_dma','gpu_vertex'):self.assertTrue(scope[key])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault','gpu_sampled','gpu_effects','gpu_materials'):self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-vertices'}:self.assertFalse(probe.capabilities(kind)['gpu_vertex'])

    def test_raster_is_an_explicit_bounded_scope_without_other_diagnostics(self):
        self.assert_job_plan_scope('gpu-raster')
        scope=probe.capabilities('gpu-raster')
        for key in ('gpu_shader','gpu_dma','gpu_raster'):self.assertTrue(scope[key])
        for key in ('gpu_clear','gpu_job_irq','gpu_fault','gpu_sampled','gpu_effects','gpu_materials','gpu_vertex'):
            self.assertFalse(scope[key])
        for kind in set(probe.KINDS)-{'gpu-raster'}:self.assertFalse(probe.capabilities(kind)['gpu_raster'])

if __name__ == '__main__':unittest.main()
