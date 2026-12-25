import unittest
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import charge_trial_result as result
import core_preview
import owned_probe
from device_support import lab_adapters, lab_checks


class ChargeControl(unittest.TestCase):
    @staticmethod
    def pack(raw):
        return sum(v << (8*i) for i, v in enumerate(raw))

    def fixture(self):
        raw = [8, 11, 0x9e, 0x82, 0x89, 0x87, 0x63, 0x4c, 0xa4, 0, 0x80, 0x3c]
        before = (self.pack(raw[:8]), self.pack(raw[8:]))
        stages = {0x400:(1,13), 0x401:before, 0x402:before, 0x403:(127,13),
                  0x404:(5,0), 0x405:(13*result.HZ,0), 0x406:(0,0)}
        for i in range(13):
            conf = [4,11 | (16 if i else 0),0x84,0,0x58,0x99,0x66,0x0c]
            stages.update({0x420+i*4:(58449 | 33700<<16 | 35955<<32 | 65530<<48, 10000+i*result.HZ),
                           0x421+i*4:((1<<64)-1300,25), 0x422+i*4:(self.pack(conf),before[1]),
                           0x423+i*4:(0,0)})
        return stages

    def test_grouped_success_does_not_promote_permanent_charging_or_gpu(self):
        r = result.summarize(self.fixture(), True)
        self.assertTrue(r['status_consistent']); self.assertTrue(r['control_verified'])
        self.assertEqual(len(r['samples']),13)
        for key in ('native_charging_qualified','native_protections_qualified','installation_admitted','user_volume_available'):
            self.assertIs(r[key],False)
        for match in (False, 1, None): self.assertIsNone(result.summarize(self.fixture(),match))

    def test_missing_malformed_reordered_or_unrestored_evidence_never_passes(self):
        for tag in self.fixture():
            for bad in (None,(True,0),(0,True),(-1,0),(0,1<<64),(0,)):
                s=self.fixture()
                if bad is None: del s[tag]
                else: s[tag]=bad
                self.assertFalse((result.summarize(s,True)or{}).get('control_verified'))
        for tag,pair in ((0x403,(123,13)),(0x404,(5,1)),(0x406,(1,0)),(0x425,(0,45)),
                         (0x423,(0,1)),(0x420,(1,1)),(0x421,(1200,25)),(0x452,(0,0))):
            self.assertFalse(result.summarize({**self.fixture(),tag:pair},True)['control_verified'])

    def test_distinct_write_scope_cannot_borrow_reader_or_gpu_authority(self):
        scope=owned_probe.capabilities('charge-trial')
        self.assertEqual({k for k,v in scope.items()if v},{'charge_trial','charger_read'})
        for kind in owned_probe.KINDS:
            self.assertIs(owned_probe.capabilities(kind)['charge_trial'],kind=='charge-trial')
        core_preview.require_charge_trial_mode(b'OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V1',True)
        marker=b'OGEN_NATIVE_LAB_USB_CHARGE_REPORT_SHORT_V1'
        core_preview.require_lab_usb_mode(marker,True,True,False,True,False,True)
        for args in ((True,True,False,True,False,False),(True,True,False,True,True,True),
                     (True,True,False,False,False,True),(True,False,False,True,False,True)):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_mode(marker,*args)
        with self.assertRaises(ValueError):core_preview.require_charge_trial_mode(b'OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V1',False)
        adapter=lab_adapters.ADAPTERS['mt6763-tablet']
        self.assertIn('bounded-charge-control-models',adapter.charge_trial_offline_checks)
        self.assertNotIn('bounded-charge-control-models',adapter.charger_read_offline_checks)

    def test_deferred_service_requires_sleep_dark_phase_and_backlight_return(self):
        stages={**self.fixture(),0x400:(2,13),0x407:(1000,250),
                0x408:(6*result.HZ+10001,12*result.HZ+130000),0x409:(result.HZ//10,1)}
        r=result.summarize(stages,True)
        self.assertTrue(r['control_verified']);self.assertTrue(r['deferred_service']['verified'])
        self.assertFalse(r['dark_current']['net_charge_observed'])
        for tag,bad in ((0x407,(0,0)),(0x408,(0,0)),(0x409,(1,0)),(0x409,(20*result.HZ,1))):
            self.assertFalse(result.summarize({**stages,tag:bad},True)['control_verified'])
            missing=dict(stages);del missing[tag]
            self.assertFalse(result.summarize(missing,True)['control_verified'])
        core_preview.require_charge_trial_mode(b'OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V2',True)
        with self.assertRaises(ValueError):
            core_preview.require_charge_trial_mode(b'OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V1 OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V2',True)

if __name__=='__main__':unittest.main()
