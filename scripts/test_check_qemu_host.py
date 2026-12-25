"""No QEMU launch or physical interface required for the prerequisite tests."""
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import check_qemu_host as doctor


class HostChecks(unittest.TestCase):
    def test_pc_requires_a_matching_pair_of_firmware_files(self):
        pc = doctor.load("qemu-x86-64-uefi")
        with tempfile.TemporaryDirectory() as tmp, patch.dict(doctor.os.environ, {"OVMF_DIR": tmp}), \
                patch.object(doctor, "output", return_value=pc.deployment.machine + " Q35"):
            Path(tmp, "OVMF_CODE_4M.secboot.fd").touch()
            with self.assertRaisesRegex(ValueError, "OVMF_VARS"):
                doctor.check_emulator(pc, True)
            Path(tmp, "OVMF_VARS_4M.fd").touch()
            doctor.check_emulator(pc, True)
            with self.assertRaisesRegex(ValueError, "GTK"):
                doctor.check_emulator(pc, False)

    def test_arm_requires_exact_machine_and_ramfb_option(self):
        arm = doctor.load("qemu-virt")
        with patch.object(doctor, "output", return_value=arm.deployment.machine + "0"):
            with self.assertRaisesRegex(ValueError, "Machine"):
                doctor.check_emulator(arm, True)
        with patch.object(doctor, "output", return_value=arm.deployment.machine):
            with self.assertRaisesRegex(ValueError, "RAMFB"):
                doctor.check_emulator(arm, True)

    def test_missing_offline_cache_suggests_fetch(self):
        arm = doctor.load("qemu-virt")
        with tempfile.TemporaryDirectory() as tmp, patch.object(doctor.shutil, "which", return_value="cc"), \
                patch.object(doctor, "output", side_effect=[f"rustc {doctor.RUST_VERSION}", tmp,
                             subprocess.CalledProcessError(101, "cargo", output="missing dependency")]):
            Path(tmp, "libcore-test.rlib").touch()
            with self.assertRaisesRegex(ValueError, "cargo fetch --locked"):
                doctor.check_rust(arm)
