import unittest
from pathlib import Path

from check_core_architecture import FOUNDATIONS, violations


class CoreArchitectureTests(unittest.TestCase):
    def setUp(self):
        self.root = Path("/tmp/ogen-architecture-fixture")
        self.packages = {name: self.package(name) for name in FOUNDATIONS}

    def package(self, name):
        return {"name": name, "manifest_path": str(self.root / "crates" / name / "Cargo.toml"),
                "dependencies": []}

    def edge(self, owner, name, **extra):
        self.packages[owner]["dependencies"].append({"name": name, "kind": None, **extra})

    def check(self):
        return violations({"workspace_root": str(self.root), "packages": list(self.packages.values())})

    def test_valid_foundations_and_host_test_instruments(self):
        self.edge("gen-hal", "gen-graphics")
        self.edge("gen-hal", "zeroize")
        self.edge("gen-ui", "gen-hal")
        self.edge("gen-ui", "gen-simulator", kind="dev", path=str(self.root / "crates/simulator"))
        self.assertEqual(self.check(), [])

    def test_optional_target_and_renamed_dependencies_are_checked(self):
        self.edge("gen-graphics", "gen-network", rename="innocent", optional=True,
                  target='cfg(target_arch = "aarch64")')
        self.assertIn("gen-graphics -> gen-network", "\n".join(self.check()))

    def test_hal_can_share_passive_connectivity_values_but_not_reverse_the_boundary(self):
        self.edge("gen-hal", "gen-app-contract")
        self.edge("gen-ui", "gen-hal")
        self.assertEqual(self.check(), [])
        self.edge("gen-app-contract", "gen-hal")
        self.assertIn("gen-app-contract -> gen-hal", "\n".join(self.check()))
        self.edge("gen-app-contract", "gen-connectivity")
        self.assertIn("blocking service reachable from UI", "\n".join(self.check()))

    def test_terminal_interprets_only_passive_contracts_outside_the_ui(self):
        self.edge("gen-terminal", "gen-system")
        self.assertEqual(self.check(), [])
        self.edge("gen-terminal", "gen-runtime")
        self.assertIn("gen-terminal -> gen-runtime", "\n".join(self.check()))
        self.edge("gen-ui", "gen-terminal")
        self.assertIn("blocking service reachable from UI", "\n".join(self.check()))

    def test_build_dependencies_are_not_a_bypass(self):
        self.edge("gen-system", "gen-runtime", kind="build")
        self.assertTrue(self.check())

    def test_any_new_shared_crate_cannot_import_a_board_or_host(self):
        self.packages["gen-new"] = self.package("gen-new")
        for path in ["devices/new-board", "kernel", "tools/example", "crates/host", "crates/simulator", "../outside"]:
            with self.subTest(path=path):
                self.packages["gen-new"]["dependencies"] = []
                self.edge("gen-new", "driver", path=str(self.root / path))
                self.assertIn("device/host/tool", "\n".join(self.check()))

    def test_ui_cannot_reach_services_through_a_facade(self):
        self.packages["gen-shell"] = self.package("gen-shell")
        self.edge("gen-ui", "gen-shell")
        self.edge("gen-shell", "gen-storage")
        self.assertIn("gen-ui -> gen-shell -> gen-storage", "\n".join(self.check()))

    def test_missing_foundation_is_not_silently_skipped(self):
        del self.packages["gen-graphics"]
        self.assertTrue(self.check())

    def test_radio_and_telephony_owners_cannot_enter_ui_through_shell(self):
        self.packages["gen-shell"] = self.package("gen-shell")
        self.edge("gen-ui", "gen-shell")
        for service in ["gen-connectivity", "gen-telephony", "gen-ims", "gen-media", "gen-ipsec", "gen-ike"]:
            with self.subTest(service=service):
                self.packages["gen-shell"]["dependencies"] = []
                self.edge("gen-shell", service)
                self.assertIn("blocking service reachable from UI", "\n".join(self.check()))


if __name__ == "__main__":
    unittest.main()
