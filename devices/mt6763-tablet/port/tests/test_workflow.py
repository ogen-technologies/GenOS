import importlib.util
import json
import re
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

BOARD = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("t40_port", BOARD / "port.py")
port = importlib.util.module_from_spec(spec)
spec.loader.exec_module(port)


class PortWorkflowTests(unittest.TestCase):
    def test_host_reset_metadata_matches_the_board_executable(self):
        # This crosses the Python/Rust boundary: a wrong advertised delay can
        # make a physical USB-disconnect observation impossible to perform.
        metadata = json.loads((BOARD / "probe.json").read_text())
        value = re.search(r"pub const TRACE_RESET_SECONDS: u64 = ([0-9]+);",
                          (BOARD / "port" / "src" / "retained.rs").read_text())
        self.assertIsNotNone(value)
        self.assertEqual(metadata["trace_reset_seconds"], int(value[1]))

    def test_real_workflow_keeps_production_unavailable_and_orders_prerequisites(self):
        port.require_isolated_profile()
        plan = port.read_plan()
        stages = {stage["id"]: stage for stage in plan["milestones"]}
        self.assertEqual(stages["recovery"]["state"], "hardware-verified")
        self.assertEqual(stages["handoff"]["state"], "hardware-verified")
        self.assertEqual(stages["entry"]["state"], "hardware-verified")
        proof = json.loads((BOARD / stages["entry"]["hardware_evidence"]).read_text())
        self.assertTrue(proof["native_execution_confirmed"])
        self.assertTrue(proof["observation"]["cpu_handoff_compatible"])
        self.assertFalse(proof["ogen_installed"])
        self.assertFalse(proof["restoration"]["restore_pending"])
        self.assertNotEqual(stages["paging"]["state"], "hardware-verified")
        self.assertEqual(stages["deployment"]["state"], "missing")

    def test_foreign_profile_cycle_duplicate_and_false_states_are_rejected(self):
        original = json.loads((BOARD / "porting.json").read_text())
        for mutation in (lambda p: p.update(device="qemu-virt"),
                         lambda p: p["milestones"][0].update(depends_on=["deployment"]),
                         lambda p: p["milestones"][1].update(id="recovery"),
                         lambda p: p["milestones"][0].update(state="fastboot-okay-means-booted")):
            plan = json.loads(json.dumps(original))
            mutation(plan)
            with tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / "plan.json"
                path.write_text(json.dumps(plan))
                with self.assertRaises(ValueError):
                    port.read_plan(path)

    def test_plan_and_profile_checks_never_start_a_process(self):
        with patch.object(port.subprocess, "run") as run:
            port.read_plan()
            port.require_isolated_profile()
            run.assert_not_called()

    def test_invalid_probe_mode_cannot_build(self):
        with patch.object(port.subprocess, "run") as run:
            with self.assertRaises(ValueError):
                port.build_probe("qemu")
            run.assert_not_called()

    def test_kit_is_outside_the_os_workspace_and_does_not_select_an_os_platform(self):
        import tomllib
        kit = tomllib.loads(port.MANIFEST.read_text())
        workspace = tomllib.loads((port.ROOT / "Cargo.toml").read_text())
        kernel = tomllib.loads((port.ROOT / "kernel" / "Cargo.toml").read_text())
        self.assertIn("workspace", kit)
        # Portable HAL and graphics contracts, never an app/UI or selected BSP.
        self.assertEqual(set(kit["dependencies"]),
                         {"gen-boot", "gen-graphics", "gen-hal", "zeroize", "ogen-lab-protocol"})
        self.assertEqual(kit['dependencies']['gen-graphics'], {'path':'../../../crates/graphics'})
        graphics=tomllib.loads((port.ROOT/'crates/graphics/Cargo.toml').read_text())
        self.assertFalse(graphics.get('dependencies'))
        protocol=tomllib.loads((port.ROOT/'devices/lab-protocol/Cargo.toml').read_text())
        self.assertIn('workspace',protocol)
        self.assertFalse(protocol.get('dependencies'))
        source=(port.ROOT/'devices/lab-protocol/src/lib.rs').read_text()
        self.assertIn('#![no_std]',source)
        self.assertIn('#![forbid(unsafe_code)]',source)
        for members in ("members", "default-members"):
            self.assertNotIn("devices/mt6763-tablet/port", workspace["workspace"][members])
        self.assertTrue(kernel["dependencies"]["ogen-t40-port"]["optional"])
        self.assertEqual(kernel["features"]["default"], ["platform-qemu"])


if __name__ == "__main__":
    unittest.main()
