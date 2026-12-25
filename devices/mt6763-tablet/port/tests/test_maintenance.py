"""Recovery requests preserve the exact restored OGEN and never retry writes."""
from argparse import Namespace
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
import itertools

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import maintenance
from device_support import lab_maintenance
from device_support.fastboot import FastbootError


class Maintenance(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.stack = ExitStack(); self.addCleanup(self.stack.close)
        self.stack.enter_context(patch.object(maintenance.install.port, 'ROOT', self.root))
        self.journal = Mock(path=self.root / 'installation.json', data={
            'phase': maintenance.owned_probe.HELD, 'boot_write_pending': False,
            'unit_selector_sha256': 'ab' * 32, 'usb_boot_policy': {'pending': False},
            'plan': {'snapshot': str(self.root), 'bootloader': str(self.root / 'lk.img')}})
        self.stack.enter_context(patch.object(maintenance.install.InstallJournal, 'open', return_value=self.journal))
        self.stack.enter_context(patch.object(maintenance.install, 'require_reservation'))
        self.stack.enter_context(patch.object(maintenance.owned_probe, 'current', return_value=(self.journal, {'sha256': 'cd' * 32})))
        self.stack.enter_context(patch.object(maintenance.install.core_preview, 'contract', return_value=Namespace(recovery_partition_bytes=4096)))
        self.original = self.root / 'recovery.img'; self.original.write_bytes(b'exact reference')
        (self.root / 'lk.img').write_bytes(b'exact LK')
        self.stack.enter_context(patch.object(maintenance, 'original_recovery', return_value=self.original))
        self.contract = self.stack.enter_context(patch.object(maintenance.maintenance_check, 'run', return_value={'passed': True}))
        self.transport = Mock()
        self.transport.present.return_value = True
        self.transport.getvar.return_value = '1'
        self.stack.enter_context(patch.object(maintenance.install, 'transport', return_value=self.transport))
        self.stack.enter_context(patch.object(maintenance.install, 'require_geometry', return_value={}))
        self.stack.enter_context(patch.object(maintenance.probe_power, 'observe', return_value={'probe_admitted': False, 'voltage_mv': 3557}))
        self.pending = self.root / 'state/devices/mt6763-tablet/maintenance' / ('ab' * 32) / 'pending.json'

    def test_reference_request_records_intent_before_exact_command_and_does_not_flash(self):
        def send(args, timeout):
            self.assertEqual(args, ['oem', 'reboot-recovery'])
            self.assertEqual(timeout, 15)
            self.assertEqual(json.loads(self.pending.read_text())['state'], 'request-pending')
            return subprocess.CompletedProcess(args, 0, '', 'OKAY\nFinished.')
        self.transport.run.side_effect = send
        path = maintenance.reference_recovery('selected', self.journal.path)
        record = json.loads(path.read_text())
        self.assertEqual(record['state'], 'awaiting-reference-observation')
        self.assertFalse(record['charging_qualified'])
        self.assertFalse(record['recovery_observed'])
        self.assertFalse(record['partition_write_requested'])
        self.transport.run.assert_called_once()
        self.journal.event.assert_not_called()
        with self.assertRaisesRegex(ValueError, 'already exists'):
            maintenance.reference_recovery('selected', self.journal.path)
        self.assertEqual(self.transport.run.call_count, 1)

    def test_rejected_and_lost_responses_remain_uncertain_without_retry(self):
        for response in ('rejected', 'timeout'):
            with self.subTest(response=response):
                if self.pending.exists(): self.pending.unlink()
                self.transport.run.reset_mock()
                self.transport.run.side_effect = (subprocess.TimeoutExpired('fastboot', 15)
                    if response == 'timeout' else None)
                self.transport.run.return_value = subprocess.CompletedProcess([], 0, '', 'FAILED (remote: no recovery)')
                with self.assertRaises((FastbootError, subprocess.TimeoutExpired)):
                    maintenance.reference_recovery('selected', self.journal.path)
                self.assertEqual(json.loads(self.pending.read_text())['state'], 'command-uncertain')
                self.transport.run.assert_called_once()

    def test_exit_zero_without_explicit_acknowledgement_is_not_success(self):
        for reply in ('Finished.', 'unknown command\nOKAY'):
            with self.subTest(reply=reply):
                if self.pending.exists(): self.pending.unlink()
                self.transport.run.return_value = subprocess.CompletedProcess([], 0, '', reply)
                with self.assertRaisesRegex(RuntimeError, 'acknowledgement'):
                    maintenance.reference_recovery('selected', self.journal.path)
                self.assertEqual(json.loads(self.pending.read_text())['state'], 'command-uncertain')

    def test_existing_pending_restore_or_policy_cannot_reboot(self):
        for field, value in (('phase', 'owned_probe_restore_pending'),
                             ('boot_write_pending', True), ('usb_boot_policy', {'pending': True})):
            with self.subTest(field=field), patch.dict(self.journal.data, {field: value}):
                with self.assertRaisesRegex(ValueError, 'Complete the reserved'):
                    maintenance.reference_recovery('selected', self.journal.path)
        self.transport.present.assert_not_called()
        self.transport.run.assert_not_called()

    def test_changed_oracle_or_missing_reference_cannot_touch_transport(self):
        self.contract.side_effect = ValueError('changed firmware')
        with self.assertRaisesRegex(ValueError, 'changed firmware'):
            maintenance.reference_recovery('selected', self.journal.path)
        self.transport.present.assert_not_called()
        self.assertFalse(self.pending.exists())

    def test_inspection_is_read_only_and_cannot_qualify_charging(self):
        result = maintenance.inspect('selected', self.journal.path)
        self.assertEqual(result['power']['voltage_mv'], 3557)
        self.assertFalse(result['charging_qualified'])
        self.transport.run.assert_not_called()
        self.journal.event.assert_not_called()
        self.assertFalse(self.pending.exists())

    def test_observed_installed_boot_can_enter_read_only_maintenance_without_restoration(self):
        self.journal.data.update(phase='installation_observed',installation_complete=True,
                                 permanent_ui_observed=True)
        self.assertEqual(maintenance.inspect('selected',self.journal.path)['power']['voltage_mv'],3557)
        self.transport.run.assert_not_called()
        self.journal.event.assert_not_called()
        for key in ('installation_complete','permanent_ui_observed'):
            with self.subTest(key=key),patch.dict(self.journal.data,{key:False}):
                with self.assertRaisesRegex(ValueError,'Observe the installed'):
                    maintenance.inspect('selected',self.journal.path)
        self.transport.run.assert_not_called()

    def identity_fixture(self):
        import qualification
        profile = {'bootloader_version': 'reference-lk', 'boot_partition_bytes': 4096,
                   'recovery_trial': {'partition_bytes': 4096}, 'maximum_transfer_bytes': 8192}
        self.stack.enter_context(patch.object(qualification, 'contract',
            return_value=(profile, {}, 'ef'*32, '12'*32)))
        port = self.stack.enter_context(patch.object(maintenance.lab_usb, 'selected_port', return_value='3-2.1'))
        timeline = self.stack.enter_context(patch.object(maintenance.lab_usb, 'PortTimeline'))
        timeline.return_value.result.return_value = {'events':[{'elapsed_ms':0,'state':'attached',
                                                               'idVendor':'0e8d','idProduct':'201c','devnum':'2'}]}
        raw = {'version-bootloader':'reference-lk','unlocked':'yes','partition-size:boot':'0x1000',
               'partition-size:recovery':'0x1000','max-download-size':'0x2000'}
        self.transport.getvar.side_effect = raw.__getitem__
        return qualification.identity_path(self.root, 'ab'*32), port

    def test_identity_capture_keeps_raw_fields_and_never_reboots_or_flashes(self):
        path, _ = self.identity_fixture()
        self.assertEqual(maintenance.identify('selected', self.journal.path), path)
        record = json.loads(path.read_text())
        self.assertTrue(record['completed'])
        self.assertEqual(record['getvars']['version-bootloader'], 'reference-lk')
        self.assertFalse(record['hardware_authenticated'])
        self.transport.run.assert_not_called()
        self.assertEqual(self.transport.getvar.call_count, 5)

    def test_failed_identity_refresh_replaces_old_success_without_inventing_observations(self):
        path, _ = self.identity_fixture()
        maintenance.identify('selected', self.journal.path)
        self.transport.getvar.side_effect = RuntimeError('disconnected')
        with self.assertRaisesRegex(RuntimeError, 'disconnected'):
            maintenance.identify('selected', self.journal.path)
        self.assertFalse(json.loads(path.read_text())['completed'])
        self.transport.run.assert_not_called()

    def test_identity_port_change_rejects_the_whole_observation(self):
        path, port = self.identity_fixture()
        port.side_effect = ['3-2.1','3-2.2']
        with self.assertRaisesRegex(RuntimeError, 'physical port changed'):
            maintenance.identify('selected', self.journal.path)
        self.assertFalse(json.loads(path.read_text())['completed'])
        self.transport.run.assert_not_called()

    def test_finish_requires_live_fastboot_and_preserves_measurement_uncertainty(self):
        self.transport.run.return_value = subprocess.CompletedProcess([], 0, '', 'OKAY')
        maintenance.reference_recovery('selected', self.journal.path)
        self.transport.present.return_value = False
        with self.assertRaisesRegex(RuntimeError, 'Fastboot'):
            maintenance.finish('selected', self.journal.path)
        self.assertTrue(self.pending.exists())
        self.transport.present.return_value = True
        result = maintenance.finish('selected', self.journal.path)
        record = json.loads(result.read_text())
        self.assertEqual(record['state'], 'fastboot-return-observed')
        self.assertFalse(record['charging_qualified'])
        self.assertFalse(record['recovery_observed'])
        self.assertFalse(self.pending.exists())
        self.transport.run.assert_called_once()
        self.journal.event.assert_not_called()

    def test_finish_rejects_a_foreign_request_without_touching_transport(self):
        self.pending.parent.mkdir(parents=True)
        self.pending.write_text(json.dumps({'schema': 1, 'kind': 'ogen-reference-maintenance'}))
        with self.assertRaisesRegex(ValueError, 'unit-bound'):
            maintenance.finish('selected', self.journal.path)
        self.transport.present.assert_not_called()
        self.assertTrue(self.pending.exists())

    def test_finish_preserves_a_pre_session_request_and_resumes_archive_interruption(self):
        self.transport.run.return_value = subprocess.CompletedProcess([], 0, '', 'OKAY')
        maintenance.reference_recovery('selected', self.journal.path)
        record = json.loads(self.pending.read_text())
        del record['session']
        self.pending.write_text(json.dumps(record))
        original = self.pending.read_bytes()
        archive = maintenance.finish('selected', self.journal.path)
        first = archive.read_bytes()
        self.assertEqual(json.loads(first)['session_origin'], 'request-digest')
        # Model a crash after durable archive creation but before removing the
        # pending pointer. The same evidence is retained rather than overwritten.
        self.pending.write_bytes(original)
        self.assertEqual(maintenance.finish('selected', self.journal.path), archive)
        self.assertEqual(archive.read_bytes(), first)
        self.assertFalse(self.pending.exists())
        self.transport.run.assert_called_once()

    def test_unknown_board_or_action_cannot_build_command(self):
        for device, action in (('unknown', 'inspect'), ('mt6763-tablet', 'flash')):
            with self.assertRaises(ValueError):
                lab_maintenance.command(Namespace(device=device, maintenance_action=action,
                    serial='selected', journal=self.journal.path))
        args = Namespace(device='mt6763-tablet', maintenance_action='reference-recovery',
                         serial='selected', journal=self.journal.path)
        result = lab_maintenance.command(args)
        self.assertEqual(result[2:], ['reference-recovery', '--serial', 'selected', '--journal', str(self.journal.path)])

    def refresh(self, states):
        timeline = Mock()
        timeline.last = None; timeline.events = []; timeline.dropped = 0
        states = iter(states)
        def sample(elapsed):
            state = next(states, timeline.last)
            if state == timeline.last: return False
            timeline.last = state
            timeline.events.append({'elapsed_ms': elapsed, **state})
            return True
        timeline.sample.side_effect = sample
        timeline.result.side_effect = lambda: {'events': list(timeline.events)}
        real_type = maintenance.lab_usb.PortTimeline
        timeline.reenumerated.side_effect = lambda v,p: real_type.reenumerated(timeline,v,p)
        self.stack.enter_context(patch.object(maintenance.lab_usb, 'PortTimeline', return_value=timeline))
        self.port = self.stack.enter_context(patch.object(maintenance.lab_usb, 'selected_port', return_value='3-2'))
        self.stack.enter_context(patch.object(maintenance.battery_check, 'run', return_value={'passed': True}))
        counter = itertools.count()
        self.stack.enter_context(patch.object(maintenance.time, 'monotonic', side_effect=lambda: next(counter)*0.1))
        self.stack.enter_context(patch.object(maintenance.time, 'sleep'))
        self.transport.run.return_value = subprocess.CompletedProcess([], 0, '', 'OKAY')
        return timeline

    def test_refresh_requires_actual_departure_and_new_enumeration_not_just_ack(self):
        attached = {'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'3'}
        self.refresh([attached, {'state':'absent'}, {**attached,'devnum':'4'}])
        def sending(args, timeout):
            record=json.loads(self.pending.read_text())
            self.assertEqual(record['state'],'request-pending')
            self.assertEqual(record['command'],['reboot-bootloader'])
            return subprocess.CompletedProcess([],0,'','OKAY')
        self.transport.run.side_effect=sending
        archive=maintenance.refresh_fastboot('selected', self.journal.path)
        result=json.loads(archive.read_text())
        self.assertFalse(self.pending.exists())
        self.assertTrue(result['return_observation']['power']['fresh_measurement_confirmed'])
        self.assertFalse(result['charging_qualified'])
        self.assertFalse(result['partition_write_requested'])
        self.transport.run.assert_called_once_with(['reboot-bootloader'],timeout=10)

    def test_refresh_ack_without_departure_leaves_uncertain_intent_and_never_retries(self):
        self.refresh([{'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'3'}])
        with self.assertRaisesRegex(RuntimeError,'No verified Fastboot departure'):
            maintenance.refresh_fastboot('selected',self.journal.path)
        self.assertEqual(json.loads(self.pending.read_text())['state'],'command-uncertain')
        with self.assertRaisesRegex(ValueError,'existing maintenance'):
            maintenance.refresh_fastboot('selected',self.journal.path)
        self.transport.run.assert_called_once()
        # A manual finish can close an observed return but cannot invent the
        # missing departure or make a cached battery observation fresh.
        result=json.loads(maintenance.finish('selected',self.journal.path).read_text())
        self.assertFalse(result['return_observation']['power'].get('fresh_measurement_confirmed',False))

    def test_refresh_foreign_port_or_lost_response_never_proves_measurement(self):
        attached = {'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'3'}
        self.refresh([attached,{'state':'absent'},{**attached,'devnum':'4'}])
        self.port.side_effect=['3-2','3-4']
        with self.assertRaisesRegex(ValueError,'different USB port'):
            maintenance.refresh_fastboot('selected',self.journal.path)
        self.transport.run.assert_called_once()
        self.assertEqual(json.loads(self.pending.read_text())['state'],'command-uncertain')

    def test_refresh_changed_reference_contract_fails_before_transport(self):
        self.refresh([])
        self.contract.side_effect=ValueError('changed reference')
        with self.assertRaisesRegex(ValueError,'changed reference'):
            maintenance.refresh_fastboot('selected',self.journal.path)
        self.transport.present.assert_not_called()
        self.transport.run.assert_not_called()


if __name__ == '__main__':
    unittest.main()
