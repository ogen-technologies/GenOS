"""Durability, selection, bounded concurrency and replay, without USB hardware."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
import unittest
from unittest.mock import patch

from device_support import lab_campaign, lab_repository as repo, lab_workflow as flow
from device_support.lab_contracts import Observation, Task, dependency_binding, task_graph


class Workflow(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def task(self, key='collect', action='campaign.refresh', deps=(), serial='unit-a'):
        unit = repo.unit_selector(serial)
        path = lab_campaign.create('future-device', unit, root=self.root)
        return Task(key, action, deps, str(path.relative_to(self.root)), 'Complete inventory once')

    def create(self, *tasks):
        return flow.create(tasks, root=self.root)

    def test_graph_rejects_cycles_missing_dependencies_and_arbitrary_commands(self):
        for tasks in ((Task('a','operator.observe',('b',),reason='test'),),
                      (Task('a','operator.observe',('a',),reason='test'),),
                      (Task('a','shell.command',reason='test'),)):
            with self.assertRaises(ValueError): task_graph(tasks)

    def test_operator_never_qualifies_hardware_and_unblocks_only_dependants(self):
        path = self.create(Task('observe','operator.observe',reason='Read the displayed status'),
                           self.task(deps=('observe',)))
        calls = []
        flow.run(path, root=self.root, dispatcher=lambda *args: calls.append(args))
        self.assertEqual(calls, [])
        result = flow.execute_task(path,'observe',root=self.root,observation='Display visible')
        self.assertIs(result['hardware_qualified'], False)
        flow.run(path,root=self.root,dispatcher=lambda *args: calls.append(args))
        flow.run(path,root=self.root,dispatcher=lambda *args: calls.append(args))
        self.assertEqual(len(calls),1)
        self.assertTrue(flow.status(path,root=self.root)['complete'])
        with sqlite3.connect(path.parent.parent/'index.sqlite') as db:
            self.assertEqual(db.execute('SELECT complete FROM workflows').fetchone(), (1,))

    def test_lost_acknowledgement_never_replays_action(self):
        path = self.create(self.task())
        def crash(*_args): raise KeyboardInterrupt()
        with self.assertRaises(KeyboardInterrupt):
            flow.execute_task(path,'collect',root=self.root,dispatcher=crash)
        self.assertEqual(flow.status(path,root=self.root)['tasks'][0]['state'],'needs-reconciliation')
        calls=[]
        flow.run(path,root=self.root,dispatcher=lambda *args:calls.append(args))
        self.assertEqual(calls,[])

    def test_usb_needs_explicit_execution_and_exact_unit(self):
        path = self.create(self.task(action='campaign.collect'))
        for kwargs in ({}, {'device_actions':True},
                       {'device_actions':True,'serials':{repo.unit_selector('unit-a'):'unit-b'}}):
            with self.assertRaises(ValueError):
                flow.execute_task(path,'collect',root=self.root,**kwargs)
        self.assertFalse((path.parent/'tasks/collect/started.json').exists())

    def test_live_lease_and_global_capacity_are_not_stale_pid_claims(self):
        path=self.create(self.task()); entered=threading.Event(); leave=threading.Event()
        def hold(*_args): entered.set(); self.assertTrue(leave.wait(5))
        with ThreadPoolExecutor(max_workers=1) as pool:
            future=pool.submit(flow.execute_task,path,'collect',root=self.root,dispatcher=hold)
            try:
                self.assertTrue(entered.wait(5))
                self.assertEqual(flow.status(path,root=self.root)['tasks'][0]['state'],'running')
            finally: leave.set()
            future.result()
        with ExitStack() as locks:
            for _ in range(4): locks.enter_context(flow.slot(self.root,'offline'))
            with self.assertRaises(RuntimeError):
                with flow.slot(self.root,'offline'): self.fail('fifth slot acquired')

    def test_different_units_overlap_but_one_unit_is_serialized(self):
        tasks=[self.task('a',serial='a'),self.task('b',serial='b'),self.task('a2',serial='a')]
        path=self.create(*tasks); barrier=threading.Barrier(2); running=set(); lock=threading.Lock()
        def dispatch(task,*_args):
            unit=flow.selection(task,self.root)
            with lock:
                self.assertNotIn(unit,running); running.add(unit)
            if task.id in ('a','b'): barrier.wait(5)
            with lock: running.remove(unit)
        self.assertTrue(flow.run(path,root=self.root,dispatcher=dispatch)['complete'])

    def test_receipt_tampering_and_symlink_index_fail_closed(self):
        path=self.create(self.task())
        flow.run(path,root=self.root,dispatcher=lambda *_:None)
        start=path.parent/'tasks/collect/started.json'
        value=json.loads(start.read_text()); value['unit_sha256']='0'*64
        start.write_text(json.dumps(value))
        with self.assertRaises(ValueError): flow.status(path,root=self.root)
        index=path.parent.parent/'index.sqlite'; index.unlink(); index.symlink_to(self.root/'elsewhere')
        with self.assertRaises(ValueError): flow.rebuild_index(root=self.root)

    def test_analysis_does_not_refresh_measurement_and_component_scope_is_exact(self):
        Observation('a'*64,'b'*64,'c'*64,1,2,3,'observed').validate()
        with self.assertRaises(ValueError): Observation('a'*64,'b'*64,'c'*64,3,2,4,'observed').validate()
        a=dependency_binding({'parser':'a'*64},{'image':'b'*64})
        self.assertEqual(a,dependency_binding({'parser':'a'*64},{'image':'b'*64}))
        self.assertNotEqual(a,dependency_binding({'parser':'c'*64},{'image':'b'*64}))


if __name__=='__main__': unittest.main()
