"""Physical-device preparation must never imply permission to boot or flash."""
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

from device_support.catalog import load
from device_support.inspection import BOOT_PARTITIONS, connect, inspect, snapshot


class DeviceInspectionTests(unittest.TestCase):
    def setUp(self):
        self.device = load("mt6763-tablet")
        self.payload = b"fixture".ljust(4096, b"\0")
        self.digest = hashlib.sha256(self.payload).hexdigest()
        self.adb = Mock(prefix=["adb", "-t", "19"])
        self.adb.shell.side_effect = self.shell

    def shell(self, command):
        if command == "id":
            value = "uid=0(root) gid=0(root) context=u:r:su:s0"
        elif command.startswith("blockdev --getsize64 "):
            value = "4096"
        elif command.startswith("sha256sum "):
            value = self.digest + "  " + command.split()[1]
        else:
            raise AssertionError("Unexpected hardware command: " + command)
        return {"returncode": 0, "stdout": value, "stderr": ""}

    def transfer(self, command, **kwargs):
        self.assertEqual(command[:5], ["adb", "-t", "19", "shell", "-T"])
        self.assertEqual(command[5:8], ["head", "-c", "4096"])
        self.assertIn(command[8], ["/dev/block/by-name/" + p for p in BOOT_PARTITIONS])
        kwargs["stdout"].write(self.payload)
        return subprocess.CompletedProcess(command, 0, stderr=b"")

    def test_nonphysical_target_cannot_start_usb(self):
        with patch("device_support.inspection.Adb") as adb:
            with self.assertRaises(ValueError):
                connect(load("qemu-virt"))
            adb.assert_not_called()

    def test_identity_mismatch_stops_before_partition_reads(self):
        self.adb.shell.side_effect = lambda c: {"returncode": 0, "stdout": "other-board", "stderr": ""}
        with patch("device_support.inspection.shutil.which", return_value="adb"), \
                patch("device_support.inspection.Adb", return_value=self.adb):
            with self.assertRaisesRegex(RuntimeError, "Identité"):
                connect(self.device, "selected-usb")
        self.assertTrue(all(call.args[0].startswith("getprop ") for call in self.adb.shell.call_args_list))

    def test_root_observation_and_research_status_are_reported_honestly(self):
        with patch("device_support.inspection.connect", return_value=self.adb), \
                patch("device_support.inspection.collect", return_value={}):
            report = inspect(self.device)
        self.assertTrue(report["root_observed"])
        self.assertFalse(report["deployment"]["ready"])
        self.assertTrue(report["deployment"]["blockers"])

    def test_exact_snapshot_keeps_originals_private_and_excludes_personal_partitions(self):
        with tempfile.TemporaryDirectory() as root, \
                patch("device_support.inspection.connect", return_value=self.adb), \
                patch("device_support.inspection.subprocess.run", side_effect=self.transfer) as run:
            folder = Path(root) / "snapshot"
            manifest = json.loads(snapshot(self.device, directory=folder).read_text())
            self.assertEqual(set(manifest["partitions"]), {"boot", "recovery", "dtbo"})
            self.assertFalse(manifest["recovery_tested"])
            self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
            for entry in manifest["partitions"].values():
                path = folder / entry["file"]
                self.assertEqual(path.read_bytes(), self.payload)
                self.assertEqual(entry["sha256"], self.digest)
                self.assertEqual(path.stat().st_mode & 0o777, 0o400)
            self.assertEqual(run.call_count, 3)
            with self.assertRaises(FileExistsError):
                snapshot(self.device, directory=folder)
            self.assertEqual(run.call_count, 3, "never overwrite an original")

    def test_unprivileged_snapshot_does_not_request_root(self):
        self.adb.shell.side_effect = lambda c: {"returncode": 0, "stdout": "uid=2000(shell)", "stderr": ""}
        with patch("device_support.inspection.connect", return_value=self.adb), \
                patch("device_support.inspection.subprocess.run") as run:
            with self.assertRaisesRegex(RuntimeError, "root"):
                snapshot(self.device)
            run.assert_not_called()
        self.adb.shell.assert_called_once_with("id")

    def test_unbounded_or_malformed_partition_size_is_rejected_before_creating_files(self):
        for size in ("1", "10000000000000", "4097", "4096;reboot", "４０９６"):
            self.adb.shell.side_effect = lambda c: {"returncode": 0, "stdout": "uid=0(root)" if c == "id" else size, "stderr": ""}
            with tempfile.TemporaryDirectory() as root, \
                    patch("device_support.inspection.connect", return_value=self.adb), \
                    patch("device_support.inspection.subprocess.run") as run:
                folder = Path(root) / "snapshot"
                with self.subTest(size=size), self.assertRaises(RuntimeError):
                    snapshot(self.device, directory=folder)
                run.assert_not_called()
                self.assertFalse(folder.exists())

    def test_checksum_mismatch_cannot_publish_a_recovery_image(self):
        def bad_transfer(command, **kwargs):
            kwargs["stdout"].write(b"changed".ljust(4096, b"\0"))
            return subprocess.CompletedProcess(command, 0, stderr=b"")
        with tempfile.TemporaryDirectory() as root, \
                patch("device_support.inspection.connect", return_value=self.adb), \
                patch("device_support.inspection.subprocess.run", side_effect=bad_transfer):
            folder = Path(root) / "snapshot"
            with self.assertRaisesRegex(RuntimeError, "Empreintes"):
                snapshot(self.device, directory=folder)
            self.assertEqual(list(folder.iterdir()), [])

    def test_interruption_never_leaves_a_partial_image_or_success_manifest(self):
        with tempfile.TemporaryDirectory() as root, \
                patch("device_support.inspection.connect", return_value=self.adb), \
                patch("device_support.inspection.subprocess.run", side_effect=subprocess.TimeoutExpired("adb", 90)):
            folder = Path(root) / "snapshot"
            with self.assertRaises(subprocess.TimeoutExpired):
                snapshot(self.device, directory=folder)
            self.assertEqual(list(folder.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
