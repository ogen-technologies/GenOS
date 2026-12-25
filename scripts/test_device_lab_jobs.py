"""A lost workbench/child acknowledgement is not a repeatable hardware failure."""
from pathlib import Path
import sys,tempfile,unittest
from types import SimpleNamespace
from unittest.mock import patch
from device_support import lab_jobs as jobs,lab_repository as repo
from device_support import recovery_trial


class DurableJobs(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name)
        self.path=jobs.prepare(self.root,self.root/'state/device-lab/workbench/example','inventory',
            [sys.executable,str(self.root/'tools/device-lab/main.py'),'inspect'],'example-unit')
        repo.save(self.root,self.root/'devices/mt6763-tablet/probe.json',{
            'schema':1,'device':'mt6763-tablet','stock_boot_sha256':'a'*64,
            'recovery_trial':{'stock_sha256':'b'*64}})

    def write_job(self, name='write'):
        return jobs.prepare(self.root,self.root/'state/device-lab/workbench'/name,'probe-test',
            [sys.executable,str(self.root/'tools/device-lab/main.py'),'probe','--kind','test'],'example-unit')

    def owner(self, name='write', **fields):
        path=self.root/'state/devices/mt6763-tablet/trials'/name/'session.json'
        value={'schema':1,'device':'mt6763-tablet','unit_selector_sha256':repo.unit_selector('example-unit'),
               'kind':'recovery-native-diagnostic','phase':'restored_and_verified','restore_pending':False,
               'original_sha256':'b'*64,'boot_sha256':'a'*64,'recovery_sha256':'b'*64,'events':[],**fields}
        repo.save(self.root,path,value,replace=path.exists())
        return path

    def publish(self, path, owner):
        with patch.dict(jobs.os.environ,{'OGEN_LAB_JOB':str(path)}):
            jobs.publish_progress(owner,'observed',root=self.root)

    def test_completed_child_survives_a_new_workbench_projection_and_never_replays(self):
        with patch.object(jobs.subprocess,'run',return_value=SimpleNamespace(returncode=0)) as run:
            jobs.execute(self.path,root=self.root)
            with self.assertRaises(ValueError):jobs.execute(self.path,root=self.root)
        run.assert_called_once();projection=jobs.projection(self.root,self.path)
        self.assertEqual(projection['phase'],'completed');self.assertFalse(projection['running'])
        self.assertEqual(jobs.latest(self.root,repo.unit_selector('example-unit')),self.path)

    def test_uncertain_child_does_not_write_a_false_completion(self):
        with patch.object(jobs.subprocess,'run',side_effect=KeyboardInterrupt()):
            with self.assertRaises(KeyboardInterrupt):jobs.execute(self.path,root=self.root)
        self.assertFalse((self.path.parent/'outcome.json').exists())
        self.assertEqual(jobs.projection(self.root,self.path)['phase'],'needs-reconciliation')

    def test_structured_progress_follows_owner_without_log_parsing(self):
        owner=self.owner('example',phase='recovery_requested',restore_pending=True,
            events=[{'phase':'recovery_requested','at':'2026-11-13T00:00:00Z'}])
        self.publish(self.path,owner)
        self.assertEqual(jobs.projection(self.root,self.path)['owner_progress']['phase'],'recovery_requested')
        self.owner('example',phase='restoring_boot',restore_pending=True)
        self.assertEqual(jobs.projection(self.root,self.path)['owner_progress']['phase'],'restoring_boot')

    def test_refresh_cannot_hide_an_unresolved_job_and_read_only_reconcile_never_replays(self):
        newer=jobs.prepare(self.root,self.root/'state/device-lab/workbench/later','inventory',
            [sys.executable,str(self.root/'tools/device-lab/main.py'),'inspect'],'example-unit')
        with patch.object(jobs.subprocess,'run',return_value=SimpleNamespace(returncode=0)):
            jobs.execute(newer,root=self.root)
        self.assertEqual(jobs.latest(self.root,repo.unit_selector('example-unit')),self.path)
        with patch.object(jobs.subprocess,'run') as run:
            receipt=jobs.reconcile(self.path,root=self.root)
            run.assert_not_called()
        self.assertFalse(receipt['hardware_qualified'])
        self.assertEqual(jobs.latest(self.root,repo.unit_selector('example-unit')),newer)

    def test_busy_slot_is_known_not_dispatched_not_uncertain(self):
        with patch.object(jobs,'slot',side_effect=RuntimeError('busy')),patch.object(jobs.subprocess,'run') as run:
            self.assertEqual(jobs.execute(self.path,root=self.root),2)
            run.assert_not_called()
        self.assertFalse((self.path.parent/'started.json').exists())
        self.assertEqual(jobs.projection(self.root,self.path)['phase'],'failed')

    def test_supervisor_failure_before_dispatch_can_be_closed_and_never_replayed(self):
        path=jobs.prepare(self.root,self.root/'state/device-lab/workbench/not-started','probe-test',
            [sys.executable,str(self.root/'tools/device-lab/main.py'),'probe','--kind','test'],'example-unit')
        self.assertEqual(jobs.reconcile(path,root=self.root)['outcome'],'not-dispatched')
        with patch.object(jobs.subprocess,'run') as run:
            with self.assertRaises(ValueError):jobs.execute(path,root=self.root)
            run.assert_not_called()

    def test_write_job_requires_its_completed_owner_restore(self):
        path=self.write_job()
        owner=self.owner(phase='restoring',restore_pending=True)
        self.publish(path,owner)
        with self.assertRaises(ValueError):jobs.reconcile(path,root=self.root)
        self.owner()
        self.assertEqual(jobs.reconcile(path,root=self.root)['outcome'],'owner-restored-result-unknown')
        self.assertEqual(jobs.projection(self.root,path)['phase'],'reconciled')

    def test_boot_preview_restoration_is_decoded_by_its_bsp_and_archived(self):
        path=self.write_job()
        owner=self.owner(kind='normal-boot-native-preview',original_sha256='a'*64,
                         artifact_kind='native-core-preview',boot_path='boot')
        self.publish(path,owner)
        with patch.object(jobs.subprocess,'run') as run:
            receipt=jobs.reconcile(path,root=self.root)
            run.assert_not_called()
        self.assertFalse(receipt['hardware_qualified'])
        self.assertEqual(len(receipt['owners']),1)
        # Later edits to the live journal do not rewrite the archived decision.
        self.owner(phase='another-event')
        self.assertEqual(jobs.projection(self.root,path)['phase'],'reconciled')
        archived=repo.verify_reference(self.root,receipt['owners'][0])
        archived.write_text('{}')
        with self.assertRaises(ValueError):jobs.projection(self.root,path)

    def test_owner_cannot_be_replaced_by_a_successful_other_trial_or_unit(self):
        path=self.write_job()
        pending=self.owner(phase='restoring',restore_pending=True)
        self.publish(path,pending)
        another=self.owner('another')
        with self.assertRaises(ValueError):self.publish(path,another)
        self.owner(unit_selector_sha256=repo.unit_selector('another-unit'))
        with self.assertRaises(ValueError):jobs.reconcile(path,root=self.root)

    def test_owner_restore_flag_does_not_replace_exact_readback(self):
        path=self.write_job()
        owner=self.owner(recovery_sha256='c'*64)
        self.publish(path,owner)
        with self.assertRaises(ValueError):jobs.reconcile(path,root=self.root)

    def test_recovery_resume_requires_matching_bounded_lineage(self):
        path=self.write_job()
        owner=self.owner(phase='restored_after_resume',resolved_by='state/devices/mt6763-tablet/trials/resume/session.json')
        resumed=self.owner('resume',kind='recovery-original-restore',resumes=str(owner))
        self.publish(path,owner)
        receipt=jobs.reconcile(path,root=self.root)
        self.assertEqual(len(receipt['owners']),2)
        other_job=self.write_job('other')
        self.publish(other_job,owner)
        self.owner('resume',kind='recovery-original-restore',resumes=str(resumed))
        with self.assertRaises(ValueError):jobs.reconcile(other_job,root=self.root)

    def test_binding_survives_lost_projection_and_requires_no_hardware_replay(self):
        path=self.write_job()
        owner=self.owner()
        self.publish(path,owner)
        (path.parent/'progress.json').unlink()
        self.assertEqual(jobs.reconcile(path,root=self.root)['outcome'],'owner-restored-result-unknown')

    def test_reconciliation_excludes_an_active_operation_on_the_same_unit(self):
        path=self.write_job()
        self.publish(path,self.owner())
        resource=self.root/'state/device-lab/workflows/resources'/(repo.unit_selector('example-unit')+'.lock')
        with repo.locked(self.root,resource):
            with self.assertRaises(RuntimeError):jobs.reconcile(path,root=self.root)
        self.assertFalse((path.parent/'reconciled.json').exists())

    def test_command_cannot_disguise_a_write_as_inventory_or_collection(self):
        for action,argv in (
                ('inventory',['probe','--kind','normal-boot']),
                ('campaign-collect',['campaign','run','--step','native']),
                ('campaign-collect',['campaign','run','--step','collect','--step','native']),
                ('probe-test',['probe','--kind','test','--serial','another-unit'])):
            with self.subTest(action=action,argv=argv),self.assertRaises(ValueError):
                jobs.prepare(self.root,self.root/'state/device-lab/workbench/disguised',action,
                    [sys.executable,str(self.root/'tools/device-lab/main.py'),*argv],'example-unit')
        self.assertFalse((self.root/'state/device-lab/workbench/disguised/job.json').exists())

    def test_real_journal_publishes_unit_bound_progress_and_rejects_foreign_resume(self):
        path=self.write_job()
        with patch.object(recovery_trial,'ROOT',self.root),patch.dict(jobs.os.environ,{'OGEN_LAB_JOB':str(path)}):
            journal=recovery_trial.Journal('mt6763-tablet','recovery-native-diagnostic','example-unit')
            journal.event('restored_and_verified',original_sha256='b'*64,
                          boot_sha256='a'*64,recovery_sha256='b'*64,restore_pending=False)
            with self.assertRaises(ValueError):
                recovery_trial.Journal.open(journal.path,'mt6763-tablet','other-unit')
        self.assertEqual(jobs.bound_owner(self.root,path)[0],journal.path)
        self.assertEqual(jobs.reconcile(path,root=self.root)['outcome'],'owner-restored-result-unknown')

    def test_unsupported_owner_is_not_closed_even_with_success_looking_fields(self):
        path=self.write_job()
        self.publish(path,self.owner(kind='future-unreviewed-owner'))
        with self.assertRaises(ValueError):jobs.reconcile(path,root=self.root)
        self.assertFalse((path.parent/'reconciled.json').exists())

    def test_observed_owner_obligations_take_precedence_over_read_only_classification(self):
        owner=self.owner(phase='restoring',restore_pending=True)
        self.publish(self.path,owner)
        with self.assertRaises(ValueError):jobs.reconcile(self.path,root=self.root)
        self.owner()
        self.assertEqual(jobs.reconcile(self.path,root=self.root)['outcome'],'owner-restored-result-unknown')


if __name__=='__main__':unittest.main()
