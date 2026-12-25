"""Resumption, unit isolation and admission order without touching hardware."""
from argparse import Namespace
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab_campaign as campaigns, lab_repository as repo
from device_support import lab, lab_owned_probe, lab_qualification, lab_workbench, lab_safety, lab_maintenance
from device_support.discovery import bundle
from device_support.discovery.coverage import DOMAINS
from test_discovery import survey, metadata_fixture


class Campaigns(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name);self.unit=repo.unit_selector('selected-unit')

    def create(self,**kwargs):
        return campaigns.create('future-phone',self.unit,root=self.root,**kwargs)

    def read(self,path):
        return campaigns.open_campaign(path,self.root)[1]

    def operation(self,path,state='running',step='prepare',**extra):
        value=self.read(path)
        value['operation']={'id':'a'*32,'state':state,'step':step,**extra}
        repo.save(self.root,path,value,replace=True)

    def test_unknown_device_keeps_all_domains_and_never_runs_tools_on_read(self):
        captured=survey(self.root)
        with patch.object(subprocess,'run') as run,patch.object(subprocess,'Popen') as popen:
            path=self.create(survey=captured)
            report=campaigns.refresh(path,root=self.root)
            campaigns.latest_report('future-phone',self.unit,root=self.root)
            run.assert_not_called();popen.assert_not_called()
        self.assertEqual(len(report['inventory']['domains']),13)
        tests=[t for d in report['inventory']['domains'] for t in d['native_tests']]
        self.assertEqual({t['id'] for t in tests},{domain+'.'+name for domain,_,_,native in DOMAINS for name in native})
        self.assertTrue(all(not t['hardware_passed'] for t in tests))
        self.assertFalse(report['goal_complete']);self.assertFalse(report['deployment_authorized'])
        self.assertEqual(report['inventory']['hardware_claims']['architecture']['value'],'aarch64')
        self.assertIsNone(campaigns.latest_report('future-phone','b'*64,root=self.root))
        self.assertEqual(report['inventory']['captures'][0]['association'],'operator-selected-existing-capture')

    def test_snapshot_is_immutable_and_changed_capture_cannot_be_replayed(self):
        captured=survey(self.root);path=self.create(survey=captured)
        old=self.read(path)['latest_report']
        manifest=captured/'manifest.json';manifest.chmod(0o600);manifest.write_text('{}')
        with self.assertRaises(ValueError):campaigns.refresh(path,root=self.root)
        self.assertEqual(self.read(path)['latest_report'],old)
        self.assertEqual(repo.object_at(self.root,repo.verify_reference(self.root,old))['summary']['domains'],13)

    def test_conflicting_hardware_never_becomes_a_merged_valid_profile(self):
        a=survey(self.root/'a');b=survey(self.root/'b',metadata=metadata_fixture(board='different'))
        path=self.create(survey=a);report=campaigns.attach(path,root=self.root,survey=b)
        self.assertTrue(report['inventory']['identity_conflicts'])
        self.assertTrue(all(d['collection_status']=='unavailable' for d in report['inventory']['domains']))
        self.assertIn('review-identity',[a['id'] for a in report['next_actions']])

    def test_chronological_merge_does_not_replace_newer_fields_with_old_capture(self):
        old=survey(self.root/'old');new=survey(self.root/'new')
        path=self.create(survey=new);report=campaigns.attach(path,root=self.root,survey=old)
        self.assertEqual([c['manifest']['path'] for c in report['inventory']['captures']],
                         [str((p/'manifest.json').relative_to(self.root)) for p in (old,new)])
        identity=next(d for d in report['inventory']['domains'] if d['id']=='identity')
        architecture=next(p for p in identity['probes'] if p['id']=='architecture')
        self.assertEqual(architecture['capture_sha256'],repo.reference(self.root,new/'manifest.json')['sha256'])

    def test_crash_after_report_publish_preserves_orphan_and_resumes(self):
        path=self.create();repo.save(self.root,path.parent/'reports/0002.json',{'orphan':True})
        campaigns.refresh(path,root=self.root)
        self.assertEqual(self.read(path)['revision'],3)
        self.assertTrue(repo.object_at(self.root,path.parent/'reports/0002.json')['orphan'])

    def test_unfinished_or_uncertain_native_action_cannot_change_inputs_or_retry(self):
        path=self.create()
        for state in ('running','needs-reconciliation'):
            self.operation(path,state,step='native',native_call_started_at='2026-01-01T00:00:00Z')
            report=campaigns.refresh(path,root=self.root)
            self.assertEqual([a['id'] for a in report['next_actions']],['reconcile'])
            for step in ('collect','prepare','native'):
                with self.assertRaisesRegex(ValueError,'reconcile'):
                    campaigns.execute(path,step,root=self.root,serial='selected-unit')
            with self.assertRaises(ValueError):campaigns.attach(path,root=self.root)
            with self.assertRaises(ValueError):campaigns.reconcile(path,root=self.root)

    def test_offline_interruption_is_reconciled_without_usb(self):
        path=self.create();self.operation(path)
        with patch.object(subprocess,'run') as run:
            campaigns.reconcile(path,root=self.root);run.assert_not_called()
        self.assertEqual(self.read(path)['operation']['state'],'reconciled')

    def test_wrong_unit_and_full_capture_budget_reject_before_collector(self):
        path=self.create()
        with patch.object(lab,'run') as run:
            with self.assertRaises(ValueError):campaigns.execute(path,'collect',root=self.root,serial='wrong')
            with patch.object(campaigns,'MAX_CAPTURES',0):
                with self.assertRaisesRegex(ValueError,'budget'):
                    campaigns.execute(path,'collect',root=self.root,serial='selected-unit')
            run.assert_not_called()

    def test_grouped_collection_uses_existing_reader_once_and_attaches_result(self):
        path=self.create()
        def capture(args):
            self.assertEqual(args.serial,'selected-unit')
            self.assertEqual(args.transport,'auto')
            survey(args.output)
        with patch.object(lab,'run',side_effect=capture) as run:
            result=campaigns.execute(path,'collect',root=self.root,serial='selected-unit')
        self.assertEqual(run.call_count,1)
        self.assertEqual(result['inventory']['captures'][0]['association'],'selected-usb-transaction')
        self.assertEqual(self.read(path)['operation']['state'],'completed')

    def board(self):
        journal=self.root/'journal.json'
        if not journal.exists():repo.save(self.root,journal,{'phase':'restored'})
        return {'candidate':{'session':'a'*32,'image':{'sha256':'b'*64},'checks_status':'current',
                             'journal':str(self.root/'journal.json'),'kind':'test','automatic_report':True,
                             'verification':{'image':str(self.root/'image.bin')},
                             'rollback_image':str(self.root/'rollback.bin'),
                             'measurements':[]},
                'measurements':[],'observed_attempts':['old'],'issues':[],'restoration_pending':False,
                'maintenance_pending':None,'native_return_restored':True,'current_attempt':'new',
                'remaining_driver_work':[]}

    def test_reconcile_requires_new_exact_attempt_and_completed_return(self):
        operation={'previous_attempts':['old']};b=self.board()
        row={'attempt':'old','session':'a'*32,'image_sha256':'b'*64}
        for change in ({}, {'attempt':'new','session':'c'*32}, {'attempt':'new','image_sha256':'c'*64}):
            b['measurements']=[{**row,**change}]
            with self.assertRaises(ValueError):campaigns.require_native_outcome(operation,b)
        b['measurements']=[{**row,'attempt':'new'}]
        campaigns.require_native_outcome(operation,b)
        b['restoration_pending']=True
        with self.assertRaises(ValueError):campaigns.require_native_outcome(operation,b)

    def test_an_exact_success_advances_work_without_repeating_its_native_campaign(self):
        board=self.board();candidate=board['candidate'];candidate['measurements']=['native-scenes']
        board['measurements']=[{'id':'native-scenes','session':candidate['session'],
                                'image_sha256':candidate['image']['sha256'],'status':'observed-pass'}]
        inventory={'captures':[{}],'identity_conflicts':[]}
        actions=campaigns.actions({},board,inventory)
        self.assertNotIn('native',[a['id']for a in actions])
        self.assertIn('advance-driver-or-system-qualification',[a['id']for a in actions])
        for change in ({'status':'observed-failure'},{'status':'unresolved-newer-attempt'},
                       {'session':'f'*32},{'image_sha256':'f'*64}):
            original=board['measurements'][0]
            board['measurements']=[{**original,**change}]
            self.assertIn('native',[a['id']for a in campaigns.actions({},board,inventory)])
            board['measurements']=[original]

    def test_native_admission_precedes_runner_and_failure_does_not_trigger_retry(self):
        plan=repo.save(self.root,'plan.json',{'test':True})
        path=self.create();value=self.read(path);value['plan']=repo.reference(self.root,plan)
        repo.save(self.root,path,value,replace=True)
        adapter=Namespace(qualification_flows={'owned-probe'})
        with patch.object(campaigns,'board_state',return_value=self.board()), \
             patch.object(campaigns,'ADAPTERS',{'future-phone':adapter}), \
             patch.object(lab_qualification,'run',side_effect=ValueError('admission failed')), \
             patch.object(lab_owned_probe,'run') as native:
            with self.assertRaisesRegex(ValueError,'admission failed'):
                campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            native.assert_not_called()
        self.assertEqual(self.read(path)['operation']['state'],'failed')
        with patch.object(campaigns,'board_state',return_value=self.board()), \
             patch.object(campaigns,'ADAPTERS',{'future-phone':adapter}), \
             patch.object(lab_qualification,'run') as qualification, \
             patch.object(lab_safety,'require') as admission, \
             patch.object(lab_owned_probe,'run',side_effect=RuntimeError('lost USB')) as native:
            with self.assertRaisesRegex(RuntimeError,'lost USB'):
                campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            qualification.assert_called_once();admission.assert_called_once();native.assert_called_once()
            with self.assertRaises(ValueError):campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            native.assert_called_once()
        self.assertEqual(self.read(path)['operation']['state'],'needs-reconciliation')

    def test_admission_failure_after_collection_never_dispatches_or_needs_reconciliation(self):
        plan=repo.save(self.root,'plan.json',{'test':True})
        path=self.create();value=self.read(path);value['plan']=repo.reference(self.root,plan)
        repo.save(self.root,path,value,replace=True)
        with patch.object(campaigns,'board_state',return_value=self.board()), \
             patch.object(campaigns,'ADAPTERS',{'future-phone':Namespace(qualification_flows={'owned-probe'})}), \
             patch.object(lab_qualification,'run'), \
             patch.object(lab_safety,'require',side_effect=lab_safety.AdmissionError('missing identity')), \
             patch.object(lab_owned_probe,'run') as native:
            with self.assertRaisesRegex(ValueError,'missing identity'):
                campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            native.assert_not_called()
        operation=self.read(path)['operation']
        self.assertEqual(operation['state'],'failed')
        self.assertNotIn('native_call_started_at',operation)

    def test_registered_read_only_identity_precedes_admission_and_never_retries(self):
        plan=repo.save(self.root,'plan.json',{'test':True})
        path=self.create();value=self.read(path);value['plan']=repo.reference(self.root,plan)
        repo.save(self.root,path,value,replace=True)
        adapter=Namespace(qualification_flows={'owned-probe'},refresh_identity_before_native=True)
        calls=[]
        def identity(args):
            self.assertEqual(args.maintenance_action,'identify')
            self.assertEqual(args.serial,'selected-unit')
            self.assertEqual(args.journal,self.root/'journal.json')
            calls.append('identity')
        def qualification(args):
            calls.append('qualification')
            raise ValueError('remaining admission is required')
        with patch.object(campaigns,'board_state',return_value=self.board()), \
             patch.object(campaigns,'ADAPTERS',{'future-phone':adapter}), \
             patch.object(lab_maintenance,'run',side_effect=identity) as observe, \
             patch.object(lab_qualification,'run',side_effect=qualification) as collect, \
             patch.object(lab_owned_probe,'run') as native:
            campaigns.refresh(path,root=self.root)
            observe.assert_not_called()
            with self.assertRaisesRegex(ValueError,'remaining admission'):
                campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            self.assertEqual(calls,['identity','qualification'])
            native.assert_not_called()
            operation=self.read(path)['operation']
            self.assertIn('identity_preflight_finished_at',operation)
            self.assertNotIn('native_call_started_at',operation)
            observe.reset_mock();collect.reset_mock()
            observe.side_effect=ValueError('identity changed')
            with self.assertRaisesRegex(ValueError,'identity changed'):
                campaigns.execute(path,'native',root=self.root,serial='selected-unit')
            observe.assert_called_once();collect.assert_not_called();native.assert_not_called()

    def test_proven_rejection_requires_terminated_outcome_selected_unit_and_no_live_runner(self):
        from device_support.operation import usb_lease
        path=self.create()
        self.operation(path,'needs-reconciliation',step='native',
                       native_call_started_at='2026-01-01T00:00:00Z')
        board=self.board();board['rejected_before_dispatch']={'kind':'reviewed-board-proof'}
        with patch.object(campaigns,'board_state',return_value=board), \
             patch.object(subprocess,'run') as run:
            with self.assertRaises(ValueError):campaigns.reconcile(path,root=self.root)
            with self.assertRaises(ValueError):campaigns.reconcile(path,root=self.root,serial='wrong')
            with self.assertRaises(OSError):campaigns.reconcile(path,root=self.root,serial='selected-unit')
            folder=path.parent/'operations'/('a'*32)
            repo.directory(self.root,folder)
            repo.save(self.root,folder/'outcome.json',self.read(path)['operation'])
            with usb_lease('selected-unit',self.root,purpose='installation'):
                with self.assertRaises(RuntimeError):
                    campaigns.reconcile(path,root=self.root,serial='selected-unit')
            campaigns.reconcile(path,root=self.root,serial='selected-unit')
            run.assert_not_called()
        self.assertEqual(self.read(path)['operation']['reconciliation'],'rejected-before-device-write')

    def test_workbench_offline_command_has_no_usb_and_no_browser_native_action(self):
        path=self.create()
        work=lab_workbench.Workbench(lab_workbench.Settings('future-phone','selected-unit'))
        with patch.object(lab_workbench,'ROOT',self.root),patch.object(lab_workbench,'select') as select:
            command,_=work.command('campaign-refresh')
            self.assertIn('refresh',command);self.assertIn(str(path),command);select.assert_not_called()
            with self.assertRaises(ValueError):work.command('campaign-native')

    def test_restored_missing_report_reconciliation_requires_readback_lock_and_ended_child(self):
        from device_support.operation import usb_lease
        path=self.create()
        self.operation(path,'needs-reconciliation',step='native',
                       native_call_started_at='2026-01-01T00:00:00Z')
        reference=repo.save(self.root,'reference.json',{'fixture':'subsequent exact readback'})
        board=self.board();board['restored_without_report']={'kind':'reviewed-readback','native_result_verified':False}
        with patch.object(campaigns,'board_state',return_value=board), \
                patch.object(subprocess,'run') as run,patch.object(subprocess,'Popen') as process:
            with self.assertRaises(ValueError):campaigns.reconcile(path,root=self.root,reference=reference)
            with self.assertRaises(OSError):
                campaigns.reconcile(path,root=self.root,reference=reference,serial='selected-unit')
            folder=path.parent/'operations'/('a'*32)
            repo.save(self.root,folder/'outcome.json',self.read(path)['operation'])
            with usb_lease('selected-unit',self.root,purpose='installation'),self.assertRaises(RuntimeError):
                campaigns.reconcile(path,root=self.root,reference=reference,serial='selected-unit')
            with self.assertRaises(ValueError):campaigns.reconcile(path,root=self.root,serial='selected-unit')
            campaigns.reconcile(path,root=self.root,reference=reference,serial='selected-unit')
            run.assert_not_called();process.assert_not_called()
        value=self.read(path)
        self.assertEqual(value['operation']['state'],'reconciled')
        self.assertEqual(value['operation']['reconciliation'],'restored-without-native-report')
        self.assertEqual(value['reference_observation'],repo.reference(self.root,reference))
        self.assertFalse(value['operation']['restoration_evidence']['native_result_verified'])
