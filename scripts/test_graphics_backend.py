import unittest
from unittest.mock import patch
from graphics_backend import guest_failed, resolve_graphics
from qemu_common import command
from device_support.recipe import resolve_recipe


class GraphicsBackendTests(unittest.TestCase):
    def test_guest_boot_marker_does_not_hide_a_host_shader_failure(self):
        healthy = b"GRAPHICS: virgl\nBOOT_READY\n"
        self.assertFalse(guest_failed(healthy))
        for marker in (b"Illegal shader", b"Shader failed to compile", b"Dropping rendering"):
            self.assertTrue(guest_failed(marker + b"\n" + healthy))
            self.assertTrue(guest_failed(healthy + marker))

    def test_explicit_gpu_never_silently_downgrades(self):
        with patch("device_support.qemu_graphics.probe", return_value=(False, "unavailable")):
            with self.assertRaises(ValueError):
                resolve_graphics("virgl", "/dev/dri/renderD128")
            self.assertEqual(resolve_graphics("auto", "/dev/dri/renderD128")[0], "ramfb")

    def test_ramfb_does_not_probe_or_require_dri(self):
        with patch("device_support.qemu_graphics.probe") as probe:
            self.assertEqual(resolve_graphics("ramfb")[0], "ramfb")
            probe.assert_not_called()

    def test_gpu_selection_uses_verified_node_and_mmio_device(self):
        with patch("device_support.qemu_graphics.probe", return_value=(True, "ready")):
            self.assertEqual(resolve_graphics("auto", "/dev/dri/renderD129")[:2],
                             ("virgl", "/dev/dri/renderD129"))
        with patch.dict("os.environ", {"QEMU":"/qemu", "GEN_OS_DISK":"", "GEN_OS_NETWORK":"0"}), \
                patch("qemu_common.recipe_for_image", return_value=resolve_recipe()), \
                patch("device_support.qemu.verify_image"):
            args=command("/kernel", graphics="virgl")
            self.assertIn("virtio-gpu-gl-device,max_hostmem=256M",args)
            self.assertNotIn("ramfb,use-legacy-x86-rom=off",args)
            self.assertIn("256M",args)


if __name__ == "__main__":
    unittest.main()
