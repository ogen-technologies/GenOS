import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import core_preview
import gpu_scanout_result
import owned_probe
from device_support import lab_adapters


class GpuScanout(unittest.TestCase):
    def fixture(self):
        return {0x350: (0x30f, 1), 0x351: (0x13040024, 0x600),
                0x352: (0x48011000, 32768),
                0x353: (0xff36b2d9ff36b2d9, 0xff36b2d9ff36b2d9),
                0x354: (0xffdb5e37ffdb5e37, 0xffdb5e37ffdb5e37),
                0x355: ((9 << 32) | 3, 0), 0x356: (0, 0),
                0x357: ((1 << 64) - 1, 0), 0x358: (0, 0),
                0x359: (0x7f910000, 4096000), 0x35a: (0x400000, 0x48018000),
                0x35b: (1024000, (16384 << 32) | 7)}

    def identity(self):
        return {'power_close_confirmed': True, 'rail_restored_confirmed': True,
                'tile_clear_probe': {'raster_boundaries_verified': True},
                'display_update': {'quiescent_update_verified': True,
                                   'buffer_switch_verified': True, 'addresses_restored': True}}

    def test_public_mapping_does_not_grant_private_or_runtime_presentation(self):
        result = gpu_scanout_result.summarize(self.fixture(), self.identity())
        self.assertTrue(result['gpu_to_display_mapping_verified'])
        self.assertEqual(result['checked_pixels'], 1024000)
        for key in ('private_surface_retirement_verified', 'vblank_verified',
                    'persistent_compositor_verified', 'presentation_authorized', 'accelerated_ready'):
            self.assertIs(result[key], False)
        self.assertIsNone(result['physical_presentation_timestamp'])

    def test_incomplete_foreign_and_malformed_reports_fail_closed(self):
        for tag in range(0x350, 0x35c):
            for value in (None, (True, 0), (0, True), (-1, 0), (0, 1 << 64)):
                stages = self.fixture()
                if value is None: del stages[tag]
                else: stages[tag] = value
                self.assertFalse((gpu_scanout_result.summarize(stages, self.identity()) or {}).get('gpu_to_display_mapping_verified'))
        for tag in set(range(0x350, 0x35c)) - {0x351}:
            for channel in range(2):
                stages = self.fixture(); pair = list(stages[tag]); pair[channel] ^= 1; stages[tag] = tuple(pair)
                self.assertFalse(gpu_scanout_result.summarize(stages, self.identity())['gpu_to_display_mapping_verified'])

    def test_separate_gpu_and_display_proofs_are_both_mandatory(self):
        for key in self.identity():
            identity = self.identity(); del identity[key]
            self.assertFalse(gpu_scanout_result.summarize(self.fixture(), identity)['gpu_to_display_mapping_verified'])
        for key in self.identity()['display_update']:
            identity = self.identity(); identity['display_update'][key] = False
            result = gpu_scanout_result.summarize(self.fixture(), identity)
            self.assertTrue(result['output_verified'])
            self.assertFalse(result['gpu_to_display_mapping_verified'])

    def test_image_scope_is_distinct_and_permanent_marker_is_refused(self):
        marker = b'OGEN_NATIVE_GPU_SCANOUT_PUBLIC_V1'
        core_preview.require_gpu_scanout_mode(marker, True, True, 16384)
        core_preview.require_gpu_scanout_mode(b'normal OS', False)
        for raw, args in [(marker, (False,)), (marker * 2, (True, True, 16384)),
                          (b'', (True, True, 16384)), (marker, (True, False, 16384)),
                          (marker, (True, True, 8192)), (marker, (1, True, 16384)),
                          (marker, (True, True, True))]:
            with self.assertRaises(ValueError): core_preview.require_gpu_scanout_mode(raw, *args)
        scope = owned_probe.capabilities('gpu-scanout')
        for key in ('gpu_scanout', 'display_update', 'display_path', 'display_irq', 'gpu_clear'):
            self.assertIs(scope[key], True)
        for key in ('gpu_shader', 'gpu_fault', 'gpu_job_irq'):
            self.assertIs(scope[key], False)
        for kind in set(owned_probe.KINDS) - {'gpu-scanout','display-stream'}:
            self.assertIs(owned_probe.capabilities(kind)['gpu_scanout'], False)
        self.assertEqual(lab_adapters.ADAPTERS['mt6763-tablet'].gpu_scanout_offline_checks,
                         frozenset({'gpu-scanout-mapping-and-pixels'}))


if __name__ == '__main__': unittest.main()
