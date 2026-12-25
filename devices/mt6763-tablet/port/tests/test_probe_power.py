import sys
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'scripts'))
import probe_power
from device_support.fastboot import FastbootError


class ProbePower(unittest.TestCase):
    def test_reserve_is_not_percentage_or_a_fresh_measurement(self):
        for mv, soc, admitted in ((3520, 'yes', False), (3699, 'yes', False),
                                  (3700, 'yes', True), (4200, 'no', False), (4200, 'yes', True)):
            with self.subTest(mv=mv, soc=soc):
                t = Mock();t.getvar.side_effect = [f'{mv}mV', soc]
                observation = probe_power.observe(t)
                self.assertEqual(observation['probe_admitted'], admitted)
                self.assertEqual(observation['voltage_mv'], mv)
                self.assertFalse(observation['fresh_measurement_confirmed'])
                self.assertEqual(observation['voltage_semantics'], 'cached-at-fastboot-initialization')
                self.assertEqual(observation['soc_ok_semantics'], 'literal-yes-not-a-health-measurement')
                self.assertNotIn('percentage', observation)
                self.assertEqual(t.getvar.call_count, 2)
                t.run.assert_not_called()

    def test_unknown_malformed_or_absent_observations_fail_closed(self):
        for voltage, soc in (('3.8V', 'yes'), ('3800', 'yes'), ('3800mV\n', 'yes'),
                             ('9999mV', 'yes'), ('0000mV', 'yes'), ('3800mV', 'true'),
                             ('3800mV', ''), (None, 'yes')):
            with self.subTest(voltage=voltage, soc=soc):
                t = Mock();t.getvar.side_effect = [voltage, soc]
                self.assertFalse(probe_power.observe(t)['probe_admitted'])
                t.run.assert_not_called()
        for error in (FastbootError('unsupported'), OSError('detached'),
                      subprocess.TimeoutExpired('read only', 8)):
            t = Mock();t.getvar.side_effect = error
            self.assertFalse(probe_power.observe(t)['probe_admitted'])
            self.assertEqual(t.getvar.call_count, 1)

    def test_only_actual_fastboot_power_refusal_suppresses_automatic_retry(self):
        message = "Sending 'boot' (516 KB) FAILED (remote: 'low power, need battery charging.')"
        self.assertTrue(probe_power.refused(FastbootError(message)))
        self.assertFalse(probe_power.refused(RuntimeError(message)))
        self.assertFalse(probe_power.refused(FastbootError('USB connection lost')))


if __name__ == '__main__':unittest.main()
