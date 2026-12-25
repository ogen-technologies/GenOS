import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from dataclasses import asdict
from unittest.mock import patch

from display_profiles import CATALOG, Display, image_path, resolve, verify_image
from build_kernel import build
from device_support.recipe import resolve_recipe
from device_support.artifacts import metadata as artifact_metadata


class DisplayProfiles(unittest.TestCase):
    def test_desktop_is_explicit_native_geometry_and_counted_reservations(self):
        for size, expected in [("800x600",9995776),("1280x800",21147776),("1600x1000",32955776)]:
            display=resolve(size,"desktop")
            self.assertEqual(display.logical_width,display.width)
            self.assertEqual(display.logical_height,display.height)
            self.assertEqual(display.compositor_bytes,expected)
            self.assertLessEqual(expected,display.compositor_budget)
            self.assertEqual(display.presentation_budget,8*1048576)
        for size in ["1281x800","799x600","800x599","1604x1000","800x1000"]:
            with self.assertRaises(ValueError):resolve(size,"desktop")
    def test_presets_aliases_and_custom_modes_share_validation(self):
        for name, profile in CATALOG["profiles"].items():
            layout=profile.get("layout","adaptive")
            self.assertEqual(resolve(name,layout), resolve(profile["size"],layout))
        self.assertEqual(resolve("1200x2600").logical_height, 1040)
        self.assertEqual(resolve("phone-fhd").logical_height, 1068)
        self.assertEqual(resolve("phone-fhd", "classic").logical_height, 800)
        self.assertEqual(resolve("phone-qhd").dma_bytes, 18 * 1048576)

    def test_full_hd_desktop_keeps_native_scanout_and_existing_memory_budgets(self):
        display=resolve("pc-fhd","desktop")
        self.assertEqual((display.width,display.height),(1920,1080))
        self.assertEqual((display.logical_width,display.logical_height),(1280,720))
        self.assertEqual(display.framebuffer_bytes,8294400)
        self.assertLessEqual(display.framebuffer_bytes,8*1048576)
        self.assertEqual(display.compositor_bytes,19048576)
        self.assertLessEqual(display.compositor_bytes,32*1048576)
        self.assertEqual(display.presentation_budget,8*1048576)
        self.assertIn("interface 150 %",display.describe())
        with self.assertRaises(ValueError):resolve("1920x1200","desktop")

    def test_ultrawide_has_its_own_explicit_budgets_and_exact_native_scanout(self):
        d=resolve("pc-ultrawide","desktop")
        self.assertEqual((d.width,d.height),(3440,1440))
        self.assertEqual((d.logical_width,d.logical_height),(2292,960))
        self.assertEqual(d.framebuffer_bytes,19814400)
        self.assertEqual(d.compositor_bytes,45262336)
        self.assertEqual(d.compositor_budget,48*1048576)
        self.assertLessEqual(d.compositor_bytes,d.compositor_budget)
        self.assertEqual(d.presentation_budget,8*1048576)
        for size in ("3440x1444","3444x1440","3840x2160"):
            with self.assertRaises(ValueError):resolve(size,"desktop")

    def test_invalid_modes_never_start_a_build(self):
        with patch("build_kernel.subprocess.run") as process:
            for value in ["480x0", "2160x4096", "2400x1080", "480x2000", "unknown", "../foo", "1080x2400;whoami", "999999999x999999999"]:
                with self.subTest(value=value), self.assertRaises(ValueError):
                    build(screen=value)
            process.assert_not_called()
        with self.assertRaises(ValueError):
            resolve("phone-hd", "unbounded")

    def test_profiles_and_fault_probes_have_distinct_boot_images(self):
        paths = {image_path(resolve(screen, layout), gic, variant)
                 for screen in ["dev", "tablet", "phone-fhd", "phone-qhd"]
                 for layout in ["adaptive", "classic"]
                 for gic in [2, 3]
                 for variant in ["normal", "probe-write-text"]}
        self.assertEqual(len(paths), 32)
        with self.assertRaises(ValueError):
            image_path(resolve("dev"), variant="../normal")

    def test_launcher_rejects_stale_partial_or_changed_images(self):
        display = Display(1080, 2400)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "gen-kernel"
            with self.assertRaises(ValueError):
                verify_image(path, display)
            path.write_bytes(b"test image")
            metadata = artifact_metadata(resolve_recipe(screen=display.size), path.read_bytes())
            path.with_suffix(".json").write_text(json.dumps(metadata))
            verify_image(path, display)
            with self.assertRaises(ValueError):
                verify_image(path, resolve("phone-qhd"))
            path.write_bytes(b"another image")
            with self.assertRaises(ValueError):
                verify_image(path, display)


if __name__ == "__main__":
    unittest.main()
