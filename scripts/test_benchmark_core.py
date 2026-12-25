import json
from pathlib import Path
import tempfile
import unittest

from benchmark_core import snapshot
from device_support.artifacts import metadata
from device_support.recipe import resolve_recipe


class BenchmarkSnapshotTests(unittest.TestCase):
    def test_rebuilding_original_cannot_change_measured_baseline(self):
        recipe = resolve_recipe("qemu-virt", "gic3", "phone-qhd")
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            source = folder / "kernel"
            source.write_bytes(b"old")
            source.with_suffix(".json").write_text(json.dumps(metadata(recipe, b"old")))
            pinned = snapshot(source, folder / "baseline", recipe.display, 3)
            source.write_bytes(b"new")
            source.with_suffix(".json").write_text(json.dumps(metadata(recipe, b"new")))
            self.assertEqual(pinned.read_bytes(), b"old")
            self.assertEqual(json.loads(pinned.with_suffix(".json").read_text()), metadata(recipe, b"old"))

    def test_incoherent_image_and_manifest_never_become_a_baseline(self):
        recipe = resolve_recipe("qemu-virt", "gic3", "phone-qhd")
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            source = folder / "kernel"
            source.write_bytes(b"new")
            source.with_suffix(".json").write_text(json.dumps(metadata(recipe, b"old")))
            with self.assertRaises(ValueError):
                snapshot(source, folder / "baseline", recipe.display, 3)


if __name__ == "__main__":
    unittest.main()
