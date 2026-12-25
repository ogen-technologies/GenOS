"""Reference termination evidence never stands in for native qualification."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import reference_evidence as power
import maintenance_evidence


def capture():
    return {'samples':[{'voltage_uv':4205000,'current_ua':v,'temperature_deci_c':240,
                        'status':2,'usb_online':1,'health':1} for v in (-500,500,-2000)],
            'charger_log_source':'retained-kernel-cached-register-log',
            'charger_log':[{'identity':60,'voltage':89,'status':188,'control':27,'timer':135,
                            'age_ms':age,'stage':9,'result':0} for age in (3806,3873,3903)]}


class TerminatedReference(unittest.TestCase):
    def test_stable_charging_ui_label_does_not_override_exact_controller_termination(self):
        parsed=capture()
        for sample in parsed['samples']:sample.update(status=1,voltage_uv=4232000)
        for log in parsed['charger_log']:log.update(timer=0x81)
        for scope in ({'resident_release_trial':True},{'reference_baseline_only':True}):
            review=power.power_review(parsed,**scope)
            self.assertEqual(review['issues'],())
            self.assertEqual(review['mode'],'terminated-reference-charge')
            self.assertIn('reference-firmware-charging-label-with-controller-termination',review['advisories'])
        for change in ({'current_ua':50001},{'current_ua':-50001},{'status':0},
                       {'status':2},{'status':3},{'status':4},{'usb_online':0}):
            invalid=deepcopy(parsed);invalid['samples'][1].update(change)
            self.assertTrue(power.power_review(invalid,resident_release_trial=True)['issues'],change)
        for key,value in (('charger_log_source','claimed'),('charger_log',None)):
            invalid=deepcopy(parsed);invalid[key]=value
            self.assertTrue(power.power_review(invalid,resident_release_trial=True)['issues'])
        invalid=deepcopy(parsed)
        for log in invalid['charger_log']:log['status']=0xb4
        self.assertIn('reference-power-active-charge-current-not-established',
                      power.power_review(invalid,resident_release_trial=True)['issues'])

    def test_full_requires_controller_current_voltage_and_temperature_consistency(self):
        valid=capture()
        review=power.power_review(valid,short_usb_trial=True)
        self.assertEqual(review['mode'],'terminated-reference-charge')
        self.assertEqual(review['issues'],())
        self.assertEqual(review['fresh_voltage_reference_uv'],(4205000,4205000))
        for change in ({'voltage_uv':3999999},{'voltage_uv':4500001},{'voltage_uv':4305001},
                       {'current_ua':50001},{'current_ua':-50001},{'status':1},{'status':3},
                       {'temperature_deci_c':401},{'temperature_deci_c':99},
                       {'temperature_deci_c':261},{'usb_online':0},{'health':2},
                       {'health':True},{'current_ua':None}):
            parsed=deepcopy(valid);parsed['samples'][2].update(change)
            review=power.power_review(parsed,short_usb_trial=True)
            self.assertTrue(review['issues'],change)
            self.assertIsNone(review['fresh_voltage_reference_uv'])

    def test_regulation_precision_is_not_used_as_independent_adc_accuracy(self):
        for voltage in (4221000,4221001,4230000):
            parsed=capture()
            for sample in parsed['samples']:sample['voltage_uv']=voltage
            review=power.power_review(parsed,short_usb_trial=True)
            self.assertEqual(review['issues'],())
            self.assertEqual(review['fresh_voltage_reference_uv'],(voltage,voltage))
            self.assertIn('reference-adc-accuracy-unqualified',review['advisories'])
            self.assertEqual('reference-adc-above-charger-regulation-band' in review['advisories'],voltage>4221000)
            for scope in (False,None,1,'true'):
                other=power.power_review(parsed,short_usb_trial=scope)
                self.assertIn('reference-power-controller-state-requires-short-usb-trial',other['issues'])
                self.assertIsNone(other['fresh_voltage_reference_uv'])

    def test_fresh_reserve_is_separate_from_historical_recovery_mode_voltage(self):
        check=maintenance_evidence.voltage_consistent
        for voltage in (3700,4043,4129,4130,4222,4230,4250):
            self.assertTrue(check(voltage,(4230000,4230000)))
        for voltage in (4251,4330,4331,4501,3699,True,None):
            self.assertFalse(check(voltage,(4230000,4230000)))
        for pair in ((True,4230000),(4230000,4220000),(4230000,4330001),
                     (3699999,3750000),(4500000,4500001),[4230000,4230000]):
            self.assertFalse(check(4230,pair))
        self.assertFalse(check(4230))
        # Actual Recovery4169mV at ~1A followed by fresh LK4043mV. The old
        # cross-mode +/-100mV rule blocked a valid reserve. A later increase
        # after recharge also must not be judged against an older baseline.
        self.assertTrue(check(4043,(4169000,4169000)))
        self.assertTrue(check(4169,(3800000,3810000)))
        self.assertTrue(check(4200))
        self.assertFalse(check(4201)) # Legacy path retains its narrower scope.

    def test_active_constant_voltage_charge_is_supported_but_inconsistent_labels_fail(self):
        parsed=capture()
        for sample in parsed['samples']:sample.update(status=1,current_ua=170000,voltage_uv=4218000)
        for log in parsed['charger_log']:log['status']=0xb4
        review=power.power_review(parsed,short_usb_trial=True)
        self.assertEqual(review['mode'],'active-reference-charge')
        self.assertEqual(review['issues'],())
        self.assertEqual(review['fresh_voltage_reference_uv'],(4218000,4218000))
        for state,current in ((2,170000),(1,-1),(1,2000001)):
            invalid=deepcopy(parsed);invalid['samples'][1].update(status=state,current_ua=current)
            self.assertTrue(power.power_review(invalid,short_usb_trial=True)['issues'])
        # A transition across the observation window requires a settled reading.
        parsed['charger_log'][1]['status']=0xbc
        self.assertTrue(power.power_review(parsed,short_usb_trial=True)['issues'])
        for sample in parsed['samples']:sample['voltage_uv']=3900000
        self.assertIn('reference-power-controller-state-not-established',
                      power.power_review(parsed,short_usb_trial=True)['issues'])

    def test_stale_foreign_partial_and_failed_logs_do_not_establish_termination(self):
        # Only the two completely reviewed reference settings are supported.
        for change in ({'identity':61},{'identity':0},{'voltage':0x61},{'status':0xb4},
                       {'status':0xb8},{'status':0xbe},{'status':0xbd},{'control':0x3b},
                       {'timer':7},{'age_ms':10000},{'age_ms':-1},{'age_ms':True},
                       {'stage':1,'result':-13},{'result':-6},{'identity':None}):
            parsed=capture();parsed['charger_log'][1].update(change)
            review=power.power_review(parsed,short_usb_trial=True)
            self.assertEqual(review['mode'],'active-reference-charge',change)
            self.assertTrue(review['issues'])
            self.assertIsNone(review['fresh_voltage_reference_uv'])
        for replacement in (None,[],capture()['charger_log'][:2]):
            parsed=capture();parsed['charger_log']=replacement
            self.assertTrue(power.power_review(parsed)['issues'])
        parsed=capture();parsed['charger_log_source']='claimed-hardware-success'
        self.assertTrue(power.power_review(parsed)['issues'])

    def test_reviewed_reference_81_timer_is_not_native_protection_or_a_wider_native_limit(self):
        parsed=capture()
        for sample in parsed['samples']:sample.update(status=1,current_ua=384300,voltage_uv=4280000)
        for log in parsed['charger_log']:log.update(timer=0x81,status=0xb4)
        baseline=power.power_review(parsed,reference_baseline_only=True)
        self.assertEqual(baseline['issues'],())
        self.assertIsNone(baseline['fresh_voltage_reference_uv'])
        self.assertIn('reference-baseline-does-not-qualify-native-power',baseline['advisories'])
        resident=power.power_review(parsed,resident_release_trial=True)
        self.assertEqual(resident['issues'],())
        self.assertEqual(resident['fresh_voltage_reference_uv'],(4280000,4280000))
        self.assertFalse(maintenance_evidence.voltage_consistent(4280,(4280000,4280000)))
        self.assertTrue(maintenance_evidence.voltage_consistent(4250,(4280000,4280000)))
        for timer in (0x80,0x83,0x85,0x89,0x99,0xc1,True):
            with self.subTest(timer=timer):
                invalid=deepcopy(parsed);invalid['charger_log'][1]['timer']=timer
                self.assertIn('reference-power-controller-state-not-established',
                              power.power_review(invalid,resident_release_trial=True)['issues'])
