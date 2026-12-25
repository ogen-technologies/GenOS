import sys
from pathlib import Path
import unittest
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
from reference_result import parse


class ReferenceResult(unittest.TestCase):
    def setUp(self):
        self.plan={'session':'ab'*16,'boot_sha256':'cd'*32,'boot_bytes':968704}
        self.report=('OGEN REF FINAL '+'ab'*16+'\nSandbox: 1  BOOT bytes: 968704\nBOOT match: 1\n'
                     +'SHA A: '+'cd'*16+'\nSHA B: '+'cd'*16+'\n'
                     +'\n'.join(f'S{i}: 3763000 150000 270 1 1 1' for i in range(3))).encode()

    def test_digest_and_raw_fields_remain_observations_without_admission(self):
        result=parse(self.report,self.plan)
        self.assertTrue(result['boot_readback_matches']);self.assertTrue(result['all_sensors_present'])
        self.assertEqual(result['samples'][0]['current_ua'],150000)
        self.assertFalse(result['reference_charge_qualified']);self.assertFalse(result['gpu_qualified'])
        self.assertFalse(result['native_charge_qualified']);self.assertFalse(result['hardware_authenticated'])

    def test_unknown_and_negative_measurements_are_preserved_not_promoted(self):
        result=parse(self.report.replace(b'150000',b'-150000').replace(b'270',b'-'),self.plan)
        self.assertFalse(result['all_sensors_present'])
        self.assertEqual(result['samples'][1]['current_ua'],-150000)
        self.assertIsNone(result['samples'][1]['temperature_deci_c'])

    def test_false_hash_success_truncation_duplicate_and_cross_session_are_rejected(self):
        for changed in (self.report.replace(b'cd'*16,b'ef'*16,1),
                        self.report.replace(b'ab'*16,b'ef'*16),self.report.replace(b'S2:',b'S1:'),
                        self.report.replace(b'Sandbox: 1',b'Sandbox: 0'),
                        self.report.replace(b'BOOT bytes: 968704',b'BOOT bytes: 512'),
                        self.report.replace(b'BOOT match: 1',b'BOOT match: 0'),
                        self.report+b'\nwipe_cache',self.report+b'\nS2: 3763000 150000 270 1 1 1',
                        self.report.rsplit(b'\n',1)[0]):
            with self.subTest(changed=changed),self.assertRaises(ValueError):parse(changed,self.plan)

    def test_missing_readback_is_a_valid_failure_not_a_pass(self):
        lines=[line for line in self.report.splitlines() if not line.startswith(b'SHA ')]
        raw=b'\n'.join(lines).replace(b'BOOT match: 1',b'BOOT match: 0 - lecture indisponible')
        result=parse(raw,self.plan)
        self.assertFalse(result['boot_readback_matches']);self.assertIsNone(result['boot_sha256'])

    def test_charger_registers_require_the_prepared_profile_without_admitting_charge(self):
        plan={**self.plan,'profile':'charger-readback'}
        raw=self.report.replace(b'270 1 1 1',b'270 1 1 1 | C: 20 128 44 27 143 128 20')
        result=parse(raw,plan)
        self.assertEqual(result['charger_registers'][0],{
            'identity_before':20,'voltage_before':128,'status':44,'control':27,
            'timer':143,'voltage_after':128,'identity_after':20})
        self.assertFalse(result['reference_charge_qualified'])
        self.assertFalse(result['charger_configuration_changed'])
        self.assertFalse(result['charger_configuration_qualified'])
        with self.assertRaises(ValueError):parse(raw,self.plan)
        with self.assertRaises(ValueError):parse(self.report,plan)
        for altered in (raw.replace(b'143',b'256'),raw.replace(b'143',b'-1'),
                        raw.replace(b'128 20',b'128'),raw.replace(b'S2:',b'S1:')):
            with self.assertRaises(ValueError):parse(altered,plan)
        result=parse(raw.replace(b'128',b'-'),plan)
        self.assertIsNone(result['charger_registers'][2]['voltage_before'])
        detailed=raw.replace(b'143 128 20',b'143 128 20 | E: 9 0')
        result=parse(detailed,{**plan,'charger_report_schema':2})
        self.assertEqual(result['charger_access'],[{'stage':9,'result':0}]*3)
        with self.assertRaises(ValueError):parse(raw,{**plan,'charger_report_schema':2})
        with self.assertRaises(ValueError):parse(detailed,plan)

    def test_cached_charger_logs_bind_source_freshness_and_complete_failure(self):
        plan={**self.plan,'profile':'charger-log','charger_log_schema':1}
        raw=self.report.replace(b'270 1 1 1',b'270 1 1 1 | L: 60 88 44 27 143 1000 | E: 9 0')
        result=parse(raw,plan)
        self.assertEqual(result['charger_log'][0],{'identity':60,'voltage':88,'status':44,
            'control':27,'timer':143,'age_ms':1000,'stage':9,'result':0})
        self.assertEqual(result['charger_log_source'],'retained-kernel-cached-register-log')
        self.assertFalse(result['charger_configuration_qualified'])
        self.assertNotIn('charger_registers',result)
        for changed in (raw.replace(b'60 88',b'256 88'),raw.replace(b'143 1000',b'143 30001'),
                        raw.replace(b'E: 9 0',b'E: 1 -13'),raw.replace(b'E: 9 0',b'E: 9 -13'),
                        raw.replace(b'143 1000',b'143 -'),raw.replace(b'S2:',b'S1:')):
            with self.assertRaises(ValueError):parse(changed,plan)
        failed=raw.replace(b'60 88 44 27 143 1000 | E: 9 0',b'- - - - - - | E: 1 -13')
        self.assertEqual(parse(failed,plan)['charger_log'][0]['result'],-13)
        with self.assertRaises(ValueError):parse(raw,self.plan)
        with self.assertRaises(ValueError):parse(raw,{**plan,'charger_log_schema':True})
        renewed={**plan,'charger_log_schema':2}
        self.assertEqual(parse(raw,renewed)['charger_log'],result['charger_log'])
        interrupted=raw.replace(b'60 88 44 27 143 1000 | E: 9 0',b'- - - - - - | E: 4 -4')
        self.assertEqual(parse(interrupted,renewed)['charger_log'][0]['stage'],4)
        with self.assertRaises(ValueError):parse(interrupted,plan)
        with self.assertRaises(ValueError):parse(interrupted.replace(b'E: 4 -4',b'E: 4 0'),renewed)

    def test_full_cached_register_dump_keeps_the_same_protected_tail_and_no_safety_grant(self):
        plan={**self.plan,'profile':'charger-log','charger_log_schema':3}
        raw=self.report.replace(b'270 1 1 1',b'270 1 1 1 | H: 00112233445566778899aabb 1000 | E: 9 0')
        result=parse(raw,plan)
        self.assertEqual(result['charger_register_dump'],[[i*17 for i in range(12)]]*3)
        self.assertEqual(result['charger_log'][0],{'identity':187,'voltage':68,'status':136,
                         'control':17,'timer':85,'age_ms':1000,'stage':9,'result':0})
        self.assertFalse(result['native_charge_qualified'])
        self.assertFalse(result['charger_configuration_qualified'])
        self.assertEqual(len(raw.splitlines()),len(self.report.splitlines()))
        for changed in (raw.replace(b'001122',b'0011'),raw.replace(b'001122',b'0011--'),
                        raw.replace(b'001122',b'0011zz'),raw.replace(b'E: 9 0',b'E: 1 -13'),
                        raw.replace(b'1000',b'30001')):
            with self.assertRaises(ValueError):parse(changed,plan)
        failed=raw.replace(b'00112233445566778899aabb 1000 | E: 9 0',b'------------------------ - | E: 1 -13')
        result=parse(failed,plan)
        self.assertEqual(result['charger_register_dump'],[[None]*12]*3)
        self.assertEqual(result['charger_log'][0]['result'],-13)
        with self.assertRaises(ValueError):parse(raw,{**plan,'charger_log_schema':2})


if __name__=='__main__':unittest.main()
