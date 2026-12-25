"""Local proofs never become charging/rescue proofs or reusable flash permits."""
from dataclasses import asdict, replace
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import qualification as q
from device_support.lab_safety import Request
from device_support.safety import assess


class LocalQualification(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(); self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.base = self.root / 'state/devices' / q.DEVICE
        self.base.mkdir(parents=True)
        self.unit = hashlib.sha256(b'fixture-selected').hexdigest()
        self.image = self.base/'gpu.img'; self.image.write_bytes(b'public GPU image')
        self.returned = self.base/'return.img'; self.returned.write_bytes(b'owned OGEN')
        self.snapshot = self.base/'snapshot'; self.snapshot.mkdir()
        self.firmware = {}
        for name in ('boot', 'recovery', 'lk', 'runtime.dtb'):
            data = name.encode()*32
            filename = name if name.endswith('.dtb') else name+'.img'
            (self.snapshot/filename).write_bytes(data)
            self.firmware[name] = hashlib.sha256(data).hexdigest()
        self.profile = {'boot_partition_bytes': 128, 'maximum_transfer_bytes': 4096,
                        'bootloader_version': 'selected-reference-lk',
                        'recovery_trial': {'partition_bytes': 256}}
        self.manifest = {'schema': 1, 'device': q.DEVICE, 'partitions': {
            name: {'file': name+'.img', 'bytes': len(name)*32, 'sha256': self.firmware[name]}
            for name in ('boot', 'recovery')}}
        self.save(self.snapshot/'manifest.json', self.manifest)
        p = patch.object(q, 'contract', return_value=(self.profile, self.firmware, 'cd'*32, 'ef'*32))
        p.start(); self.addCleanup(p.stop)
        self.request = Request(q.DEVICE, self.unit, self.image, self.returned)
        self.bound = q.binding(self.request)
        self.session = 'ab'*16
        self.return_meta = {'sha256': self.bound.rollback_sha256, 'installation_mode': 'standalone',
                            'system_volume_owned': True, 'persistent_installation': True,
                            'return_to_fastboot': False, 'input_calibration_unit_sha256': self.unit}
        self.save(self.returned.with_suffix('.json'), self.return_meta)
        self.meta = {'sha256': self.bound.image_sha256, 'persistent_installation': False,
                     'system_volume_owned': False, 'storage_info_probe': False,
                     'storage_layout_probe': False, 'storage_write_probe': False,
                     'storage_volume_probe': False, 'normal_boot_probe': True,
                     'return_to_fastboot': True, 'gpu_dependency_probe': True,
                     'input_calibration_unit_sha256': self.unit,
                     'diagnostic_session': self.session, 'auto_reset_seconds': 20,
                     'lab_usb_report': True, 'lab_usb_short': True}
        self.save(self.image.with_suffix('.json'), self.meta)
        self.rollback = {'image': str(self.returned), 'sha256': self.bound.rollback_sha256}
        self.journal_path = self.base/'session.json'
        self.journal = {'schema': 1, 'kind': 'ogen-native-installation', 'device': q.DEVICE,
                        'unit_selector_sha256': self.unit, 'original_boot_sha256': self.firmware['boot'],
                        'data_conversion_may_have_started': True, 'phase': 'installation_observed',
                        'boot_write_pending': False, 'current_ogen_boot': self.rollback,
                        'plan': {'snapshot': str(self.snapshot), 'bootloader': str(self.snapshot/'lk.img')}}
        self.save(self.journal_path, self.journal)
        owner = self.root/'state/device-installations'/(self.unit+'.json')
        owner.parent.mkdir(parents=True)
        self.save(owner, {'schema': 1, 'device': q.DEVICE, 'exclusive_native_volume': True,
                          'journal': str(self.journal_path)})
        self.plan_path = self.base/'plan.json'
        self.plan = {'schema': 1, 'kind': 'ogen-owned-system-probe', 'device': q.DEVICE,
                     'unit_selector_sha256': self.unit, 'installation_journal': str(self.journal_path),
                     'rollback': self.rollback, 'sha256': self.bound.image_sha256,
                     'image': str(self.image), 'block_device_available': False,
                     'auto_reset_seconds': 20, 'lab_usb_report': True, 'lab_usb_short': True,
                     'checks': str(self.base/'checks.json')}
        self.save(self.plan_path, self.plan)
        self.receipt = q.receipt_path(self.root, self.bound)
        self.receipt.parent.mkdir(parents=True)
        self.record = {'schema': 1, 'kind': q.KIND, 'binding': asdict(self.bound),
                       'observed_at': 1900000000, 'session': self.session,
                       'plan': str(self.plan_path), 'journal': str(self.journal_path),
                       'plan_sha256': q.digest(self.plan_path, 65536),
                       'rollback_metadata_sha256': q.digest(self.returned.with_suffix('.json'), 65536)}
        self.save(self.receipt, self.record)
        p = patch.object(q.lab_checks, 'require_checks')
        self.checks = p.start(); self.addCleanup(p.stop)
        p = patch('subprocess.run', side_effect=AssertionError('Evaluator must be local and read-only'))
        p.start(); self.addCleanup(p.stop)

    @staticmethod
    def save(path, value):
        path.write_text(json.dumps(value))

    def decision(self, now=1900000000):
        result = q.evaluate(self.request, self.root)
        return assess(result.binding, result.evidence, now=now,
                      verify_artifact=lambda e: q.digest(e.artifact, 1024**2) == e.artifact_sha256,
                      blockers=result.blockers,advisories=result.advisories)

    def test_local_inputs_pass_only_host_facts_all_physical_stages_remain_closed(self):
        decision = self.decision()
        self.assertEqual({i['id'] for i in decision['requirements'] if i['status']=='passed'}, set(q.FACTS))
        self.assertTrue(all(not i['admitted'] for i in decision['stages']))
        self.checks.assert_called_once()
        self.assertEqual(self.checks.call_args.args[1].image, self.image)
        self.assertEqual(self.checks.call_args.args[1].snapshot, self.snapshot)

    def test_checks_must_be_revalidated_not_copied_from_a_success_flag(self):
        self.checks.side_effect = ValueError('Stale native source or failed check')
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])

    def test_observed_identity_is_unit_bound_and_does_not_qualify_physical_safety(self):
        path = q.identity_path(self.root, self.unit)
        record = {'schema': 1, 'kind': 'ogen-t40-fastboot-identity',
                  'binding': asdict(self.bound), 'completed': True, 'hardware_authenticated': False,
                  'usb_port': '3-2.1', 'usb_ids': ['0e8d','201c'], 'session': '12'*16,
                  'observed_at': 1900000000,
                  'getvars': {'version-bootloader':'selected-reference-lk','unlocked':'yes',
                              'partition-size:boot':'0x80','partition-size:recovery':'0x100',
                              'max-download-size':'0x1000'}}
        self.save(path, record)
        result = self.decision()
        self.assertEqual(sum(i['status']=='passed' for i in result['requirements']), 6)
        self.assertEqual(next(i['status'] for i in result['requirements'] if i['id']=='identity.bound'), 'passed')
        self.assertTrue(all(i['status']=='missing' for i in result['requirements'] if i['source']=='hardware'))
        for change in ({'completed':False}, {'usb_ids':['0e8d','2000']},
                       {'binding':asdict(replace(self.bound,unit_sha256='99'*32))},
                       {'getvars':{**record['getvars'],'partition-size:boot':'0x100'}},
                       {'getvars':{**record['getvars'],'partition-size:boot':'invalid'}},
                       {'getvars':{**record['getvars'],'version-bootloader':'another-reference-lk'}}):
            self.save(path, {**record,**change})
            self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])

    def test_new_pending_write_or_policy_or_maintenance_revokes_old_receipt(self):
        for key, value in [('boot_write_pending', True), ('phase', 'owned_probe_write_pending'),
                           ('usb_boot_policy', {'pending': True}), ('unit_selector_sha256', '98'*32)]:
            with self.subTest(key=key):
                self.save(self.journal_path, {**self.journal, key: value})
                self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])
        self.save(self.journal_path, self.journal)
        pending = self.base/'maintenance'/self.unit/'pending.json'
        pending.parent.mkdir(parents=True); pending.write_text('{}')
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])

    def test_held_restore_requires_matching_attempt_but_ack_is_not_readback(self):
        probe = {'diagnostic_session': '12'*16, 'attempt_id': '34'*16, 'rollback': self.rollback}
        journal = {**self.journal, 'phase': 'owned_probe_restored_fastboot', 'owned_probe': probe}
        self.save(self.journal_path, journal)
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])
        journal['owned_probe_history'] = [{**probe, 'bootloader_restore_acknowledged': True}]
        self.save(self.journal_path, journal)
        result = self.decision()
        self.assertEqual(next(i['status'] for i in result['requirements'] if i['id']=='restore.rehearsed'), 'missing')
        self.assertEqual(sum(i['status']=='passed' for i in result['requirements']), 5)

    def test_captured_binding_and_timestamp_are_not_replaced_by_current_values(self):
        for field in ('policy', 'firmware_sha256', 'contract_sha256', 'unit_sha256'):
            self.save(self.receipt, {**self.record, 'binding': {**self.record['binding'], field: '00'*32}})
            self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])
        self.save(self.receipt, self.record)
        for now in (1900000000-1, 1900000000+7*86400+1):
            result = self.decision(now)
            self.assertTrue(all(i['status']=='stale-or-future' for i in result['requirements'] if i['id'] in q.FACTS))

    def test_missing_different_candidate_or_return_has_no_inherited_proofs(self):
        for target in (self.image, self.returned):
            original = target.read_bytes(); target.write_bytes(original+b'new')
            self.assertIn('local-qualification-not-collected', self.decision()['stages'][0]['blockers'])
            target.write_bytes(original)

    def test_modified_original_return_metadata_and_aliases_are_rejected(self):
        original = self.snapshot/'recovery.img'
        original.write_bytes(b'changed')
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])
        original.write_bytes(b'recovery'*32)
        self.save(self.returned.with_suffix('.json'), {**self.return_meta, 'unexpected': True})
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])
        self.save(self.returned.with_suffix('.json'), self.return_meta)
        elsewhere = self.root/'alias-target'; original.rename(elsewhere); original.symlink_to(elsewhere)
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])

    def test_untrusted_claims_cannot_invent_hardware_measurements(self):
        self.save(self.receipt, {**self.record, 'passed': True,
                                'requirements': ['power.baseline', 'power.native-charge']})
        result = self.decision()
        self.assertTrue(all(i['status']=='missing' for i in result['requirements'] if i['source']=='hardware'))

    def reference(self, samples=None, *, charger_log=False):
        import reference_evidence as ref
        from reference_result import parse
        source='56'*32
        p=patch.object(ref.reference_probe,'sources',return_value=source)
        p.start();self.addCleanup(p.stop)
        directory=self.base/'reference-probes'/'selected'
        directory.mkdir(parents=True)
        package=directory/'reference-observation.zip';package.write_bytes(b'validated collector fixture')
        plan={'schema':1,'kind':ref.reference_probe.KIND,'session':'78'*16,'device':q.DEVICE,
              'unit_sha256':self.unit,'source_sha256':source,
              'boot_sha256':self.bound.rollback_sha256,'boot_bytes':self.returned.stat().st_size,
              'rollback':self.rollback,'journal':str(self.journal_path),
              'reference_recovery_sha256':ref.reference_probe.reference_package.RECOVERY_SHA,
              'collector_storage_write_allowed':False,'native_ogen_driver':False,
              'automatic_reboot_allowed':False,'process_deadline_seconds':45,
              'package':str(package),'package_sha256':q.digest(package,1024**2)}
        if charger_log:plan.update(profile='charger-log',charger_log_schema=2,process_deadline_seconds=75)
        self.save(directory/'plan.json',plan)
        stamp=lambda seconds:datetime.fromtimestamp(seconds,timezone.utc).isoformat()
        execution={'schema':1,'kind':'ogen-reference-observation-execution',
                   'unit_sha256':self.unit,'session':plan['session'],'package_sha256':plan['package_sha256'],
                   'recorded_at':stamp(1900000000),'state':'awaiting-public-observation',
                   'transport_status':'ok','returncode':0,'firmware_partition_replacement_requested':False}
        self.save(directory/'execution.json',execution)
        samples=samples or ['3763000 150000 270 1 1 1']*3
        if charger_log:samples=[s+' | L: 60 89 188 27 135 3903 | E: 9 0' for s in samples]
        digest=self.bound.rollback_sha256
        raw=(f"Sandbox: 1  BOOT bytes: {plan['boot_bytes']}\nBOOT match: 1\n"
             f"SHA A: {digest[:32]}\nSHA B: {digest[32:]}\n"+
             '\n'.join(f'S{i}: {sample}' for i,sample in enumerate(samples))+
             f"\nOGEN REF FINAL {plan['session']}\n").encode()
        observation=directory/'observation.txt';observation.write_bytes(raw)
        result=directory/'observation.result.json'
        self.save(result,{'schema':1,'kind':'ogen-t40-reference-observation',
                         'unit_sha256':self.unit,'result':parse(raw,plan),'recorded_at':stamp(1900000030),
                         'plan_sha256':q.digest(directory/'plan.json',65536),
                         'execution_sha256':q.digest(directory/'execution.json',65536),
                         'transport_state':execution['state'],'observation':str(observation),
                         'observation_sha256':hashlib.sha256(raw).hexdigest()})
        probe={'attempt_id':'90'*16,'diagnostic_session':'12'*16,'rollback':self.rollback}
        self.journal.update(phase='owned_probe_restored_fastboot',owned_probe=probe,
                            owned_probe_history=[{**probe,'bootloader_restore_acknowledged':True}],
                            events=[{'phase':'owned_probe_restored','at':stamp(1899999990)}])
        self.save(self.journal_path,self.journal)
        self.record.update(reference_observation=str(result),reference_observation_sha256=q.digest(result,65536))
        self.save(self.receipt,self.record)
        return directory

    def test_complete_reference_adds_only_measured_charge_and_exercised_readback(self):
        self.reference()
        result=self.decision()
        passed={i['id'] for i in result['requirements'] if i['status']=='passed'}
        self.assertEqual(passed,set(q.FACTS)|{'power.baseline','restore.rehearsed'})
        self.assertTrue(all(not s['admitted'] for s in result['stages']))

    def installed_reference(self):
        self.reference()
        stamp=lambda seconds:datetime.fromtimestamp(seconds,timezone.utc).isoformat()
        self.journal.update(phase='installation_observed',installation_complete=True,
            permanent_ui_observed=True,pending_ogen_update=self.rollback,
            ogen_updates=[{'candidate':self.rollback,'ui_observed':True}],
            boot_reply="Sending 'boot' OKAY\nWriting 'boot' OKAY",
            events=[{'phase':p,'at':stamp(1899999990+i)} for i,p in enumerate(
                ('update_boot_write_pending','update_boot_written','awaiting_update_ui_observation','installation_observed'))])
        self.save(self.journal_path,self.journal)

    def test_observed_installed_boot_is_read_back_without_an_extra_restore_write(self):
        self.installed_reference()
        result=self.decision()
        passed={i['id'] for i in result['requirements'] if i['status']=='passed'}
        self.assertEqual(passed,set(q.FACTS)|{'power.baseline','restore.rehearsed'})
        self.assertTrue(all(not s['admitted'] for s in result['stages']))

    def test_installed_readback_cannot_promote_an_unobserved_or_changed_boot(self):
        import reference_evidence as ref
        self.installed_reference()
        valid={**self.journal}
        for extra in ({'installation_complete':False},{'permanent_ui_observed':False},
                      {'boot_write_pending':True},{'usb_boot_policy':{'pending':True}},
                      {'boot_reply':'Finished.'},{'pending_ogen_update':{'sha256':'foreign'}},
                      {'ogen_updates':[{'candidate':self.rollback,'ui_observed':False}]},
                      {'events':valid['events']+[{'phase':'owned_probe_restore_pending',
                                                'at':valid['events'][-1]['at']}]}):
            with self.subTest(extra=extra):
                self.assertFalse(ref.installed_write({**valid,**extra},1900000000))
        self.assertFalse(ref.installed_write(valid,1899999989))

    def test_later_read_only_activity_cannot_redate_a_verified_installed_write(self):
        import reference_evidence as ref
        self.installed_reference()
        # probe_power.require() journals under the same installed phase.
        self.journal['events'].append({'phase':'installation_observed',
            'at':datetime.fromtimestamp(1900000100,timezone.utc).isoformat()})
        self.save(self.journal_path,self.journal)
        self.assertTrue(ref.installed_write(self.journal,1900000000))
        states={i['id']:i['status'] for i in self.decision()['requirements']}
        self.assertEqual(states['restore.rehearsed'],'passed')
        self.journal['events'].append({'phase':'owned_probe_restore_pending',
            'at':datetime.fromtimestamp(1900000101,timezone.utc).isoformat()})
        self.assertFalse(ref.installed_write(self.journal,1900000200))

    def uncertain_reference(self):
        directory=self.reference()
        execution_path=directory/'execution.json'
        execution=json.loads(execution_path.read_text())
        execution.update(state='transport-uncertain',transport_status='unavailable',returncode=1,
                         reply='serving: collector (~47%) adb: failed to read command: Success')
        self.save(execution_path,execution)
        result_path=directory/'observation.result.json'
        result=json.loads(result_path.read_text())
        result.update(transport_state='transport-uncertain',execution_sha256=q.digest(execution_path,65536))
        self.save(result_path,result)
        self.record['reference_observation_sha256']=q.digest(result_path,65536)
        self.save(self.receipt,self.record)
        return directory

    def test_lost_adb_ack_is_resolved_only_by_complete_bound_final_report(self):
        directory=self.uncertain_reference()
        before=(directory/'execution.json').read_bytes()
        decision=self.decision()
        passed={i['id']for i in decision['requirements']if i['status']=='passed'}
        self.assertEqual(passed,set(q.FACTS)|{'power.baseline','restore.rehearsed'})
        self.assertIn('reference.transport-confirmed-by-display',decision['advisories'])
        self.assertEqual((directory/'execution.json').read_bytes(),before)
        self.assertFalse(decision['installation_ready'])
        # No freshness granted by the later manual transcription.
        stale=self.decision(now=1900000000+86401)
        self.assertEqual(next(i['status']for i in stale['requirements']if i['id']=='power.baseline'),
                         'stale-or-future')

    def test_uncertain_reference_cannot_use_claims_in_place_of_final_raw_evidence(self):
        directory=self.uncertain_reference()
        observation=directory/'observation.txt'
        original=observation.read_text()
        result_path=directory/'observation.result.json'
        result=json.loads(result_path.read_text())
        for raw in (original.replace('OGEN REF FINAL','Unfinished'),
                    original.replace('78'*16,'79'*16),
                    original.replace('S2:','S1:')):
            with self.subTest(raw=raw):
                observation.write_text(raw)
                self.save(result_path,{**result,'observation_sha256':q.digest(observation,4096)})
                self.record['reference_observation_sha256']=q.digest(result_path,65536)
                self.save(self.receipt,self.record)
                self.assertIn('local-qualification-invalid',self.decision()['stages'][0]['blockers'])

    def test_pending_unsent_attempt_cannot_be_resolved_by_copied_display(self):
        directory=self.uncertain_reference()
        execution_path=directory/'execution.json'
        execution=json.loads(execution_path.read_text());execution['state']='request-pending'
        self.save(execution_path,execution)
        result_path=directory/'observation.result.json'
        result=json.loads(result_path.read_text())
        result.update(transport_state='request-pending',execution_sha256=q.digest(execution_path,65536))
        self.save(result_path,result)
        self.record['reference_observation_sha256']=q.digest(result_path,65536)
        self.save(self.receipt,self.record)
        self.assertIn('local-qualification-invalid',self.decision()['stages'][0]['blockers'])

    def test_changed_reference_inputs_do_not_retain_old_success(self):
        directory=self.reference()
        for name in ('plan.json','execution.json','observation.txt','observation.result.json','reference-observation.zip'):
            path=directory/name;original=path.read_bytes()
            with self.subTest(name=name):
                path.write_bytes(original+b' ')
                self.assertIn('local-qualification-invalid',self.decision()['stages'][0]['blockers'])
                path.write_bytes(original)

    def test_later_unfinished_reference_attempt_invalidates_older_samples(self):
        directory=self.reference()
        other=directory.parent/'newer';other.mkdir()
        execution=json.loads((directory/'execution.json').read_text())
        execution.update(state='request-pending',recorded_at=datetime.fromtimestamp(1900000040,timezone.utc).isoformat())
        self.save(other/'execution.json',execution)
        self.assertIn('local-qualification-invalid',self.decision()['stages'][0]['blockers'])

    def test_retranscription_does_not_refresh_physical_measurements(self):
        self.reference()
        result=self.decision(now=1900000000+86401)
        self.assertEqual(next(i['status'] for i in result['requirements'] if i['id']=='power.baseline'),'stale-or-future')

    def test_ambiguous_display_captures_cannot_select_the_favorable_one(self):
        directory=self.reference()
        (directory/'other.result.json').write_bytes((directory/'observation.result.json').read_bytes())
        self.assertIn('local-qualification-invalid',self.decision()['stages'][0]['blockers'])

    def test_charge_failure_and_later_restoration_are_independent(self):
        self.reference(['3763000 -150000 270 3 1 1']*3)
        result=self.decision()
        states={i['id']:i['status'] for i in result['requirements']}
        self.assertEqual(states['power.baseline'],'failed');self.assertEqual(states['restore.rehearsed'],'passed')
        self.journal['events'].append({'phase':'owned_probe_restored',
                                      'at':datetime.fromtimestamp(1900000040,timezone.utc).isoformat()})
        self.save(self.journal_path,self.journal)
        states={i['id']:i['status'] for i in self.decision()['requirements']}
        self.assertEqual(states['restore.rehearsed'],'failed')

    def test_reference_charge_envelope_preserves_unknown_fault_and_drift(self):
        from reference_evidence import charging
        valid={'voltage_uv':3900000,'current_ua':150000,'temperature_deci_c':250,
               'status':1,'usb_online':1,'health':1}
        self.assertTrue(charging([valid]*3))
        for change in ({'current_ua':None},{'current_ua':-1},{'current_ua':2000001},
                       {'voltage_uv':3699999},{'voltage_uv':4200001},{'temperature_deci_c':99},
                       {'temperature_deci_c':401},{'health':2},{'status':4},{'usb_online':0},
                       {'health':True},{'voltage_uv':4000001},{'current_ua':450001},
                       {'temperature_deci_c':271}):
            with self.subTest(change=change):self.assertFalse(charging([valid,valid,{**valid,**change}]))

    def test_full_and_unqualified_voltage_are_explained_without_inventing_a_battery_fault(self):
        self.reference(['4230000 1300 240 2 1 1','4230000 200 240 2 1 1','4230000 -500 240 2 1 1'])
        result=self.decision()
        reasons=result['stages'][0]['blockers']
        self.assertIn('reference-power-voltage-outside-qualified-trial-envelope',reasons)
        self.assertIn('reference-power-full-state-not-qualified',reasons)
        self.assertIn('reference-power-active-charge-current-not-established',reasons)
        self.assertEqual(next(r['status'] for r in result['requirements'] if r['id']=='restore.rehearsed'),'passed')
        self.assertTrue(all(not s['admitted'] for s in result['stages']))

    def test_full_mode_fresh_reserve_keeps_its_bounds_with_verified_reference(self):
        self.reference(['4230000 500 240 2 1 1']*3,charger_log=True)
        path,record=self.maintenance('refresh-fastboot',1900000080)
        record['return_observation']['power']['voltage_mv']=4230
        self.save(path,record)
        decision=self.decision(now=1900000100)
        states={i['id']:i['status'] for i in decision['requirements']}
        self.assertEqual(states['power.baseline'],'passed')
        self.assertEqual(states['operation.clear'],'passed')
        self.assertEqual(states['restore.rehearsed'],'passed')
        self.assertFalse(decision['stages'][2]['admitted'])
        for mv in (3700,4043,4129,4250):
            record['return_observation']['power']['voltage_mv']=mv
            self.save(path,record)
            states={i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
            self.assertEqual(states['operation.clear'],'passed')
        for mv in (3699,4251,4331,True):
            record['return_observation']['power']['voltage_mv']=mv
            self.save(path,record)
            states={i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
            self.assertEqual(states['operation.clear'],'failed')

    def test_full_state_adc_discrepancy_is_advisory_not_a_spurious_fault(self):
        self.reference(['4230000 -500 240 2 1 1']*3,charger_log=True)
        result=self.decision()
        reasons=result['stages'][0]['blockers']
        self.assertIn('reference-adc-above-charger-regulation-band',result['advisories'])
        self.assertEqual(next(r['status'] for r in result['requirements'] if r['id']=='power.baseline'),'passed')
        self.assertNotIn('reference-power-voltage-outside-qualified-trial-envelope',reasons)
        self.assertNotIn('reference-power-active-charge-current-not-established',reasons)
        self.assertNotIn('reference-power-full-state-not-qualified',reasons)
        self.assertTrue(all(not s['admitted'] for s in result['stages']))

    def test_full_state_cannot_qualify_a_longer_or_non_usb_candidate(self):
        self.reference(['4230000 -500 240 2 1 1']*3,charger_log=True)
        for change in ({'auto_reset_seconds':45},{'lab_usb_report':False},
                       {'lab_usb_short':False},{'lab_usb_report':1}):
            self.save(self.image.with_suffix('.json'),{**self.meta,**change})
            self.save(self.plan_path,{**self.plan,**change})
            record={**self.record,'plan_sha256':q.digest(self.plan_path,65536),
                    'short_usb_trial':True,'fresh_voltage_reference_uv':[4230000,4230000]}
            self.save(self.receipt,record)
            result=self.decision()
            self.assertIn('reference-power-controller-state-requires-short-usb-trial',result['stages'][0]['blockers'])
            self.assertTrue(all(not s['admitted'] for s in result['stages']))

    def test_active_or_missing_reference_cannot_widen_current_voltage_from_fastboot(self):
        self.reference()
        path,record=self.maintenance('refresh-fastboot',1900000080)
        record['return_observation']['power']['voltage_mv']=4221
        self.save(path,record)
        states={i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
        self.assertEqual(states['power.baseline'],'passed')
        self.assertEqual(states['operation.clear'],'failed')

    def maintenance(self,action,at=1900000040):
        import reference_probe,rescue_observation
        directory=self.base/'maintenance'/self.unit;directory.mkdir(parents=True,exist_ok=True)
        stamp=lambda seconds:datetime.fromtimestamp(seconds,timezone.utc).isoformat()
        timeline={'schema':1,'physical_usb_port':'3-2.1','dropped_events':0,'provenance':'host-usb-topology',
                  'events':[{'elapsed_ms':0,'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'10'},
                            {'elapsed_ms':1000,'state':'absent'},
                            {'elapsed_ms':10000,'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'11'}]}
        observation={'unit_selector_sha256':self.unit,'rollback_sha256':self.bound.rollback_sha256,
                     'recorded_at':stamp(at+20),'partition_write_requested':False,'legacy_system_boot_requested':False,
                     'usb_timeline':timeline,'power':{'freshness_basis':'reference-restart-and-selected-usb-reenumeration',
                     'fresh_measurement_confirmed':True,'maximum_sample_age_seconds':60,'source':'fastboot-getvar',
                     'voltage_semantics':'cached-at-fastboot-initialization','voltage_mv':3900,'reported_soc_ok':True}}
        record={'schema':1,'kind':'ogen-reference-maintenance','state':'fastboot-return-observed',
                'session':('10' if action=='reference-recovery' else '20' if action=='physical-rescue' else '30')*16,
                'unit_selector_sha256':self.unit,'rollback_sha256':self.bound.rollback_sha256,
                'installation_journal':str(self.journal_path),'partition_write_requested':False,
                'legacy_system_boot_requested':False,'return_observation':observation,'recorded_at':stamp(at),
                'binding':asdict(self.bound),'maintenance_action':action,'usb_timeline':timeline}
        if action=='reference-recovery':
            record.update(command=['oem','reboot-recovery'],contract={'lk_sha256':q.LK_SHA256},
                          original_recovery_sha256=reference_probe.reference_package.RECOVERY_SHA)
        elif action=='physical-rescue':
            record.update(command=[],procedure=rescue_observation.PROCEDURE,
                          physical_report={'screen':'fastboot-before-reconnect','source':'operator-report',
                                           'hardware_authenticated':False,'recorded_at':stamp(at+20)},
                          reference_observation=self.record['reference_observation'],
                          reference_observation_sha256=self.record['reference_observation_sha256'])
        else:record['command']=['reboot-bootloader']
        path=directory/(record['session']+'.json');self.save(path,record)
        return path,record

    def test_reference_rescue_requires_executed_collector_inside_its_roundtrip(self):
        self.reference()
        path,record=self.maintenance('reference-recovery',1899999980)
        record['return_observation']['recorded_at']=datetime.fromtimestamp(1900000031,timezone.utc).isoformat()
        self.save(path,record)
        states={i['id']:i['status'] for i in self.decision(now=1900000040)['requirements']}
        self.assertEqual(states['rescue.independent'],'passed')
        record['return_observation']['recorded_at']=datetime.fromtimestamp(1899999999,timezone.utc).isoformat()
        self.save(path,record)
        states={i['id']:i['status'] for i in self.decision(now=1900000040)['requirements']}
        self.assertEqual(states['rescue.independent'],'failed')

    def test_late_reference_transcription_preserves_the_completed_roundtrip_and_physical_dates(self):
        directory=self.reference()
        path,record=self.maintenance('reference-recovery',1899999980)
        record['return_observation']['recorded_at']=datetime.fromtimestamp(1900000031,timezone.utc).isoformat()
        self.save(path,record)
        result_path=directory/'observation.result.json'
        result=json.loads(result_path.read_text())
        result['recorded_at']=datetime.fromtimestamp(1900000120,timezone.utc).isoformat()
        self.save(result_path,result)
        self.record['reference_observation_sha256']=q.digest(result_path,65536)
        self.save(self.receipt,self.record)
        execution_before=(directory/'execution.json').read_bytes()
        decision=self.decision(now=1900000130)
        states={i['id']:i['status'] for i in decision['requirements']}
        self.assertEqual(states['rescue.independent'],'passed')
        self.assertEqual(states['power.baseline'],'passed')
        self.assertEqual(states['restore.rehearsed'],'passed')
        facts={e.requirement:e for e in q.evaluate(self.request,self.root).evidence}
        self.assertEqual(facts['power.baseline'].observed_at,1900000000)
        self.assertEqual(facts['rescue.independent'].observed_at,1899999980)
        self.assertEqual((directory/'execution.json').read_bytes(),execution_before)
        stale={i['id']:i['status'] for i in self.decision(now=1900000000+86401)['requirements']}
        self.assertEqual(stale['power.baseline'],'stale-or-future')
        self.assertFalse(decision['installation_ready'])

    def test_late_transcription_cannot_promote_an_unresolved_execution(self):
        directory=self.reference()
        path,record=self.maintenance('reference-recovery',1899999980)
        record['return_observation']['recorded_at']=datetime.fromtimestamp(1900000031,timezone.utc).isoformat()
        self.save(path,record)
        execution_path=directory/'execution.json'
        execution=json.loads(execution_path.read_text())
        execution['state']='request-pending'
        self.save(execution_path,execution)
        result_path=directory/'observation.result.json'
        result=json.loads(result_path.read_text())
        result.update(recorded_at=datetime.fromtimestamp(1900000120,timezone.utc).isoformat(),
                      transport_state='request-pending',execution_sha256=q.digest(execution_path,65536))
        self.save(result_path,result)
        self.record['reference_observation_sha256']=q.digest(result_path,65536)
        self.save(self.receipt,self.record)
        self.assertIn('local-qualification-invalid',self.decision(now=1900000130)['stages'][0]['blockers'])

    def test_physical_rescue_needs_both_topology_and_operator_observation(self):
        self.reference();path,record=self.maintenance('physical-rescue')
        decision=lambda:{i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
        self.assertEqual(decision()['rescue.physical'],'passed')
        record['physical_report']['screen']='uncertain';self.save(path,record)
        self.assertEqual(decision()['rescue.physical'],'failed')
        record['physical_report']['screen']='fastboot-before-reconnect'
        record['usb_timeline']['events'][1]['state']='incomplete';self.save(path,record)
        self.assertEqual(decision()['rescue.physical'],'failed')

    def test_fresh_reserve_expires_from_restart_not_a_recent_getvar_or_claim(self):
        path,record=self.maintenance('refresh-fastboot',1900000080)
        states=lambda now:{i['id']:i['status'] for i in self.decision(now=now)['requirements']}
        self.assertEqual(states(1900000100)['operation.clear'],'passed')
        self.assertEqual(states(1900000201)['operation.clear'],'stale-or-future')
        record['return_observation']['power']['voltage_mv']=3699;self.save(path,record)
        self.assertEqual(states(1900000100)['operation.clear'],'failed')
        record['return_observation']['power']['voltage_mv']=3900
        record['usb_timeline']['events'][-1]['devnum']='10';self.save(path,record)
        self.assertEqual(states(1900000100)['operation.clear'],'failed')

    def test_latest_failed_maintenance_cannot_fall_back_to_an_older_success(self):
        path,record=self.maintenance('refresh-fastboot',1900000080)
        self.save(path.with_name(record['session']+'-usb.json'),
                  {'schema':1,'kind':'ogen-reference-recovery-usb-observation'})
        states={i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
        self.assertEqual(states['operation.clear'],'passed')
        later={**record,'session':'99'*16,'state':'command-uncertain',
               'recorded_at':datetime.fromtimestamp(1900000090,timezone.utc).isoformat()}
        self.save(path.parent/('99'*16+'.json'),later)
        states={i['id']:i['status'] for i in self.decision(now=1900000100)['requirements']}
        self.assertEqual(states['operation.clear'],'failed')

    def test_complete_short_trial_chain_never_admits_permanent_installation(self):
        self.reference()
        path,recovery=self.maintenance('reference-recovery',1899999980)
        recovery['return_observation']['recorded_at']=datetime.fromtimestamp(1900000031,timezone.utc).isoformat()
        self.save(path,recovery)
        self.maintenance('physical-rescue',1900000040)
        self.maintenance('refresh-fastboot',1900000080)
        identity={'schema':1,'kind':'ogen-t40-fastboot-identity','binding':asdict(self.bound),
                  'completed':True,'hardware_authenticated':False,'usb_port':'3-2.1','usb_ids':['0e8d','201c'],
                  'session':'44'*16,'observed_at':1900000000,
                  'getvars':{'version-bootloader':'selected-reference-lk','unlocked':'yes',
                             'partition-size:boot':'0x80','partition-size:recovery':'0x100','max-download-size':'0x1000'}}
        self.save(q.identity_path(self.root,self.unit),identity)
        decision=self.decision(now=1900000100)
        self.assertTrue(decision['stages'][0]['admitted']);self.assertTrue(decision['stages'][1]['admitted'])
        self.assertFalse(decision['stages'][2]['admitted']);self.assertFalse(decision['installation_ready'])
        self.assertIn('power.native-charge',decision['stages'][2]['blockers'])
        expired=self.decision(now=1900000201)
        self.assertFalse(expired['stages'][1]['admitted'])
        self.assertIn('operation.clear',expired['stages'][1]['blockers'])
        # Exercise the real generic artifact-directory boundary, not only the
        # board's pure decision. Raw records live outside qualification/.
        from device_support import lab_safety
        from types import SimpleNamespace
        with patch.dict(lab_safety.ADAPTERS,{q.DEVICE:SimpleNamespace(safety_evaluator=q.evaluate)}):
            real=lab_safety.report(q.DEVICE,'fixture-selected',self.image,self.returned,
                                   root=self.root,now=1900000100)
            self.assertTrue(real['stages'][1]['admitted'])
            self.assertFalse(real['installation_ready'])

    def test_changed_journal_during_checks_is_rejected(self):
        self.checks.side_effect = lambda *_args: self.save(self.journal_path, {**self.journal, 'boot_write_pending': True})
        self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])

    def test_private_scope_and_unbounded_lifetime_are_rejected(self):
        for key, value in [('system_volume_owned', True), ('storage_volume_probe', True),
                           ('return_to_fastboot', False), ('auto_reset_seconds', 900),
                           ('storage_write_probe', 0)]:
            with self.subTest(key=key):
                self.save(self.image.with_suffix('.json'), {**self.meta, key: value})
                self.assertIn('local-qualification-invalid', self.decision()['stages'][0]['blockers'])


if __name__ == '__main__':
    unittest.main()
