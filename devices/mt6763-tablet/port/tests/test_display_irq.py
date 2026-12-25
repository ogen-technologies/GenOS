import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import scanout_result


class DisplayIrq(unittest.TestCase):
    def fixture(self):
        return {0x320:(0x1003,1),0x321:(246,3),0x322:(1000,1000+15*216666),
                0x323:(216666,216666),0x324:(0x201e|(0x4003<<32),0x201e),
                0x325:(0,1<<22),0x326:(0x0c00011c,1<<22),0x327:(15,13000000)}

    def decode(self, stages, **changes):
        identity={'power_close_confirmed':True,'rail_restored_confirmed':True,
                  'tile_clear_probe':{'raster_boundaries_verified':True}}
        identity.update(changes)
        return scanout_result.frame_irqs(stages, {'complete':True,'repeat_equal':True,
            'interrupt_enable':0x201e,'interrupt_status':0x4003},identity)

    def test_delivery_and_restoration_do_not_authorize_presentation(self):
        result=self.decode(self.fixture())
        self.assertTrue(result['observed_frame_end_irqs_verified'])
        for key in ('accelerated_ready','vblank_verified','reader_retirement_verified',
                    'gpu_to_display_mapping_verified','presentation_authorized'):
            self.assertIs(result[key],False)
        self.assertFalse(self.decode(self.fixture(),rail_restored_confirmed=False)['observed_frame_end_irqs_verified'])
        # Pending IRQ status is sampled at different times; unlike INTEN it is
        # not configuration and cannot be required equal across those reads.
        stages={**self.fixture(),0x324:(0x201e|(3<<32),0x201e)}
        self.assertTrue(self.decode(stages)['observed_frame_end_irqs_verified'])

    def test_every_missing_or_untyped_record_refuses_success(self):
        for tag in range(0x320,0x328):
            for value in (None,(True,1),(0,True),(-1,0),(1<<64,0)):
                stages=self.fixture()
                if value is None:del stages[tag]
                else:stages[tag]=value
                result=self.decode(stages)
                self.assertFalse((result or {}).get('observed_frame_end_irqs_verified'),(tag,value))

    def test_timing_source_polarity_underflow_and_cleanup_are_checked(self):
        for bit in (2,5,6,7,8,9,10,11,12,13):
            for shift in (0,32):
                stages={**self.fixture(),0x321:(246,3|(1<<(bit+shift)))}
                self.assertFalse(self.decode(stages)['observed_frame_end_irqs_verified'])
        for change in ({0x320:(0x1103,1)}, {0x320:(0x1003,2)}, {0x321:(290,3)},
                       {0x321:(246,7)}, {0x321:(246,3|(4<<32))}, {0x322:(1000,999)},
                       {0x323:(0,216666)}, {0x323:(216667,216667)},
                       {0x324:(0x201e|(0x4003<<32),2)}, {0x325:(0,0)},
                       {0x327:(7,13000000)}, {0x327:(15,26000000)}):
            self.assertFalse(self.decode({**self.fixture(),**change})['observed_frame_end_irqs_verified'],change)

    def test_new_scope_never_inherits_shader_or_permanent_privileges(self):
        scope=owned_probe.capabilities('display-irqs')
        self.assertTrue(scope['display_irq']);self.assertTrue(scope['gpu_clear'])
        for key in ('gpu_shader','gpu_raster','gpu_job_irq','gpu_fault'):self.assertFalse(scope[key])
        for kind in owned_probe.KINDS:
            if kind not in ('display-irqs','display-path','display-update','gpu-scanout','display-stream'):self.assertFalse(owned_probe.capabilities(kind)['display_irq'])
        marker=b'OGEN_NATIVE_DISPLAY_FRAME_IRQ_V1'
        core_preview.require_display_irq_mode(marker,True,True,True)
        core_preview.require_display_irq_mode(b'normal OS',False)
        for raw,flags in [(marker,(False,)),(marker*2,(True,True,True)),
                          (b'',(True,True,True)),(marker,(True,False,True)),
                          (marker,(True,True,False)),(marker,(True,True,True,True)),
                          (marker,(True,True,True,False,True)),(marker,(1,True,True))]:
            with self.assertRaises(ValueError):core_preview.require_display_irq_mode(raw,*flags)
        core_preview.require_scanout_observation(b'OGEN_NATIVE_SCANOUT_OBSERVATION_V1',True,False,True,True)


if __name__=='__main__':unittest.main()
