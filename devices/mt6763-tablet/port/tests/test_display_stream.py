import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import scanout_stream_result
from device_support import lab_adapters


class DisplayStream(unittest.TestCase):
    def fixture(self):
        return {0x360: (1, 3), 0x361: (60, (31 << 32) | 7),
                0x362: (400000, 450000), 0x363: (0x14008fa0, 0x7f910000)}

    def identity(self):
        return {'gpu_scanout': {'gpu_to_display_mapping_verified': True},
                'display_interrupts': {'configuration_restored': True}}

    def test_public_stream_is_not_a_private_renderer_or_fps_measure(self):
        r = scanout_stream_result.summarize(self.fixture(), self.identity())
        self.assertTrue(r['public_stream_verified'])
        self.assertEqual(r['completed_switches'], 60)
        for key in ('private_pixels_available', 'persistent_gpu_renderer_verified',
                    'private_surface_retirement_verified', 'accelerated_ready'):
            self.assertIs(r[key], False)
        self.assertIsNone(r['physical_presentation_timestamp'])

    def test_incomplete_invalid_or_failed_reports_cannot_pass(self):
        for tag in range(0x360, 0x364):
            for pair in (None, (True, 0), (0, True), (-1, 0), (0, 1 << 64)):
                stages = self.fixture()
                if pair is None: del stages[tag]
                else: stages[tag] = pair
                self.assertFalse((scanout_stream_result.summarize(stages, self.identity()) or {}).get('public_stream_verified'))
        for tag, pair in [(0x360, (2, 3)), (0x360, (1, 0x10003)),
                          (0x361, (59, (31 << 32) | 7)), (0x361, (60, (15 << 32) | 7)),
                          (0x361, (60, (31 << 32) | 3)), (0x362, (0, 1)),
                          (0x362, (5, 4)), (0x362, (5, 1300000))]:
            stages = {**self.fixture(), tag: pair}
            self.assertFalse(scanout_stream_result.summarize(stages, self.identity())['public_stream_verified'])
        for key in self.identity():
            identity = self.identity(); del identity[key]
            self.assertFalse(scanout_stream_result.summarize(self.fixture(), identity)['public_stream_verified'])

    def test_stream_has_explicit_image_scope_and_cannot_be_installed(self):
        marker = b'OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V1'
        core_preview.require_display_stream_mode(marker, True, True)
        core_preview.require_display_stream_mode(b'ordinary', False)
        for raw, args in [(marker, (False,)), (marker * 2, (True, True)),
                          (b'', (True, True)), (marker, (True, False)),
                          (marker, (1, True)), (marker, (True, 1))]:
            with self.assertRaises(ValueError): core_preview.require_display_stream_mode(raw, *args)
        scope = owned_probe.capabilities('display-stream')
        for key in ('display_stream', 'gpu_scanout', 'display_update', 'display_path', 'display_irq', 'gpu_clear'):
            self.assertIs(scope[key], True)
        for key in ('gpu_shader', 'gpu_fault', 'gpu_job_irq'):
            self.assertIs(scope[key], False)
        for kind in set(owned_probe.KINDS) - {'display-stream'}:
            self.assertIs(owned_probe.capabilities(kind)['display_stream'], False)
        self.assertEqual(lab_adapters.ADAPTERS['mt6763-tablet'].display_stream_offline_checks,
                         frozenset({'display-stream-lifecycle'}))

    def live(self):
        return {**self.fixture(), 0x360: (2, 3), 0x364: (180, 6144648),
                0x365: (1000, 2000), 0x366: (32768, 1)}

    def test_v2_requires_changing_gpu_pixels_one_as_and_both_owners(self):
        r = scanout_stream_result.summarize(self.live(), self.identity())
        self.assertTrue(r['persistent_public_gpu_rendering_verified'])
        self.assertEqual(r['checked_pixels'], 6144648)
        self.assertEqual(r['address_space_activations'], 1)
        self.assertFalse(r['persistent_gpu_renderer_verified'])
        self.assertFalse(r['accelerated_ready'])
        self.assertFalse(scanout_stream_result.summarize(self.fixture(), self.identity())['persistent_public_gpu_rendering_verified'])
        for tag in range(0x364, 0x367):
            for bad in (None, (True, 1), (1, True), (-1, 1), (1, 1 << 64), (0, 0)):
                stages = self.live()
                if bad is None: del stages[tag]
                else: stages[tag] = bad
                self.assertFalse(scanout_stream_result.summarize(stages, self.identity())['public_stream_verified'])
        for tag, pair in [(0x364, (179, 6144648)), (0x364, (180, 6144647)),
                          (0x365, (2, 1)), (0x365, (1, 32500000)),
                          (0x366, (16384, 1)), (0x366, (32768, 60))]:
            self.assertFalse(scanout_stream_result.summarize({**self.live(), tag: pair}, self.identity())['public_stream_verified'])

    def test_v2_image_cannot_hide_tables_or_enter_a_v1_or_permanent_scope(self):
        marker = b'OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V2'
        core_preview.require_display_stream_mode(marker, True, True, 2, 32768)
        for args in [(False,), (True, True), (True, True, 2, 0),
                     (True, True, 2, 16384), (True, True, 1, 32768),
                     (True, True, True, 32768), (True, True, 2, True)]:
            with self.assertRaises(ValueError): core_preview.require_display_stream_mode(marker, *args)
        with self.assertRaises(ValueError):
            core_preview.require_display_stream_mode(marker + b'OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V1', True, True, 2, 32768)


if __name__ == '__main__': unittest.main()
