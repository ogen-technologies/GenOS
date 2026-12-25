import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from device_support.catalog import load
from device_support.probe_profile import ProbeProfile, require_trace_layout


class ProbeProfileTests(unittest.TestCase):
    def test_ram_console_parameters_must_match_before_boot(self):
        profile = ProbeProfile.load(load("mt6763-tablet"))
        expected = dict(profile.trace_parameters)
        adb = Mock()
        adb.shell.side_effect = lambda command: {"returncode": 0, "stdout": str(expected[command.rsplit('/', 1)[1]]), "stderr": ""}
        require_trace_layout(adb, profile)
        for bad in ("16", "0;reboot", "０"):
            adb.shell.side_effect = lambda command: {"returncode": 0, "stdout": bad, "stderr": ""}
            with self.subTest(value=bad), self.assertRaises(RuntimeError):
                require_trace_layout(adb, profile)

    def test_profile_cannot_select_an_arbitrary_reboot_or_trace_path(self):
        device = load("mt6763-tablet")
        baseline = json.loads((device.manifest.parent / "probe.json").read_text())
        for change in (lambda value: value["recovery_trial"].update(reboot_command=["erase", "boot"]),
                       lambda value: value["ram_trace_parameters"].update(ecc=16),
                       lambda value: value["ram_trace_parameters"].update({"../../other": 0}),
                       lambda value: value.update(minimum_kernel_bytes=-1),
                       lambda value: value.update(minimum_kernel_bytes=True),
                       lambda value: value.update(minimum_kernel_bytes=17 * 1024**2),
                       lambda value: value.update(trace_reset_seconds=46)):
            data = json.loads(json.dumps(baseline))
            change(data)
            with tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / "probe.json"
                path.write_text(json.dumps(data))
                with patch("device_support.probe_profile.repository_file", return_value=path), self.assertRaises(ValueError):
                    ProbeProfile.load(device)


if __name__ == "__main__":
    unittest.main()
