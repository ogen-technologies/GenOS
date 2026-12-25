"""Permanent dossiers reuse host evidence without inheriting trial permits."""
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import installation_check
import qualification as q
import test_qualification as fixtures


class UpdateQualification(unittest.TestCase):
    def setUp(self):
        self.f=fixtures.LocalQualification()
        self.f.setUp()
        self.addCleanup(self.f.doCleanups)
        f=self.f
        f.return_meta.update(ownership={'installation_id':'same-volume'},
                             ownership_descriptor_sha256='42'*32)
        f.save(f.returned.with_suffix('.json'),f.return_meta)
        f.meta={**f.return_meta,'schema':1,'device':q.DEVICE,
                'kind':'native-core-installation','sha256':f.bound.image_sha256,
                'uses_shared_kernel':True,'boot_path':'boot','auto_reset_seconds':None,
                'normal_boot_probe':False,'native_graphics_enabled':True,
                'resident_charge_enabled':True,'recovery_guard_enabled':True}
        f.plan={k:v for k,v in f.plan.items() if k not in (
            'rollback','auto_reset_seconds','block_device_available','lab_usb_report','lab_usb_short')}
        f.plan.update(kind=q.UPDATE_KIND,previous=f.rollback,graphics_backend='mali-g71',
                      system_volume_owned=True,data_reset_allowed=False,device_mutations=False,
                      required_admission='permanent',installation_admitted=False)
        self.save()
        p=patch.object(installation_check,'require_receipt',return_value=f.meta)
        self.checked=p.start();self.addCleanup(p.stop)

    def save(self):
        f=self.f
        f.save(f.image.with_suffix('.json'),f.meta)
        f.save(f.plan_path,f.plan)
        f.record.update(plan_sha256=q.digest(f.plan_path,65536),
                        rollback_metadata_sha256=q.digest(f.returned.with_suffix('.json'),65536))
        f.save(f.receipt,f.record)

    def test_permanent_scope_replays_only_its_host_facts_without_processes(self):
        f=self.f
        with patch('subprocess.Popen',side_effect=AssertionError('No process in evaluator')):
            result=f.decision()
        self.assertEqual({r['id'] for r in result['requirements'] if r['status']=='passed'},set(q.UPDATE_FACTS))
        self.assertFalse(result['installation_ready'])
        self.assertTrue(all(r['status']=='missing' for r in result['requirements'] if r['source']=='hardware'))
        self.assertEqual(next(r['status'] for r in result['requirements'] if r['id']=='probe.contained'),'missing')
        self.checked.assert_called_once_with(f.base/'checks.json',f.image,f.snapshot,f.snapshot/'lk.img')
        f.checks.assert_not_called()

    def test_wrong_ownership_trial_modes_and_backend_are_rejected(self):
        for field,value in (
            ('ownership',{'installation_id':'another-volume'}),
            ('ownership_descriptor_sha256','00'*32),('installation_mode','enrollment'),
            ('auto_reset_seconds',45),('runtime_trial_probe',True),('lab_usb_report',True),
            ('native_graphics_enabled',False),('resident_charge_enabled',False),
            ('recovery_guard_enabled',False),('persistent_installation',1)):
            with self.subTest(field=field):
                before=dict(self.f.meta)
                self.f.meta[field]=value;self.save()
                self.assertIn('local-qualification-invalid',self.f.decision()['stages'][0]['blockers'])
                self.f.meta=before
        self.save()

    def test_changed_scope_previous_image_or_claimed_permit_cannot_pass(self):
        for field,value in (('previous',{**self.f.rollback,'sha256':'00'*32}),
            ('data_reset_allowed',True),('required_admission','write-trial'),
            ('installation_admitted',True),('system_volume_owned',1),('graphics_backend','auto')):
            with self.subTest(field=field):
                before=dict(self.f.plan)
                self.f.plan[field]=value;self.save()
                self.assertIn('local-qualification-invalid',self.f.decision()['stages'][0]['blockers'])
                self.f.plan=before
        self.save()

    def test_live_journal_and_exact_update_checks_are_required(self):
        f=self.f
        for event in ({'boot_write_pending':True},{'usb_boot_policy':{'pending':True}},
                      {'phase':'update_needs_resume'}, {'current_ogen_boot':{'sha256':'00'*32}}):
            with self.subTest(event=event):
                f.save(f.journal_path,{**f.journal,**event})
                self.assertIn('local-qualification-invalid',f.decision()['stages'][0]['blockers'])
        f.save(f.journal_path,f.journal)
        self.checked.side_effect=ValueError('exact check binding changed')
        self.assertIn('local-qualification-invalid',f.decision()['stages'][0]['blockers'])

    def test_no_hardware_inheritance_from_extra_receipt_fields(self):
        self.f.record.update(runtime_verified=True,independent_watchdog_return_verified=True,
                             installation_admitted=True,native_soak=True)
        self.save()
        result=self.f.decision()
        self.assertTrue(all(r['status']=='missing' for r in result['requirements'] if r['source']=='hardware'))

    def test_reference_full_state_is_a_unit_baseline_not_native_power_or_a_trial_envelope(self):
        f=self.f
        f.reference(['4230000 -500 240 2 1 1']*3,charger_log=True)
        result=f.decision()
        states={r['id']:r['status'] for r in result['requirements']}
        self.assertEqual(states['power.baseline'],'passed')
        self.assertEqual(states['restore.rehearsed'],'passed')
        self.assertIn('reference-baseline-does-not-qualify-native-power',result['advisories'])
        self.assertTrue(all(states[k]=='missing' for k in ('power.native-charge','power.protection','native.soak')))
        self.assertTrue(all(not stage['admitted'] for stage in result['stages']))
        from reference_evidence import power_review
        record=json.loads((f.base/'reference-probes/selected/observation.result.json').read_text())
        self.assertIsNone(power_review(record['result'],reference_baseline_only=True)['fresh_voltage_reference_uv'])


class InstallationReceipt(unittest.TestCase):
    def test_replay_binds_factory_inputs_native_sources_and_exact_check_set(self):
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);image=root/'ogen.img';image.write_bytes(b'image')
            (root/'owned-prefix.img').write_bytes(b'prefix')
            (root/'ownership.bin').write_bytes(b'descriptor')
            meta={'installation_mode':'standalone','native_source_binding':'42'*32}
            image.with_suffix('.json').write_text(json.dumps(meta))
            binding={'exact':'inputs'}
            report={'schema':1,'kind':'ogen-installation-image-check-batch',
                    'device':q.DEVICE,'all_checks_passed':True,'input_stability_verified':True,
                    'device_mutations':False,'checked_binding':binding,
                    'owned_inputs':installation_check.owned_inputs(image),
                    'native_source_binding':meta['native_source_binding'],
                    'checks':[{'id':name,'passed':True} for name in installation_check.expected(meta)]}
            output=root/'checks.json'
            output.write_text(json.dumps(report))
            with patch.object(installation_check.lab_checks,'bindings',return_value=binding),\
                    patch.object(installation_check.installation_image,'native_binding',return_value='42'*32) as native,\
                    patch('subprocess.Popen',side_effect=AssertionError('Admission cannot launch helpers')):
                def replay():return installation_check.require_receipt(output,image,root,root/'lk')
                self.assertEqual(replay(),meta)
                native.return_value='00'*32
                with self.assertRaises(ValueError):replay()
                native.return_value='42'*32
                for name in ('ownership.bin','owned-prefix.img'):
                    path=root/name;data=path.read_bytes();path.write_bytes(data+b'changed')
                    with self.assertRaises(ValueError):replay()
                    path.write_bytes(data)
                for changed in ([],[{'id':'pretend','passed':True}],report['checks']+[report['checks'][0]]):
                    output.write_text(json.dumps({**report,'checks':changed}))
                    with self.assertRaises(ValueError):replay()
                output.write_text('[]')
                with self.assertRaises(ValueError):replay()
