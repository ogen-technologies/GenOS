"""Qualification failures must block operations, not merely color a dashboard."""
from dataclasses import replace
from argparse import Namespace
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab_safety, lab_qualification
from device_support.safety import Binding, Evidence, Qualification, REQUIREMENTS, assess


class SafetyPolicy(unittest.TestCase):
    def setUp(self):
        self.now = 1900000000
        self.binding = Binding('future-board', 'ab'*32, 'cd'*32, 'ef'*32, '12'*32, '34'*32)
        self.evidence = tuple(Evidence(r.id, self.binding, True, r.source, self.now,
                                      '12'*16, 'report.json', '56'*32) for r in REQUIREMENTS)

    def decision(self, evidence=None, **kwargs):
        return assess(self.binding, self.evidence if evidence is None else evidence,
                      now=self.now, verify_artifact=lambda _e: True, **kwargs)

    def test_all_stages_and_dependencies_are_required_before_installation(self):
        self.assertTrue(self.decision()['installation_ready'])
        for requirement in REQUIREMENTS:
            evidence = tuple(e for e in self.evidence if e.requirement != requirement.id)
            stages = self.decision(evidence)['stages']
            with self.subTest(missing=requirement.id):
                self.assertEqual([s['admitted'] for s in stages],
                                 [index < requirement.stage for index in range(3)])

    def test_old_pass_never_masks_failure_duplicate_or_unresolved_operation(self):
        self.assertFalse(self.decision(blockers=('restore-pending',))['installation_ready'])
        for passed in (False, None, 1, 'true'):
            evidence = (replace(self.evidence[0], passed=passed), *self.evidence[1:])
            self.assertFalse(self.decision(evidence)['installation_ready'])
        for duplicate in (self.evidence[0], replace(self.evidence[0], passed=False)):
            self.assertFalse(self.decision((*self.evidence, duplicate))['installation_ready'])

    def test_bounded_advisories_neither_grant_evidence_nor_mask_blockers(self):
        note=('sensor-accuracy-unknown',)
        result=self.decision(advisories=note)
        self.assertTrue(result['installation_ready'])
        self.assertEqual(result['advisories'],list(note))
        for evidence,blockers in (((),()),(self.evidence,('power-unstable',))):
            result=self.decision(evidence,blockers=blockers,advisories=note)
            self.assertFalse(result['installation_ready'])
        for invalid in (['unknown'],('bad note',),('x'*97,),('x',)*33,(None,)):
            with self.assertRaises(ValueError):self.decision(advisories=invalid)

    def test_wrong_unit_firmware_or_board_contract_invalidates_every_receipt(self):
        for key in ('device', 'unit_sha256', 'firmware_sha256', 'contract_sha256', 'policy'):
            value = 'another-board' if key == 'device' else '99'*32
            evidence = tuple(replace(e, binding=replace(self.binding, **{key:value})) for e in self.evidence)
            self.assertTrue(all(i['status'] == 'wrong-binding' for i in self.decision(evidence)['requirements']))

    def test_image_or_rollback_change_keeps_unit_facts_but_revokes_relevant_proofs(self):
        for key, invalid_scopes in (('image_sha256', ('image','transition')),
                                     ('rollback_sha256', ('rollback','transition'))):
            evidence = tuple(replace(e, binding=replace(self.binding, **{key:'99'*32})) for e in self.evidence)
            result = self.decision(evidence)
            for item in result['requirements']:
                self.assertEqual(item['status'], 'wrong-binding' if item['scope'] in invalid_scopes else 'passed')
        binding = replace(self.binding, rollback_sha256=None)
        result = assess(binding, tuple(replace(e,binding=binding) for e in self.evidence),
                        now=self.now, verify_artifact=lambda _e: True)
        self.assertFalse(result['stages'][1]['admitted'])

    def test_builds_snapshots_visual_ack_and_unknown_sources_cannot_prove_charging(self):
        for source in ('host', 'visual', 'fastboot-okay', 'percentage', 'unknown'):
            evidence = tuple(replace(e, source=source) if e.requirement == 'power.native-charge' else e for e in self.evidence)
            self.assertFalse(self.decision(evidence)['installation_ready'])

    def test_expiry_future_clock_and_malformed_session_are_rejected(self):
        for item in REQUIREMENTS:
            for stamp in (self.now-item.max_age-1, self.now+1, True):
                evidence = tuple(replace(e, observed_at=stamp) if e.requirement == item.id else e for e in self.evidence)
                self.assertFalse(self.decision(evidence)['installation_ready'])
        for session in ('', '1'*31, 'not-a-session'):
            self.assertFalse(self.decision((replace(self.evidence[0],session=session), *self.evidence[1:]))['installation_ready'])
        with self.assertRaises(ValueError): self.decision(self.evidence*7)
        with self.assertRaises(ValueError): self.decision((replace(self.evidence[0],requirement='made.up'),))


class SafetyHost(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.image = self.root/'image'; self.image.write_bytes(b'candidate')
        self.rollback = self.root/'rollback'; self.rollback.write_bytes(b'known return')
        self.unit = hashlib.sha256(b'selected').hexdigest()
        self.binding = Binding('future-board', self.unit, 'ab'*32, 'cd'*32,
                               lab_safety.digest(self.image,128), lab_safety.digest(self.rollback,128))
        self.directory = self.root/'state/devices/future-board/qualification'/self.unit
        self.directory.mkdir(parents=True)
        self.artifact = self.directory/'measurement.json'; self.artifact.write_text('{"fixture":"measured"}')
        self.now = 1900000000
        self.evidence = tuple(Evidence(r.id,self.binding,True,r.source,self.now,'12'*16,
                                      str(self.artifact), lab_safety.digest(self.artifact,128)) for r in REQUIREMENTS)
        self.qualification = Qualification(self.binding,self.evidence)
        self.adapter = Namespace(safety_evaluator=lambda _request,_root:self.qualification)
        p = patch.dict(lab_safety.ADAPTERS, {'future-board':self.adapter}); p.start();self.addCleanup(p.stop)

    def report(self):
        return lab_safety.report('future-board','selected',self.image,self.rollback,root=self.root,now=self.now)

    def test_registered_verifier_and_exact_artifacts_are_required(self):
        self.assertTrue(self.report()['installation_ready'])
        self.artifact.write_text('changed')
        self.assertTrue(all(i['status']=='artifact-unavailable-or-changed' for i in self.report()['requirements']))
        self.assertNotIn('selected', json.dumps(self.report()))

    def test_host_preserves_evaluator_advisories_without_promoting_them(self):
        self.qualification=replace(self.qualification,advisories=('sensor-accuracy-unknown',))
        self.assertEqual(self.report()['advisories'],['sensor-accuracy-unknown'])
        self.qualification=replace(self.qualification,evidence=())
        self.assertFalse(self.report()['installation_ready'])

    def test_foreign_path_symlink_missing_artifact_and_oversize_are_rejected(self):
        outside=self.root/'other-unit'; outside.write_bytes(self.artifact.read_bytes())
        link=self.directory/'link'; link.symlink_to(outside)
        for path in (outside, link, self.directory/'missing'):
            self.qualification=Qualification(self.binding,tuple(replace(e,artifact=str(path)) for e in self.evidence))
            self.assertFalse(self.report()['installation_ready'])
        self.qualification=Qualification(self.binding,self.evidence)
        self.artifact.write_bytes(b'0'*(1024**2+1))
        self.assertFalse(self.report()['installation_ready'])

    def test_foreign_evaluator_and_candidate_modified_during_evaluation_are_rejected(self):
        self.qualification=replace(self.qualification,binding=replace(self.binding,unit_sha256='99'*32))
        with self.assertRaises(ValueError):self.report()
        self.qualification=Qualification(self.binding,self.evidence)
        def changing(_request,_root):
            self.image.write_bytes(b'changed')
            return self.qualification
        self.adapter.safety_evaluator=changing
        with self.assertRaisesRegex(ValueError,'changed'):self.report()

    def test_unknown_board_fails_closed_without_usb_or_file_reads(self):
        for device in ('unregistered-phone',):
            with patch.object(lab_safety,'digest') as read:
                result=lab_safety.report(device,'selected',self.image,root=self.root,now=self.now)
                self.assertFalse(result['installation_ready']); read.assert_not_called()
                with self.assertRaises(lab_safety.AdmissionError):
                    lab_safety.require(device,'selected','permanent',self.image,root=self.root)

    def test_registered_research_board_without_local_receipt_still_refuses_before_usb(self):
        with patch('subprocess.run', side_effect=AssertionError('No process or USB allowed')):
            result = lab_safety.report('mt6763-tablet', 'selected', self.image, self.rollback, root=self.root)
        self.assertFalse(result['installation_ready'])
        self.assertIn('local-qualification-not-collected', result['stages'][0]['blockers'])
        self.assertNotIn('qualification-adapter-unavailable', result['stages'][0]['blockers'])
        self.assertTrue(all(item['status'] == 'missing' for item in result['requirements']))

    def test_new_failures_and_missing_selection_are_not_silently_reused(self):
        self.qualification=replace(self.qualification,blockers=('power-unstable',))
        self.assertFalse(self.report()['installation_ready'])
        result=lab_safety.report('future-board',root=self.root,now=self.now)
        self.assertFalse(result['installation_ready'])
        with self.assertRaises(ValueError):lab_safety.require('future-board','selected','force',self.image)

    def test_missing_candidate_is_an_admission_failure_before_execution(self):
        self.image.unlink()
        with self.assertRaisesRegex(lab_safety.AdmissionError, 'write-trial'):
            lab_safety.require('future-board', 'selected', 'write-trial', self.image, root=self.root)

    def test_local_collector_dispatch_is_fixed_and_does_not_imply_hardware_admission(self):
        args = Namespace(device='mt6763-tablet', serial='selected',
                         journal=Path('/tmp/journal'), plan=Path('/tmp/plan'))
        command = lab_qualification.command(args)
        self.assertTrue(command[1].endswith('/devices/mt6763-tablet/qualification.py'))
        self.assertEqual(command[2:], ['--serial', 'selected', '--journal', '/tmp/journal', '--plan', '/tmp/plan'])
        args.reference_observation=Path('/tmp/observed.result.json')
        self.assertEqual(lab_qualification.command(args)[-2:],
                         ['--reference-observation','/tmp/observed.result.json'])
        args.device = 'unregistered-phone'
        with self.assertRaises(ValueError): lab_qualification.command(args)


if __name__=='__main__':unittest.main()
