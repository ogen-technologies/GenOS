import sys,unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview,owned_probe,power_read_result
from device_support import lab_adapters

class PowerRead(unittest.TestCase):
    def fixture(self):
        stages={0x3c0:(2,3),0x3c1:(100,930),0x3c2:(3,3),0x3c3:(0x3c0,1),0x3c4:(0,0),0x3c5:(0,0),0x3c6:(100000,0),0x3e8:(3,0)}
        for index in range(3):
            stages.update({0x3d0+index*4:((0x8000|25000)|(0x8000|600)<<16,0),
                0x3d1+index*4:(3,800),0x3d2+index*4:(0x1200,0x1200),
                0x3d3+index*4:(1000*(index+1),5000*(index+1)),
                0x3e0+index:(0x8000|25000,0),0x3e4+index:(0x8000|600,0),
                0x3f0+index:(0x8000|3185,0)})
        return stages
    def test_completed_sensor_reads_do_not_qualify_physical_calibration_temperature_or_charging(self):
        result=power_read_result.summarize(self.fixture(),True)
        self.assertTrue(result['measurements_verified'])
        self.assertEqual(result['samples'][0]['current_reference_ua'],800)
        self.assertIsNone(result['samples'][0]['temperature_deci_c'])
        for key in ('native_charging_qualified','physical_calibration_qualified',
                    'native_protections_qualified','installation_admitted','charger_settings_written'):
            self.assertIs(result[key],False)
        self.assertIsNone(power_read_result.summarize(self.fixture(),False))
        self.assertIsNone(power_read_result.summarize(self.fixture(),1))
    def test_malformed_missing_unrestored_and_inconsistent_current_never_pass(self):
        for tag in self.fixture():
            for value in (None,(True,0),(0,True),(-1,0),(0,1<<64),(0,)):
                stages=self.fixture()
                if value is None:del stages[tag]
                else:stages[tag]=value
                self.assertFalse((power_read_result.summarize(stages,True)or{}).get('measurements_verified',False))
        for tag,value in ((0x3c1,(10,93)),(0x3c3,(0,1)),(0x3c3,(0x3c0,0)),(0x3c5,(1,0)),
                          (0x3d1,(3,801)),(0x3d2,(0x1200,0x9200)),(0x3d3,(5000,1000)),
                          (0x3d0,(1,0))):
            self.assertFalse(power_read_result.summarize({**self.fixture(),tag:value},True)['measurements_verified'])
        for tag,value in ((0x3e0,(0x8000,0)),(0x3e4,(0xf000,0)),(0x3e4,(0x8000|600,1)),
                          (0x3d7,(500,15000)),(0x3c7,(1,0)),(0x3c8,(1,0))):
            self.assertFalse(power_read_result.summarize({**self.fixture(),tag:value},True)['status_consistent'])
    def test_partial_adc_information_survives_an_unavailable_gauge_without_success(self):
        stages=self.fixture();stages.update({0x3c2:(3,0),0x3c4:(0x200,0x103),0x3c7:(2,0x8001),0x3e8:(0,0)})
        for index in range(3):
            for n in (1,2,3):del stages[0x3d0+index*4+n]
            del stages[0x3f0+index]
        result=power_read_result.summarize(stages,True)
        self.assertTrue(result['status_consistent']);self.assertFalse(result['measurements_verified'])
        self.assertEqual(len(result['samples']),3)
        self.assertEqual(result['gauge_error_control'],0x8001)
        self.assertNotIn('current_reference_ua',result['samples'][0])
        # The old direct/field-address confusion stays historical, never a
        # qualification of the corrected native latch, even with fake success.
        legacy=self.fixture();legacy[0x3c0]=(1,3);del legacy[0x3e8]
        for index in range(3):del legacy[0x3f0+index]
        old=power_read_result.summarize(legacy,True)
        self.assertTrue(old['status_consistent']);self.assertFalse(old['measurements_verified'])
        self.assertEqual(old['gauge_control_address'],0x56c)
    def test_power_scope_is_an_explicit_short_read_only_child_without_gpu_authority(self):
        scope=owned_probe.capabilities('power-read')
        self.assertEqual({k for k,v in scope.items()if v},{'power_read','charger_read'})
        self.assertIn('power-read',lab_adapters.ADAPTERS['mt6763-tablet'].owned_probe_kinds)
        marker=b'OGEN_NATIVE_LAB_USB_POWER_REPORT_SHORT_V1'
        core_preview.require_lab_usb_mode(marker,True,True,False,True,True)
        core_preview.require_power_read_mode(b'OGEN_NATIVE_POWER_SENSORS_READ_V1',True)
        for args in ((True,True,False,False,True),(True,False,False,True,True),(True,True,True,True,True),
                     (True,True,False,True,1),(True,True,False,True,False)):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_mode(marker,*args)
        with self.assertRaises(ValueError):core_preview.require_power_read_mode(b'OGEN_NATIVE_POWER_SENSORS_READ_V1',False)
        with self.assertRaises(ValueError):core_preview.require_power_read_mode(b'',1)

if __name__=='__main__':unittest.main()
