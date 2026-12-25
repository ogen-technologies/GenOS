"""Reference collection cannot become a firmware installer or an implicit retry."""
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reference_probe as probe


class ReferenceExecution(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.stack = ExitStack(); self.addCleanup(self.stack.close)
        self.stack.enter_context(patch.object(probe.port, 'ROOT', self.root))
        self.unit = 'ab' * 32
        self.journal = Mock(path=self.root/'installation.json', data={'unit_selector_sha256': self.unit})
        self.plan = self.root/'reference'/'plan.json'; self.plan.parent.mkdir()
        self.data = b'exact previously validated collector container'
        self.description = {'session': 'cd'*16, 'package_sha256': hashlib.sha256(self.data).hexdigest()}
        self.stack.enter_context(patch.object(probe, 'validate', return_value=(self.journal,self.description,self.data)))
        self.stack.enter_context(patch.object(probe.shutil, 'which', return_value='/reviewed/adb'))
        self.port = self.stack.enter_context(patch.object(probe.lab_usb, 'selected_port', return_value='3-2.1'))
        self.transport = self.stack.enter_context(patch.object(probe, 'bounded'))
        self.execution = self.plan.parent/'execution.json'
        self.context_path = self.root/'state/devices/mt6763-tablet/maintenance'/self.unit/'pending.json'
        self.context_path.parent.mkdir(parents=True)
        self.context = {'kind':'ogen-reference-maintenance','schema':1,'unit_selector_sha256':self.unit,
            'installation_journal':str(self.journal.path),'command':list(probe.maintenance.COMMAND),
            'state':'awaiting-reference-observation','original_recovery_sha256':probe.reference_package.RECOVERY_SHA}
        self.context_path.write_text(json.dumps(self.context))

    def run_probe(self):
        return probe.run('selected', self.journal.path, self.plan)

    def test_bound_immutable_bytes_are_sent_once_after_durable_intent(self):
        opened = []
        def send(argv, *, maximum, seconds):
            self.assertEqual(argv[:3], ['/reviewed/adb','-s','selected'])
            if argv[3] == 'get-state':
                self.assertFalse(self.execution.exists())
                return {'status':'ok','data':b'sideload\n','returncode':0}
            self.assertEqual(argv[3], 'sideload')
            self.assertEqual((maximum, seconds),(65536,120))
            record = json.loads(self.execution.read_text())
            self.assertEqual(record['state'],'request-pending')
            self.assertFalse(record['firmware_partition_replacement_requested'])
            path = Path(argv[4]); opened.append(path)
            self.assertEqual(path.read_bytes(),self.data)
            with self.assertRaises(PermissionError):
                with path.open('r+b') as stream: stream.write(b'X')
            return {'status':'ok','data':b'Total xfer: 1.00x','returncode':0}
        self.transport.side_effect = send
        self.assertEqual(self.run_probe(),self.execution)
        record = json.loads(self.execution.read_text())
        self.assertEqual(record['state'],'awaiting-public-observation')
        self.assertFalse(record['charging_qualified'])
        self.assertFalse(record['public_results_observed'])
        self.assertTrue(record['reference_recovery_may_write_own_logs_and_boot_control'])
        self.assertFalse(opened[0].exists())
        with self.assertRaisesRegex(ValueError,'never retry'):
            self.run_probe()
        self.assertEqual(self.transport.call_count,2)

    def test_transport_failure_or_exception_retains_uncertainty_and_never_retries(self):
        for error in ({'status':'timeout','data':b'','returncode':None}, OSError('disconnected')):
            with self.subTest(error=error):
                self.execution.unlink(missing_ok=True); self.transport.reset_mock()
                self.transport.side_effect = [{'status':'ok','data':b'sideload','returncode':0},error]
                with self.assertRaises((RuntimeError,OSError)):
                    self.run_probe()
                self.assertEqual(json.loads(self.execution.read_text())['state'],'transport-uncertain')
                with self.assertRaisesRegex(ValueError,'never retry'):
                    self.run_probe()
                self.assertEqual(self.transport.call_count,2)

    def test_manual_recovery_reads_only_after_acknowledged_restoration(self):
        self.context_path.unlink()
        self.transport.side_effect=[{'status':'ok','data':b'sideload','returncode':0},
                                    {'status':'ok','data':b'complete','returncode':0}]
        with patch.object(probe.maintenance,'reservation') as restored:
            self.run_probe()
            restored.assert_called_once_with('selected',self.journal.path)
        record=json.loads(self.execution.read_text())
        self.assertEqual(record['recovery_entry'],'manual-after-acknowledged-restoration')
        self.assertFalse(record['charging_qualified'])
        self.assertFalse(record['firmware_partition_replacement_requested'])
        self.assertFalse(self.context_path.exists())

    def test_manual_recovery_cannot_override_an_unfinished_restoration(self):
        self.context_path.unlink()
        with patch.object(probe.maintenance,'reservation',side_effect=ValueError('restore pending')):
            with self.assertRaisesRegex(ValueError,'restore pending'):self.run_probe()
        self.transport.assert_not_called()
        self.assertFalse(self.execution.exists())

    def test_other_modes_cannot_receive_a_package(self):
        for mode in (b'device', b'unauthorized', b'recovery', b'fastboot'):
            self.transport.return_value = {'status':'ok','data':mode,'returncode':0}
            self.transport.side_effect = None
            with self.assertRaisesRegex(RuntimeError,'Apply update'):
                self.run_probe()
            self.assertFalse(self.execution.exists())
            self.assertEqual(self.transport.call_args.args[0][-1],'get-state')

    def test_changed_physical_port_cannot_receive_a_package(self):
        self.port.side_effect = ['3-2.1','3-2.2']
        self.transport.return_value = {'status':'ok','data':b'sideload','returncode':0}
        with self.assertRaisesRegex(RuntimeError,'port changed'):
            self.run_probe()
        self.transport.assert_called_once()
        self.assertFalse(self.execution.exists())

    def test_foreign_uncertain_or_changed_recovery_context_cannot_touch_usb(self):
        for field,value in (('state','command-uncertain'),('unit_selector_sha256','ef'*32),
                            ('command',['flash','recovery']),('original_recovery_sha256','00'*32),
                            ('installation_journal','foreign.json')):
            with self.subTest(field=field):
                self.context_path.write_text(json.dumps({**self.context,field:value}))
                with self.assertRaisesRegex(ValueError,'preserved Recovery'):
                    self.run_probe()
        self.transport.assert_not_called(); self.port.assert_not_called()

    def test_sealed_buffer_is_closed_even_when_transport_raises(self):
        path = None
        with self.assertRaisesRegex(RuntimeError,'abort'):
            with probe.sealed_source(self.data) as path:
                self.assertEqual(path.read_bytes(), self.data)
                raise RuntimeError('abort')
        self.assertFalse(path.exists())


class ReferencePlan(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name);self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.stack.enter_context(patch.object(probe.port,'ROOT',self.root))
        self.directory=self.root/'state/devices/mt6763-tablet/reference-probes/session'
        self.directory.mkdir(parents=True);self.path=self.directory/'plan.json'
        self.journal=Mock(path=self.root/'installation.json',data={'unit_selector_sha256':'ab'*32,
                                                                 'plan':{'snapshot':str(self.root)}})
        boot=self.root/'boot.img';boot.write_bytes(b'known return')
        self.rollback={'image':str(boot),'sha256':hashlib.sha256(boot.read_bytes()).hexdigest()}
        self.stack.enter_context(patch.object(probe.maintenance,'reservation',return_value=(self.journal,self.rollback)))
        self.stack.enter_context(patch.object(probe,'sources',return_value='cd'*32))
        self.stack.enter_context(patch.object(probe.reference_package,'reference_key',return_value=(123,3)))
        self.package=self.directory/'reference-observation.zip';self.package.write_bytes(b'exact signed content')
        self.plan={'schema':1,'kind':probe.KIND,'device':'mt6763-tablet','session':'ef'*16,
            'unit_sha256':'ab'*32,'journal':str(self.journal.path),'rollback':self.rollback,
            'source_sha256':'cd'*32,'collector_storage_write_allowed':False,'automatic_reboot_allowed':False,
            'native_ogen_driver':False,'process_deadline_seconds':45,'boot_bytes':len(boot.read_bytes()),
            'reference_recovery_sha256':probe.reference_package.RECOVERY_SHA,
            'package':str(self.package),'package_sha256':hashlib.sha256(self.package.read_bytes()).hexdigest(),
            'collector_sha256':hashlib.sha256(b'collector').hexdigest(),'boot_sha256':self.rollback['sha256']}
        manifest={k:v for k,v in self.plan.items() if k not in ('journal','rollback','package','package_sha256')}
        self.verify=self.stack.enter_context(patch.object(probe.reference_package,'verify',return_value=(b'collector',manifest)))
        self.checks=self.stack.enter_context(patch.object(probe,'checks'))
        self.preflight=self.stack.enter_context(patch.object(probe,'partition_preflight'))

    def validate(self,plan):
        self.path.write_text(json.dumps(plan))
        return probe.validate('selected',self.journal.path,self.path)

    def test_plan_rechecks_exact_owned_bytes_and_returns_verified_content_not_mutable_path(self):
        _,plan,data=self.validate(self.plan)
        self.assertEqual(data,b'exact signed content')
        self.checks.assert_called_once_with(b'collector',b'known return',self.plan['session'],'baseline')
        self.preflight.assert_called_once_with(self.root)
        self.package.write_bytes(b'replaced')
        self.assertEqual(data,b'exact signed content')
        with self.assertRaisesRegex(ValueError,'Package changed'): self.validate(self.plan)

    def test_foreign_unit_stale_code_wrong_session_or_weakened_guards_are_rejected(self):
        for field,value in (('unit_sha256','00'*32),('source_sha256','00'*32),('session','foreign'),
                            ('collector_storage_write_allowed',True),('automatic_reboot_allowed',True),
                            ('native_ogen_driver',True),('process_deadline_seconds',450),
                            ('schema',True),('reference_recovery_sha256','00'*32)):
            with self.subTest(field=field),self.assertRaisesRegex(ValueError,'Exact current'):
                self.validate({**self.plan,field:value})
        self.verify.assert_not_called();self.checks.assert_not_called()

    def test_manifest_and_owned_boot_mismatch_are_rejected(self):
        self.verify.return_value=(b'collector',{'session':'wrong'})
        with self.assertRaisesRegex(ValueError,'manifest changed'): self.validate(self.plan)
        self.checks.assert_not_called()

    def test_charger_profile_is_bound_to_the_manifest_and_driver_oracle(self):
        plan={**self.plan,'profile':'charger-readback','charger_report_schema':2}
        with self.assertRaisesRegex(ValueError,'manifest changed'):self.validate(plan)
        manifest={k:v for k,v in plan.items() if k not in ('journal','rollback','package','package_sha256')}
        self.verify.return_value=(b'collector',manifest)
        with patch.object(probe.charger_access_check,'run') as oracle:
            self.validate(plan)
            oracle.assert_called_once_with(self.root)
        self.checks.assert_called_once_with(b'collector',b'known return',plan['session'],'charger-readback')
        with self.assertRaisesRegex(ValueError,'Unknown reference profile'):
            self.validate({**plan,'profile':'register-write'})

    def test_log_profile_has_no_selector_authority_and_requires_its_exact_model(self):
        plan={**self.plan,'profile':'charger-log','charger_log_schema':2,'process_deadline_seconds':75}
        manifest={k:v for k,v in plan.items() if k not in ('journal','rollback','package','package_sha256')}
        self.verify.return_value=(b'collector',manifest)
        with patch.object(probe.charger_access_check,'log_contract') as model, \
                patch.object(probe.charger_access_check,'run') as selector:
            self.validate(plan)
            model.assert_called_once_with(self.root);selector.assert_not_called()
        for altered in ({**plan,'charger_report_schema':2},{**plan,'charger_log_schema':True},
                        {**plan,'charger_log_schema':1},
                        {**self.plan,'charger_log_schema':1}):
            with self.assertRaisesRegex(ValueError,'Exact charger report schema'):self.validate(altered)
        for altered in ({**plan,'process_deadline_seconds':45},
                        {**plan,'process_deadline_seconds':76},
                        {**self.plan,'process_deadline_seconds':75}):
            with self.assertRaisesRegex(ValueError,'Exact current'):self.validate(altered)
        full={**plan,'charger_log_schema':3}
        manifest={k:v for k,v in full.items()if k not in ('journal','rollback','package','package_sha256')}
        self.verify.return_value=(b'collector',manifest)
        with patch.object(probe.charger_access_check,'log_contract')as model, \
                patch.object(probe.charger_access_check,'run')as selector:
            self.validate(full)
            model.assert_called_once_with(self.root);selector.assert_not_called()


if __name__ == '__main__': unittest.main()
