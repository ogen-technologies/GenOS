import sys
from pathlib import Path
import unittest
sys.path[:0]=[str(Path(__file__).resolve().parents[2])]
import status_result

class StatusResult(unittest.TestCase):
    def test_unmatched_or_partial_data_never_become_hardware_observations(self):
        self.assertIsNone(status_result.summarize({0x1c0:(1794142457,0)},False))
        r=status_result.summarize({},True)
        self.assertIsNone(r['utc_seconds']);self.assertIsNone(r['battery_millivolts']);self.assertIsNone(r['cpu_render_timing'])
    def test_real_units_and_stage_times_are_distinct_from_percentage_or_vsync(self):
        r=status_result.summarize({0x1c0:(1794142457,0),0x1c1:(4119,1),0x1b0:(2,900),0x1b2:(60,5_000_000),0x1b3:(5000,2500),0x1b4:(4000,90)},True)
        self.assertEqual(r['battery_millivolts'],4119);self.assertTrue(r['external_power']);self.assertIsNone(r['battery_percent'])
        self.assertEqual(r['cpu_render_timing']['scale_mean_us'],2500);self.assertFalse(r['cpu_render_timing']['vsync_measured'])
    def test_estimated_level_and_pwm_ack_never_claim_a_calibrated_gauge_or_physical_light(self):
        r=status_result.summarize({0x1c3:(11,1),0x1c2:(65,0)},True)
        self.assertEqual(r['battery_percent'],11);self.assertTrue(r['battery_estimated'])
        self.assertFalse(r['hardware_fuel_gauge_calibrated']);self.assertFalse(r['backlight']['on'])
        self.assertEqual(r['backlight']['brightness'],65);self.assertFalse(r['backlight']['physical_light_observed'])
        for panel in (0,101,512,-1):self.assertIsNone(status_result.summarize({0x1c2:(panel,0)},True)['backlight']['on'])
