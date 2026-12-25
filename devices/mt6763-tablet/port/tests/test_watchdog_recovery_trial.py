import copy
from pathlib import Path
import sys
import unittest
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import recovery_trial_result as result
from device_support.lab_adapters import ADAPTERS


class WatchdogRecoveryTrial(unittest.TestCase):
    def setUp(self):
        self.stages={0x4e3:(0x5d,0x5000),0x4e4:(0,3)}
        self.runtime={'runtime_verified':True,'recovery_guard':{'owned_latch_cycle_verified':True}}
        self.connection={'status':'enumerated','unit_selector_sha256':'selected','device_mutations':False,
            'matches':[{'physical_usb_port':'3-2','selected_by':'unit-serial',
                        'adb_interface_declared':True,'fastboot_interface_declared':False}]}

    def test_return_observation_is_not_yet_a_qualified_fallback_or_installation(self):
        r=result.result(self.stages,True,self.runtime,self.connection,'selected','3-2',65000)
        self.assertTrue(r['original_serial_adb_return_observed'])
        self.assertTrue(r['operator_recovery_confirmation_required'])
        self.assertFalse(r['independent_watchdog_return_verified'])
        self.assertFalse(r['installation_admitted'])
        for elapsed in (True,-1,34999,180001):
            self.assertFalse(result.result(self.stages,True,self.runtime,self.connection,'selected','3-2',elapsed)['original_serial_adb_return_observed'])

    def test_missing_irq_only_oversized_timer_or_failed_runtime_cannot_prepare_a_proof(self):
        for mode,length in [(0,0x5000),(9,0x5000),(0x15d,0x5000),(0x5d,0),(0x5d,11<<11)]:
            self.assertFalse(result.prepared({**self.stages,0x4e3:(mode,length)},True,self.runtime))
        for match in (False,1,None):self.assertFalse(result.prepared(self.stages,match,self.runtime))
        for runtime in (None,{}, {'runtime_verified':True,'recovery_guard':None},
                        {**self.runtime,'runtime_verified':False}):
            self.assertFalse(result.prepared(self.stages,True,runtime))
        for tag in self.stages:
            for pair in (None,(True,3),(0,1<<32),(0,)):
                self.assertFalse(result.prepared({**self.stages,tag:pair},True,self.runtime))

    def test_other_port_unit_diagnostic_or_fastboot_is_not_recovery(self):
        for key,value in [('physical_usb_port','4-1'),('selected_by','public-lab-session'),
                          ('adb_interface_declared',1),('fastboot_interface_declared',True)]:
            c=copy.deepcopy(self.connection);c['matches'][0][key]=value
            self.assertFalse(result.recovery_interface(c,'selected','3-2'))
        for key,value in [('status','not-enumerated'),('unit_selector_sha256','other'),('device_mutations',True),
                          ('matches',[]),('matches',[None]),('matches',self.connection['matches']*2)]:
            self.assertFalse(result.recovery_interface({**self.connection,key:value},'selected','3-2'))

    def test_explicit_scope_and_marker_cannot_be_laundered_into_a_permanent_image(self):
        scope=owned_probe.capabilities('runtime-recovery')
        self.assertEqual({k for k,v in scope.items() if v},{'runtime_trial','recovery_trial'})
        self.assertIn('runtime-recovery',ADAPTERS['mt6763-tablet'].owned_probe_kinds)
        self.assertEqual(ADAPTERS['mt6763-tablet'].recovery_trial_offline_checks,
                         frozenset({'original-watchdog-recovery-contract','original-rtc-fastboot-flag'}))
        marker=b'OGEN_NATIVE_WATCHDOG_RECOVERY_TRIAL_V1'
        core_preview.require_recovery_trial_mode(marker,True)
        for raw,declared in [(marker,False),(b'',True),(marker*2,True),(marker,1)]:
            with self.assertRaises(ValueError):core_preview.require_recovery_trial_mode(raw,declared)


if __name__=='__main__':unittest.main()
