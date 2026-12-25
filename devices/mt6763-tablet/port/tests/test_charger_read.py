"""Read-only charger scope, bounded results and no inferred safety grants."""
import struct
import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import charger_bus_check
import charger_read_result
import i2c_check
import core_preview
import owned_probe
from device_support import lab_adapters


class ChargerRead(unittest.TestCase):
    def fixture(self):
        packed=int.from_bytes(bytes((0x3c,0x18,0x1b,0x59,0x87,0xbc)),'little')
        return {0x390:(1,9),0x391:(0x10010,0),0x392:(0x600000,0),
                0x393:(packed,7),0x394:(0,40000),0x395:(0,0)}

    def test_only_consistent_completed_reads_pass_without_charge_or_variant_grants(self):
        result=charger_read_result.summarize(self.fixture(),True)
        self.assertTrue(result['register_reads_verified'])
        self.assertEqual(result['identity_raw'],0x3c)
        self.assertEqual(result['regulation_raw'],0x59)
        self.assertEqual(result['status_raw'],0xbc)
        for key in ('native_charging_qualified','native_protections_qualified',
                    'chip_variant_qualified','charger_settings_written','installation_admitted'):
            self.assertIs(result[key],False)
        self.assertIsNone(result['effective_cell_current_ua'])
        for matched in (False,1,None):
            self.assertIsNone(charger_read_result.summarize(self.fixture(),matched))

    def test_incomplete_invalid_and_unrestored_results_never_pass(self):
        for tag in self.fixture():
            for value in (None,(True,0),(0,True),(-1,0),(1<<64,0),(0,)):
                stages=self.fixture()
                if value is None:del stages[tag]
                else:stages[tag]=value
                self.assertFalse((charger_read_result.summarize(stages,True)or{}).get('register_reads_verified'))
        for tag,value in ((0x390,(1,8)),(0x391,(0,0)),(0x391,(0x10010,0x600000)),
                          (0x392,(0x400000,0)),(0x393,(1<<48,7)),(0x394,(0,0)),
                          (0x394,(0,20*13_000_000)),(0x395,(1,0)),(0x395,(0,1))):
            self.assertFalse(charger_read_result.summarize({**self.fixture(),tag:value},True)['register_reads_verified'])
        for flags in range(7):
            stages=self.fixture();stages[0x393]=(stages[0x393][0],flags)
            self.assertFalse(charger_read_result.summarize(stages,True)['register_reads_verified'])
        for identity in (0,255):
            stages=self.fixture();stages[0x393]=(stages[0x393][0]&~255|identity,7)
            self.assertFalse(charger_read_result.summarize(stages,True)['register_reads_verified'])

    def test_gated_bus_and_transport_failures_remain_actionable_without_success(self):
        for error,pins,clocks in ((1,0,0),(2,0x10010,0x600000)):
            stages=self.fixture();del stages[0x392]
            stages.update({0x391:(pins,clocks),0x393:(0,0),0x394:(error,500)})
            result=charger_read_result.summarize(stages,True)
            self.assertTrue(result['status_consistent'])
            self.assertEqual(result['error'],error)
            self.assertFalse(result['register_reads_verified'])
        stages=self.fixture();stages.update({0x393:(0,6),0x394:(0x104,50000)})
        result=charger_read_result.summarize(stages,True)
        self.assertTrue(result['status_consistent'])
        self.assertTrue(result['controller_restored'])
        self.assertFalse(result['register_reads_verified'])

    def test_v2_requires_live_idle_controller_and_cpu_mask_evidence_before_success(self):
        initial={0x396:(0,7),0x397:(0x3a,1),0x398:(0x31f,0x404),
                 0x399:(1,2),0x39a:(0x3c0,0)}
        stages={**self.fixture(),**initial,0x390:(2,9)}
        result=charger_read_result.summarize(stages,True)
        self.assertTrue(result['register_reads_verified'])
        self.assertTrue(result['cold_controller_adoption_verified'])
        self.assertEqual(result['inherited_controller_irq_mask'],7)
        firmware={**stages,0x396:(2,0xf8),0x397:(0x38,1),0x398:(534,4)}
        self.assertTrue(charger_read_result.summarize(firmware,True)['register_reads_verified'])
        failed_firmware={**firmware,0x393:(0,4),0x394:(0x103,900)}
        failed=charger_read_result.summarize(failed_firmware,True)
        self.assertTrue(failed['cold_controller_state_admissible'])
        self.assertFalse(failed['cold_controller_adoption_verified'])
        self.assertFalse(failed['register_reads_verified'])
        for tag in initial:
            for value in (None,(0,),(True,0),(0,True),(1<<64,0)):
                bad=dict(stages)
                if value is None:del bad[tag]
                else:bad[tag]=value
                self.assertFalse(charger_read_result.summarize(bad,True)['register_reads_verified'])
        for tag,value in ((0x396,(1,7)),(0x396,(4,7)),(0x396,(0,0x100)),(0x397,(0x3e,1)),
                          (0x397,(0xffff,1)),(0x39a,(0x380,0)),(0x39a,(0x3c0,1))):
            self.assertFalse(charger_read_result.summarize({**stages,tag:value},True)['register_reads_verified'])
        # A rejected live transfer remains a failed observation with its raw
        # state available, never a fabricated successful adoption.
        stages.update({0x396:(1,7),0x393:(0,4),0x394:(0x103,900)})
        result=charger_read_result.summarize(stages,True)
        self.assertTrue(result['status_consistent'])
        self.assertFalse(result['register_reads_verified'])
        self.assertEqual(result['inherited_controller_start'],1)
        stages.update({0x396:(2,0xf8),0x393:(0,6),0x394:(0x105,50000),
                       0x39b:(3,4),0x39c:(11,0x3c),0x39d:(1,1),0x39e:(2,0)})
        result=charger_read_result.summarize(stages,True)
        self.assertTrue(result['status_consistent'])
        self.assertEqual(result['selected_register'],4)
        self.assertEqual(result['last_completed_value'],0x3c)
        self.assertEqual(result['transfer_fault_status'],2)
        self.assertFalse(result['register_reads_verified'])
        for tag,value in ((0x39b,(6,0)),(0x39b,(3,9)),(0x39c,(11,256)),
                          (0x39d,(1,2)),(0x39e,(1<<16,0))):
            self.assertFalse(charger_read_result.summarize({**stages,tag:value},True)['status_consistent'])

    def test_reader_is_distinct_from_all_gpu_and_permanent_capabilities(self):
        scope=owned_probe.capabilities('charger-read')
        self.assertEqual({k for k,v in scope.items()if v},{'charger_read'})
        for kind in set(owned_probe.KINDS)-{'charger-read','power-read','charge-trial'}:
            self.assertIs(owned_probe.capabilities(kind)['charger_read'],False)
        adapter=lab_adapters.ADAPTERS['mt6763-tablet']
        self.assertIn('charger-read',adapter.owned_probe_kinds)
        self.assertIn('owned-host-recovery-replay',adapter.charger_read_offline_checks)
        marker=b'OGEN_NATIVE_LAB_USB_CHARGER_REPORT_SHORT_V1'
        core_preview.require_lab_usb_mode(marker,True,True,False,True)
        core_preview.require_charger_read_mode(b'OGEN_NATIVE_CHARGER_READ_V1',True)
        for scope_args in ((True,False,False,True),(True,True,False,False),
                           (True,False,True,False),(False,False,False,False)):
            core_preview.require_lab_usb_scope(*scope_args)
        for scope_args in ((True,True,False,True),(True,False,True,True),
                           (True,False,False,False),(False,False,False,True),
                           (True,False,False,1)):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_scope(*scope_args)
        for args in ((True,False,False,True),(True,True,True,True),(False,False,False,True),
                     (True,True,False,1),(True,True,False,False)):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_mode(marker,*args)
        for raw in (b'',marker*2,marker+b'OGEN_NATIVE_LAB_USB_REPORT_V1'):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_mode(raw,True,True,False,True)
        for raw,enabled in ((b'',True),(b'OGEN_NATIVE_CHARGER_READ_V1',False),
                            (b'OGEN_NATIVE_CHARGER_READ_V1'*2,True),(b'',1)):
            with self.assertRaises(ValueError):core_preview.require_charger_read_mode(raw,enabled)

    def test_dtb_must_bind_the_same_bus_provider_and_chip(self):
        u32=lambda *v:struct.pack('>'+str(len(v))+'I',*v)
        nodes={'/i2c@11014000':{'compatible':b'mediatek,mt6763-i2c\0',
               'reg':u32(0,0x11014000,0,4096,0,0x11000380,0,128),
               'clocks':u32(5,73,5,43,5,72),'clock-names':b'main\0dma\0arb\0',
               'clock-div':u32(5),'interrupts':u32(0,131,8)},
               '/infracfg_ao@10001000':{'compatible':b'mediatek,infracfg_ao\0syscon\0',
               'reg':u32(0,0x10001000,0,4096),'phandle':u32(5)},
               '/i2c@11014000/eta696x@6b':{'compatible':b'mediatek,eta696x\0','reg':u32(0x6b)}}
        charger_bus_check.declaration(nodes)
        for node,properties in nodes.items():
            for key,value in properties.items():
                properties[key]=value+b'\0'
                with self.assertRaises(ValueError):charger_bus_check.declaration(nodes)
                properties[key]=value

    def test_original_configuration_model_rejects_unbounded_or_ambiguous_inherited_images(self):
        for options in ({'charger':1},{'charger':True},
                        {'inherited_state':(1,2)},{'inherited_state':(1,2,3,4,True)},
                        {'inherited_state':(1,2,3,4,1<<16)},
                        {'inherited_state':[1,2,3,4,5]}):
            with self.assertRaises(ValueError):i2c_check.configure(b'',[],b'\x0b',**options)


if __name__=='__main__':unittest.main()
