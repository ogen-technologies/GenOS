"""Recovery experiments must restore even after an uncertain USB write."""
from dataclasses import replace
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

from device_support.catalog import load
from device_support.fastboot import FastbootError
from device_support.probe_profile import ProbeProfile
from device_support.recovery_trial import (
    Journal, original_recovery, restore, restore_recovery, reversible_trial, reboot_original,
    trace_records, wait_normal, wait_transport, write_recovery, recovery_anchor, resolve_related_restores,
)


class RecoveryTrialTests(unittest.TestCase):
    def setUp(self):
        self.profile = ProbeProfile.load(load("mt6763-tablet"))

    def test_original_is_bound_to_device_exact_size_and_checksum(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            raw = bytes(4096)
            digest = hashlib.sha256(raw).hexdigest()
            profile = replace(self.profile, stock_recovery_sha256=digest, recovery_partition_bytes=len(raw))
            image = root / "recovery.img"
            image.write_bytes(raw)
            value = {"schema": 1, "device": profile.device,
                     "partitions": {"recovery": {"file": image.name, "bytes": len(raw), "sha256": digest}}}
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps(value))
            self.assertEqual(original_recovery(profile, root), image)
            image.write_bytes(b"x" + raw[1:])
            with self.assertRaises(ValueError):
                original_recovery(profile, root)
            image.write_bytes(raw)
            value["device"] = "different-tablet"
            manifest.write_text(json.dumps(value))
            with self.assertRaises(ValueError):
                original_recovery(profile, root)

    def test_failed_and_uncertain_writes_restore_once_without_booting(self):
        for failure in (FastbootError("FAILED"), subprocess.TimeoutExpired("flash", 60), KeyboardInterrupt()):
            events = []
            journal = Mock()
            journal.event.side_effect = lambda phase, **kw: events.append(phase)
            write = Mock(side_effect=failure)
            boot = Mock()
            rollback = Mock(side_effect=lambda: events.append("rollback"))
            with self.subTest(error=type(failure).__name__), self.assertRaises(type(failure)):
                reversible_trial(journal, write, boot, rollback)
            self.assertEqual(events, ["write_intent", "trial_interrupted", "rollback"])
            write.assert_called_once()
            boot.assert_not_called()
            rollback.assert_called_once()
            journal.event.assert_any_call("write_intent", restore_pending=True)

    def test_boot_timeout_still_restores_and_restore_failure_is_durable(self):
        journal = Mock()
        boot = Mock(side_effect=RuntimeError("tablet absent"))
        rollback = Mock(side_effect=RuntimeError("USB absent"))
        with self.assertRaisesRegex(RuntimeError, "USB absent"):
            reversible_trial(journal, lambda: "OKAY", boot, rollback)
        journal.event.assert_called_with("restore_pending", restore_pending=True, restore_error="USB absent")
        rollback.assert_called_once()

    def test_completed_trial_restores_after_observation_and_never_claims_native_execution(self):
        events = []
        with tempfile.TemporaryDirectory() as folder, patch("device_support.recovery_trial.ROOT", Path(folder)):
            journal = Journal("mt6763-tablet", "test", "private-usb-serial")
            reversible_trial(journal, lambda: "OKAY", lambda: events.append("observe"),
                             lambda: events.append("restore"))
            self.assertEqual(events, ["observe", "restore"])
            journal.event("restored_and_verified", restore_pending=False, message="private-usb-serial")
            stored = json.loads(journal.path.read_text())
            self.assertNotIn("private-usb-serial", journal.path.read_text())
            self.assertFalse(stored["restore_pending"])
            self.assertFalse(stored["native_execution_observed"])
            self.assertEqual(journal.path.stat().st_mode & 0o777, 0o600)

    def test_resume_only_accepts_a_pending_journal_for_the_selected_board(self):
        with tempfile.TemporaryDirectory() as folder, patch("device_support.recovery_trial.ROOT", Path(folder)):
            original = Journal("mt6763-tablet", "recovery-native-diagnostic", "selected-usb")
            original.event("write_intent", restore_pending=True)
            resumed = Journal.pending(original.path, "mt6763-tablet", "selected-usb")
            resumed.event("restored_after_resume", restore_pending=False)
            self.assertFalse(json.loads(original.path.read_text())["restore_pending"])
            for device in ("mt6763-tablet", "another-board"):
                with self.assertRaises(ValueError):
                    Journal.pending(original.path, device, "selected-usb")

    def test_restore_wait_accepts_fastboot_arriving_after_an_unavailable_adb(self):
        transport = Mock()
        transport.present.side_effect = [False, True]
        with patch("device_support.recovery_trial.connect", side_effect=RuntimeError("charging")) as connect, \
                patch("device_support.recovery_trial.time.monotonic", side_effect=[0, 1, 3]), \
                patch("device_support.recovery_trial.time.sleep"):
            self.assertIsNone(wait_transport(load("mt6763-tablet"), "selected-usb", bootloader=transport))
        self.assertEqual(transport.present.call_count, 2)
        connect.assert_called_once_with(load("mt6763-tablet"), "selected-usb")

    def test_normal_startup_requires_boot_completed_and_wait_remains_bounded(self):
        adb = Mock()
        with patch("device_support.recovery_trial.connect", return_value=adb), \
                patch("device_support.recovery_trial.checked_shell", side_effect=["0", "1"]), \
                patch("device_support.recovery_trial.time.sleep"), \
                patch("device_support.recovery_trial.time.monotonic", side_effect=[0, 1, 3]):
            self.assertIs(wait_normal(load("mt6763-tablet"), "selected-usb"), adb)
        with patch("device_support.recovery_trial.time.monotonic", side_effect=[0, 151]):
            with self.assertRaisesRegex(RuntimeError, "restoration remains pending"):
                wait_transport(load("mt6763-tablet"), "selected-usb", bootloader=Mock())

    def test_fastboot_presence_does_not_bypass_identity_before_restore_write(self):
        transport = Mock()
        journal = Mock()
        with patch("device_support.recovery_trial.wait_transport", return_value=None), \
                patch("device_support.recovery_trial.require_recovery_board", side_effect=FastbootError("wrong board")), \
                patch("device_support.recovery_trial.write_recovery") as write:
            with self.assertRaisesRegex(FastbootError, "wrong board"):
                restore(load("mt6763-tablet"), self.profile, Path("unused"), "selected-usb", transport, journal)
        write.assert_not_called()
        transport.reboot.assert_not_called()
        journal.event.assert_called_once_with("restoring", restore_pending=True)

    def test_reboot_timeout_retries_once_only_after_fresh_fastboot_identity(self):
        transport,journal=Mock(),Mock();order=[]
        def uncertain():
            order.append('uncertain');raise subprocess.TimeoutExpired('fastboot reboot',8)
        transport.reboot.side_effect=uncertain
        transport.present.side_effect=lambda:order.append('present') or True
        def retry(*_a,**_kw):
            order.append('retry');return subprocess.CompletedProcess([],0,stdout='Rebooting OKAY',stderr='')
        transport.run.side_effect=retry
        with patch('device_support.recovery_trial.require_recovery_board',side_effect=lambda *_:order.append('identity')), \
             patch('device_support.recovery_trial.write_recovery') as write:
            reboot_original(transport,self.profile,journal)
        self.assertEqual(order,['uncertain','present','identity','retry'])
        transport.run.assert_called_once_with(['reboot'],timeout=30);write.assert_not_called()
        self.assertNotIn('restored_and_verified',[call.args[0] for call in journal.event.call_args_list])

    def test_reboot_timeout_with_disappeared_device_never_sends_another_command(self):
        transport,journal=Mock(),Mock();transport.reboot.side_effect=subprocess.TimeoutExpired('reboot',8)
        transport.present.return_value=False
        with patch('device_support.recovery_trial.require_recovery_board') as identity:
            reboot_original(transport,self.profile,journal)
        transport.run.assert_not_called();identity.assert_not_called()

    def test_reboot_timeout_cannot_reboot_a_foreign_board(self):
        transport=Mock();transport.reboot.side_effect=subprocess.TimeoutExpired('reboot',8);transport.present.return_value=True
        with patch('device_support.recovery_trial.require_recovery_board',side_effect=FastbootError('wrong board')):
            with self.assertRaisesRegex(FastbootError,'wrong board'):reboot_original(transport,self.profile,Mock())
        transport.run.assert_not_called()

    def test_original_readback_remains_required_after_uncertain_reboot(self):
        transport,journal,adb=Mock(),Mock(),Mock()
        transport.reboot.side_effect=subprocess.TimeoutExpired('reboot',8);transport.present.return_value=False
        with patch('device_support.recovery_trial.wait_transport',return_value=None), \
             patch('device_support.recovery_trial.require_recovery_board'), \
             patch('device_support.recovery_trial.write_recovery',return_value='Writing recovery OKAY') as write, \
             patch('device_support.recovery_trial.wait_normal',return_value=adb), \
             patch('device_support.recovery_trial.root_normal',return_value=adb), \
             patch('device_support.recovery_trial.remote_hash',side_effect=[self.profile.stock_recovery_sha256,self.profile.stock_boot_sha256]) as hashes:
            restore(load(self.profile.device),self.profile,Path('unused'),'selected',transport,journal)
        write.assert_called_once();self.assertEqual(hashes.call_count,2)
        journal.event.assert_called_with('restored_and_verified',restore_pending=False,
            recovery_sha256=self.profile.stock_recovery_sha256,boot_sha256=self.profile.stock_boot_sha256)

    def test_failed_resume_keeps_both_journals_pending_until_verified(self):
        with tempfile.TemporaryDirectory() as folder, patch("device_support.recovery_trial.ROOT", Path(folder)):
            original = Journal("mt6763-tablet", "recovery-native-diagnostic", "selected-usb")
            original.event("write_intent", restore_pending=True, original_sha256=self.profile.stock_recovery_sha256)
            with patch("device_support.recovery_trial.original_recovery", return_value=Path("unused")), \
                    patch("device_support.recovery_trial.shutil.which", return_value="fastboot"), \
                    patch("device_support.recovery_trial.restore", side_effect=RuntimeError("USB absent")):
                with self.assertRaisesRegex(RuntimeError, "USB absent"):
                    restore_recovery(load("mt6763-tablet"), Path("unused"), "selected-usb", trial=original.path)
            journals = list(Path(folder).glob("state/devices/mt6763-tablet/trials/*/session.json"))
            self.assertEqual(len(journals), 2)
            for path in journals:
                saved = json.loads(path.read_text())
                self.assertTrue(saved["restore_pending"])
                self.assertNotIn("resolved_by", saved)
                if path != original.path:
                    self.assertEqual(saved["phase"], "restore_pending")
                    self.assertEqual(saved["restore_error"], "USB absent")

    def test_already_restored_partition_is_verified_without_a_second_flash_or_reboot(self):
        transport, journal, adb = Mock(), Mock(), Mock()
        with patch("device_support.recovery_trial.wait_transport", return_value=adb), \
                patch("device_support.recovery_trial.root_normal", return_value=adb), \
                patch("device_support.recovery_trial.trace_records", return_value=[]), \
                patch("device_support.recovery_trial.remote_hash", side_effect=[self.profile.stock_boot_sha256, self.profile.stock_recovery_sha256]), \
                patch("device_support.recovery_trial.enter_bootloader") as reboot, \
                patch("device_support.recovery_trial.write_recovery") as write:
            restore(load(self.profile.device), self.profile, Path("unused"), "selected", transport, journal)
        write.assert_not_called()
        reboot.assert_not_called()
        transport.reboot.assert_not_called()
        journal.event.assert_called_with("restored_and_verified", restore_pending=False,
                                        boot_sha256=self.profile.stock_boot_sha256,
                                        recovery_sha256=self.profile.stock_recovery_sha256, write_required=False)

    def test_a_foreign_boot_partition_stops_restore_before_any_new_write(self):
        adb = Mock()
        with patch("device_support.recovery_trial.wait_transport", return_value=adb), \
                patch("device_support.recovery_trial.root_normal", return_value=adb), \
                patch("device_support.recovery_trial.trace_records", return_value=[]), \
                patch("device_support.recovery_trial.remote_hash", return_value="0" * 64), \
                patch("device_support.recovery_trial.enter_bootloader") as reboot, \
                patch("device_support.recovery_trial.write_recovery") as write:
            with self.assertRaisesRegex(RuntimeError, "Boot changed"):
                restore(load(self.profile.device), self.profile, Path("unused"), "selected", Mock(), Mock())
        reboot.assert_not_called()
        write.assert_not_called()

    def test_a_verified_resume_resolves_its_failed_restore_chain_only(self):
        with tempfile.TemporaryDirectory() as folder, patch("device_support.recovery_trial.ROOT", Path(folder)):
            original = Journal(self.profile.device, "recovery-native-diagnostic", "selected")
            original.event("write_intent", restore_pending=True, original_sha256=self.profile.stock_recovery_sha256)
            failed = Journal(self.profile.device, "recovery-original-restore", "selected")
            failed.event("restore_pending", restore_pending=True, resumes=str(original.path))
            pending = Journal.pending(failed.path, self.profile.device, "selected")
            self.assertEqual(recovery_anchor(pending), (original.path, self.profile.stock_recovery_sha256))
            unrelated = Journal(self.profile.device, "recovery-native-diagnostic", "selected")
            unrelated.event("write_intent", restore_pending=True, original_sha256=self.profile.stock_recovery_sha256)
            verified = Journal(self.profile.device, "recovery-original-restore", "selected")
            with self.assertRaises(ValueError):
                resolve_related_restores(load(self.profile.device), self.profile, verified, pending)
            verified.event("restored_and_verified", restore_pending=False,
                           boot_sha256=self.profile.stock_boot_sha256, recovery_sha256=self.profile.stock_recovery_sha256,
                           resumes=str(failed.path))
            with self.assertRaises(ValueError):
                resolve_related_restores(load(self.profile.device), self.profile, verified, unrelated)
            resolved = resolve_related_restores(load(self.profile.device), self.profile, verified, pending)
            self.assertEqual(set(resolved), {original.path, failed.path})
            self.assertTrue(json.loads(unrelated.path.read_text())["restore_pending"])
            self.assertFalse(json.loads(original.path.read_text())["restore_pending"])

    def test_restore_lineage_cannot_escape_its_board_or_form_a_cycle(self):
        with tempfile.TemporaryDirectory() as folder, patch("device_support.recovery_trial.ROOT", Path(folder)):
            journal = Journal(self.profile.device, "recovery-original-restore", "selected")
            journal.event("restore_pending", restore_pending=True, resumes=str(journal.path))
            with self.assertRaisesRegex(ValueError, "Cyclic"):
                recovery_anchor(journal)
            journal.event("restore_pending", resumes="/tmp/unrelated.json")
            with self.assertRaises(ValueError):
                recovery_anchor(journal)

    def test_transport_only_writes_recovery_and_rejects_zero_exit_remote_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "probe.img"
            path.write_bytes(bytes(2048))
            checksum = hashlib.sha256(path.read_bytes()).hexdigest()
            transport = Mock()
            transport.getvar.return_value = "8000000"
            transport.run.return_value = subprocess.CompletedProcess([], 0, "", "Writing 'recovery' OKAY [0.1s]")
            write_recovery(transport, self.profile, path, checksum)
            self.assertEqual(transport.run.call_args.args[0][:2], ["flash", "recovery"])
            transport.run.reset_mock()
            with self.assertRaises(ValueError):
                write_recovery(transport, self.profile, path, "0" * 64)
            transport.run.assert_not_called()
            transport.run.return_value = subprocess.CompletedProcess([], 0, "", "FAILED (remote: denied)")
            with self.assertRaises(FastbootError):
                write_recovery(transport, self.profile, path, checksum)
            transport.run.assert_called_once()

    def test_trace_reader_exports_only_our_record_and_rejects_foreign_paths(self):
        adb = Mock(prefix=["adb", "-t", "19"])
        adb.shell.return_value = {"returncode": 0, "stdout": "console-ramoops\n../../private\npmsg-ramoops-0\n", "stderr": ""}
        record = b"OGEN_BOOT_V1 id=00050001 stage=00000040 a=0000000054000000 b=0000000000000008"
        result = subprocess.CompletedProcess([], 0, b"private kernel content\n" + record + b"\nprivate suffix", b"")
        with patch("device_support.recovery_trial.subprocess.run", return_value=result) as run:
            self.assertEqual(trace_records(adb), [record.decode("ascii")])
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0][-1], "/sys/fs/pstore/console-ramoops")


if __name__ == "__main__":
    unittest.main()
