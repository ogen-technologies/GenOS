from contextlib import ExitStack
from copy import deepcopy
from datetime import datetime, timezone
import json
from pathlib import Path
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import rescue_observation as rescue
from device_support.fastboot import FastbootError


class PhysicalRescue(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name);self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.unit='ab'*32;self.boot='cd'*32
        self.j=SimpleNamespace(path=self.root/'state/devices/mt6763-tablet/session.json',
                               data={'unit_selector_sha256':self.unit})
        base=self.j.path.parent;base.mkdir(parents=True)
        self.reference=base/'observation.result.json';self.reference.write_text('{}')
        self.stack.enter_context(patch.object(rescue.maintenance.install.port,'ROOT',self.root))
        self.stack.enter_context(patch.object(rescue.maintenance,'reservation',return_value=(self.j,{'sha256':self.boot})))
        self.stack.enter_context(patch.object(rescue.q,'contract',return_value=({}, {}, '12'*32,'34'*32)))
        self.reference_validate=self.stack.enter_context(patch.object(rescue.reference_evidence,'validate',return_value={
            'power.baseline':True,'restore.rehearsed':True,'observed_at':int(time.time())}))
        self.transport=Mock()
        self.record={'schema':1,'kind':'ogen-reference-maintenance','device':'mt6763-tablet',
                     'unit_selector_sha256':self.unit,'rollback_sha256':self.boot,
                     'recorded_at':datetime.now(timezone.utc).isoformat(),
                     'partition_write_requested':False,'legacy_system_boot_requested':False,
                     'power':{'probe_admitted':True}}
        self.inspect=self.stack.enter_context(patch.object(rescue.maintenance,'inspect_connected',
            side_effect=lambda *_args:(self.j,self.transport,deepcopy(self.record))))
        self.stack.enter_context(patch.object(rescue.lab_usb,'selected_port',return_value='3-2.1'))
        self.stack.enter_context(patch.object(rescue.time,'sleep'))
        self.clock=0
        def tick():self.clock+=1;return self.clock
        self.stack.enter_context(patch.object(rescue.time,'monotonic',side_effect=tick))
        self.pending=base/'maintenance'/self.unit/'pending.json'

    @staticmethod
    def sample(timeline,ms):
        states=({'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'10'},
                {'state':'absent'},
                {'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'11'})
        value=states[min(len(timeline.events),2)]
        if timeline.last==value:return False
        timeline.last=dict(value);timeline.events.append({'elapsed_ms':ms,**value});return True

    def watch(self):
        with patch.object(rescue.lab_usb.PortTimeline,'sample',self.sample):
            return rescue.watch('selected',self.j.path,self.reference)

    def confirm(self,screen,devnum='11'):
        def stable(timeline,ms):
            state={'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':devnum}
            if timeline.last==state:return False
            timeline.last=state;timeline.events.append({'elapsed_ms':ms,**state});return True
        with patch.object(rescue.lab_usb.PortTimeline,'sample',stable):
            return rescue.confirm('selected',self.j.path,screen)

    def test_observer_cannot_reboot_or_write_and_waits_for_the_physical_report(self):
        self.assertEqual(self.watch(),self.pending)
        self.assertEqual(self.reference_validate.call_args.kwargs,{'reference_baseline_only':True})
        record=json.loads(self.pending.read_text())
        self.assertEqual(record['state'],'awaiting-physical-report')
        self.assertNotIn('physical_report',record)
        self.transport.run.assert_not_called()
        outcome=self.confirm('fastboot-before-reconnect')
        self.assertFalse(self.pending.exists())
        value=json.loads(outcome.read_text())
        self.assertEqual(value['physical_report']['screen'],'fastboot-before-reconnect')
        self.assertEqual(value['command'],[]);self.transport.run.assert_not_called()

    def test_pending_or_unknown_reserve_refuses_before_observation(self):
        self.record['power']['probe_admitted']=False
        with self.assertRaises(ValueError):self.watch()
        self.assertFalse(self.pending.exists());self.transport.run.assert_not_called()
        self.pending.parent.mkdir(parents=True,exist_ok=True);self.pending.write_text('{}')
        self.inspect.reset_mock()
        with self.assertRaises(ValueError):self.watch()
        self.inspect.assert_not_called()

    def test_lost_return_is_uncertain_and_operator_cannot_promote_it(self):
        def absent(timeline,ms):
            if not timeline.events:return self.sample(timeline,ms)
            if timeline.last=={'state':'absent'}:return False
            timeline.last={'state':'absent'};timeline.events.append({'elapsed_ms':ms,'state':'absent'});return True
        with patch.object(rescue.lab_usb.PortTimeline,'sample',absent):
            with self.assertRaisesRegex(RuntimeError,'180 seconds'):rescue.watch('selected',self.j.path,self.reference)
        self.assertEqual(json.loads(self.pending.read_text())['state'],'physical-observation-uncertain')
        with self.assertRaises(ValueError):rescue.confirm('selected',self.j.path,'fastboot-before-reconnect')
        self.assertTrue(self.pending.exists());self.transport.run.assert_not_called()
        path=self.confirm('uncertain')
        self.assertEqual(json.loads(path.read_text())['physical_report']['screen'],'uncertain')

    def test_read_only_identity_failure_resumes_on_the_same_enumeration(self):
        self.inspect.side_effect=[(self.j,self.transport,deepcopy(self.record)),FastbootError('unknown command')]
        with self.assertRaises(FastbootError):self.watch()
        before=self.pending.read_bytes()
        self.inspect.side_effect=lambda *_args:(self.j,self.transport,deepcopy(self.record))
        with self.assertRaisesRegex(ValueError,'enumeration changed'):
            self.confirm('fastboot-before-reconnect',devnum='12')
        path=self.confirm('fastboot-before-reconnect')
        record=json.loads(path.read_text())
        self.assertEqual(Path(record['original_observation']).read_bytes(),before)
        self.assertEqual(record['error']['type'],'FastbootError')
        self.assertEqual(record['physical_report']['screen'],'fastboot-before-reconnect')
        self.assertIn('confirmation_binding',record);self.transport.run.assert_not_called()

    def test_only_reviewed_old_observer_contract_can_be_revalidated(self):
        from dataclasses import replace
        from device_support.safety import Binding
        current=Binding('mt6763-tablet',self.unit,'12'*32,'34'*32,self.boot,self.boot)
        reviewed=replace(current,contract_sha256=rescue.V1_OBSERVER_CONTRACT)
        self.assertTrue(rescue.compatible_observer(reviewed,current))
        self.assertFalse(rescue.compatible_observer(replace(reviewed,unit_sha256='99'*32),current))
        self.assertFalse(rescue.compatible_observer(replace(reviewed,contract_sha256='99'*32),current))

    def test_topology_requires_departure_new_enumeration_and_bounded_monotonic_time(self):
        self.watch();record=json.loads(self.pending.read_text());timeline=record['usb_timeline']
        self.assertTrue(rescue.timeline_valid(timeline,180000))
        variants=[]
        for field,value in (('dropped_events',1),('events',timeline['events'][:1])):
            variants.append({**timeline,field:value})
        for change in ({'elapsed_ms':-1},{'elapsed_ms':180001},{'devnum':'10'},{'idProduct':'2000'}):
            events=deepcopy(timeline['events']);events[-1].update(change);variants.append({**timeline,'events':events})
        for value in variants:
            with self.subTest(value=value):self.assertFalse(rescue.timeline_valid(value,180000))


if __name__=='__main__':unittest.main()
