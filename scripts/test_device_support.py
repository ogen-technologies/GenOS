import copy
from dataclasses import replace
import hashlib
import io
import json
from pathlib import Path
import struct
import tarfile
import tempfile
import unittest
from unittest.mock import patch

from device_support.catalog import ROOT, catalogue, load, repository_file
from device_support.recipe import resolve_recipe
from device_support.artifacts import metadata, package, staged_package, verify_image, verify_package, package_recipe
from device_support.build import build
from device_support.qemu import command
from check_elf import check


class DeviceSupportTests(unittest.TestCase):
    def test_terminal_maintenance_has_no_release_or_persistent_launch_path(self):
        from device_support import pc, qemu
        for board, launch in (("qemu-virt", qemu.launch), ("qemu-x86-64-uefi", pc.launch)):
            recipe = resolve_recipe(board, features=["terminal-maintenance"])
            with self.subTest(board=board):
                with self.assertRaisesRegex(ValueError, "Terminal maintenance"):
                    package(recipe)
                with self.assertRaisesRegex(ValueError, "Terminal maintenance"):
                    verify_package("unopened.tar.gz", recipe)
                with self.assertRaisesRegex(ValueError, "Terminal maintenance"):
                    launch(recipe)

    def test_research_devices_explain_blockers_and_never_start_a_process(self):
        tablet = load("mt6763-tablet")
        self.assertEqual(tablet.status, "research")
        self.assertIsNone(tablet.kernel)
        self.assertTrue(tablet.evidence.is_file())
        self.assertTrue(tablet.blockers)
        with patch("device_support.build.subprocess.run") as process:
            with self.assertRaisesRegex(ValueError, "portage non démarrable"):
                resolve_recipe(tablet)
            unsupported = replace(resolve_recipe(), device=tablet)
            with self.assertRaises(ValueError):
                build(unsupported)
            process.assert_not_called()
        self.assertNotIn("new-device", {d.id for d in catalogue()})

    def test_untrusted_identity_and_paths_do_not_escape_the_repository(self):
        for device in ["../qemu-virt", "/tmp", "qemu-virt;echo", "", "QEMU", "_template"]:
            with self.subTest(device=device), self.assertRaises(ValueError):
                load(device)
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "external").symlink_to(ROOT / "Cargo.toml")
            for path in ["../Cargo.toml", "external", str(ROOT / "Cargo.toml")]:
                with self.assertRaises(ValueError):
                    repository_file(path, root)

    def test_no_promotion_to_a_fake_physical_deployment_adapter(self):
        source = json.loads((ROOT / "devices/qemu-virt/device.json").read_text())
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            path = root / "devices/qemu-virt/device.json"
            path.parent.mkdir(parents=True)
            for update in [{"adapter": "fastboot"}, {"persistent_writes": True}, {"adapter": "sh -c"}]:
                data = copy.deepcopy(source)
                data["deployment"].update(update)
                path.write_text(json.dumps(data))
                with self.subTest(update=update), self.assertRaises(ValueError):
                    load("qemu-virt", root=root)

    def test_variants_display_and_probe_images_are_separate_but_share_display_caches(self):
        normal = resolve_recipe(screen="480x800")
        phone = resolve_recipe(screen="phone-qhd")
        gic3 = resolve_recipe(variant="gic3")
        fault = resolve_recipe(features=["probe-write-text"])
        self.assertEqual(normal.cache, phone.cache)
        self.assertNotEqual(normal.image, phone.image)
        self.assertNotEqual(normal.cache, gic3.cache)
        self.assertNotEqual(normal.cache, fault.cache)
        self.assertNotEqual(normal.image, fault.image)
        with self.assertRaises(ValueError):
            resolve_recipe(features=["platform-unverified"])
        with self.assertRaises(ValueError):
            resolve_recipe(variant="../gic2")
        with self.assertRaises(ValueError):
            resolve_recipe(variant="gic4")

    def test_every_artifact_field_and_its_bytes_are_checked_before_a_launch(self):
        recipe = resolve_recipe(screen="480x800")
        image = b"fixture image"
        value = metadata(recipe, image)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "gen-kernel"
            path.write_bytes(image)
            manifest = path.with_suffix(".json")
            manifest.write_text(json.dumps(value))
            verify_image(path, recipe)
            for field, changed in [("schema", 1), ("device", "mt6763-tablet"), ("variant", "gic3"),
                                   ("target", "armv7"), ("features", ["probe-stack-guard"]),
                                   ("format", "raw"), ("bsp_sha256", "0" * 64),
                                   ("display", {"width": 800, "height": 1280, "layout": "adaptive"})]:
                altered = dict(value, **{field: changed})
                manifest.write_text(json.dumps(altered))
                with self.subTest(field=field), self.assertRaises(ValueError):
                    command(recipe, path)
            manifest.write_text(json.dumps(value))
            path.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                verify_image(path, recipe)
            path.write_bytes(image)
            with self.assertRaises(ValueError):
                verify_image(path, resolve_recipe(variant="gic3", screen="480x800"))

    def test_board_edits_invalidate_a_resolved_recipe_before_publication_or_launch(self):
        recipe = resolve_recipe()
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "gen-kernel"
            path.write_bytes(b"fixture")
            path.with_suffix(".json").write_text(json.dumps(metadata(recipe, path.read_bytes())))
            with patch.object(type(recipe.device), "fingerprint", return_value="changed"):
                with self.assertRaises(ValueError):
                    verify_image(path, recipe)

    def test_qemu_uses_the_selected_variant_and_rejects_foreign_images(self):
        recipe = resolve_recipe(variant="gic3", screen="480x800")
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "gen-kernel"
            path.write_bytes(b"fixture")
            path.with_suffix(".json").write_text(json.dumps(metadata(recipe, path.read_bytes())))
            with patch.dict("os.environ", {"QEMU": "/qemu", "GEN_OS_DISK": "", "GEN_OS_NETWORK": "0"}):
                args = command(recipe, path)
                restartable = command(recipe, path, allow_reboot=True)
            self.assertIn("-no-reboot", args)
            self.assertNotIn("-no-reboot", restartable)
            self.assertIn("virt-8.2,gic-version=3,secure=off,virtualization=off", args)
            self.assertIn("cortex-a53", args)
            with self.assertRaises(ValueError):
                command(resolve_recipe(screen="480x800"), path)

    def test_release_package_is_bounded_reusable_and_checks_its_contents(self):
        recipe = resolve_recipe(screen="480x800")
        with tempfile.TemporaryDirectory() as folder, \
                patch("device_support.recipe.ROOT", Path(folder)), \
                patch("device_support.artifacts.ROOT", Path(folder)):
            recipe.image.parent.mkdir(parents=True)
            image = b"test ELF bytes"
            recipe.image.write_bytes(image)
            recipe.image.with_suffix(".json").write_text(json.dumps(metadata(recipe, image)))
            output = package(recipe)
            self.assertEqual(output, package(recipe))
            self.assertEqual(verify_package(output, recipe)["sha256"], hashlib.sha256(image).hexdigest())
            with staged_package(output, recipe) as staged:
                recipe.image.write_bytes(b"concurrent build replacement")
                verify_image(staged, recipe)
                self.assertEqual(staged.read_bytes(), image)
            self.assertFalse(staged.exists(), "temporary deployment image must be removed")
            recipe.image.write_bytes(image)
            with tarfile.open(output, "r:gz") as archive:
                self.assertEqual(set(archive.getnames()), {"gen-kernel", "manifest.json"})
            for bad_name in ["../gen-kernel", "/tmp/kernel"]:
                with tarfile.open(output, "w:gz") as archive:
                    entry = tarfile.TarInfo(bad_name)
                    entry.size = 1
                    archive.addfile(entry, io.BytesIO(b"x"))
                with self.assertRaises(ValueError):
                    verify_package(output, recipe)
            output.write_bytes(b"invalid archive")
            with self.assertRaises(ValueError):
                package(recipe)

    def test_explicit_arm_package_version_survives_checkout_version_change(self):
        recipe = resolve_recipe(screen='480x800')
        with tempfile.TemporaryDirectory() as folder, \
                patch('device_support.recipe.ROOT', Path(folder)), \
                patch('device_support.artifacts.ROOT', Path(folder)):
            recipe.image.parent.mkdir(parents=True)
            image = b'explicit development artifact'
            recipe.image.write_bytes(image)
            recipe.image.with_suffix('.json').write_text(json.dumps(metadata(recipe, image)))
            archive = package(recipe)
            newer = replace(recipe, os_version='9.0.0')
            with self.assertRaises(ValueError):
                verify_package(archive, newer)  # Build/reuse stays checkout-bound.
            selected = package_recipe(archive, newer)
            self.assertEqual(selected.os_version, recipe.os_version)
            with staged_package(archive, selected) as staged:
                self.assertEqual(verify_image(staged, selected)['os_version'], recipe.os_version)
            with self.assertRaises(ValueError):
                package_recipe(archive, replace(newer, bsp_sha256='0' * 64))
            self.assertEqual(newer.os_version, '9.0.0')

    def test_elf_load_window_is_taken_from_the_bsp_and_not_assumed_qemu(self):
        image = bytearray(256)
        image[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<HHIQQQIHHHHHH", image, 16, 2, 183, 1, 0x40200000, 64, 128, 0, 64, 56, 1, 64, 1, 0)
        struct.pack_into("<IIQQQQQQ", image, 64, 1, 5, 0, 0x40200000, 0x40200000, 256, 4096, 4096)
        device = load()
        other = replace(device, kernel=replace(device.kernel, load_start=0x50000000, load_end=0x52000000))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "gen-kernel"
            path.write_bytes(image)
            with self.assertRaisesRegex(ValueError, "selected BSP reservation"):
                check(path, device=other)


if __name__ == "__main__":
    unittest.main()
