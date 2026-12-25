import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import scanout_result
from device_support import lab_adapters


class DisplayUpdate(unittest.TestCase):
    def fixture(self):
        return {0x340:(1,3),0x341:(1,2),0x342:(200,300),
                0x343:(0x7f140000 | (0x7f528000<<32),0),0x344:(2,2),
                0x345:(1000,5000),0x346:(1023,13000000),0x347:(0x14016024,0)}

    def identity(self):
        return {'display_interrupts':{'observed_frame_end_irqs_verified':True},
                'display_path':{'complete':True,'changed_words':0}}

    def test_complete_switch_does_not_claim_presenter_or_private_surface_retirement(self):
        r=scanout_result.update_trial(self.fixture(),self.identity())
        self.assertTrue(r['buffer_switch_verified']);self.assertTrue(r['addresses_restored'])
        for key in ('reader_retirement_verified','gpu_to_display_mapping_verified','vblank_verified',
                    'presentation_authorized','accelerated_ready'):
            self.assertIs(r[key],False)

    def test_no_incomplete_or_foreign_result_is_promoted(self):
        for tag in range(0x340,0x348):
            for pair in (None,(True,0),(0,True),(-1,0),(0,1<<64)):
                stages=self.fixture()
                if pair is None:del stages[tag]
                else:stages[tag]=pair
                self.assertFalse((scanout_result.update_trial(stages,self.identity()) or {}).get('buffer_switch_verified'))
        for tag,pair in [(0x340,(4,3)),(0x340,(1,0x56000000)),(0x341,(0x20,2)),(0x341,(1,0x20)),
                         (0x342,(650000,0)),(0x343,(0x7f910000,0)),(0x343,(0x7f140000 | (0x7f528000<<32),1)),
                         (0x344,(1,2)),(0x345,(1000,1000)),(0x346,(511,13000000))]:
            self.assertFalse(scanout_result.update_trial({**self.fixture(),tag:pair},self.identity())['buffer_switch_verified'])
        for identity in ({},{'display_interrupts':{'observed_frame_end_irqs_verified':True}},
                         {**self.identity(),'display_path':{'complete':True,'changed_words':1}}):
            self.assertFalse(scanout_result.update_trial(self.fixture(),identity)['buffer_switch_verified'])

    def test_clock_policy_is_versioned_and_must_restore_before_success(self):
        for clock in (0,1):
            stages={**self.fixture(),0x340:(2,3),
                    0x343:(self.fixture()[0x343][0],clock<<32),
                    0x346:(1023 | (clock<<32),13000000)}
            r=scanout_result.update_trial(stages,self.identity())
            self.assertTrue(r['buffer_switch_verified'])
            self.assertTrue(r['clock_configuration_restored'])
            self.assertEqual(r['initial_clock_configuration'],clock)
            self.assertEqual(r['final_clock_configuration'],clock)
            for bad in (clock^1,2,0xffffffff):
                r=scanout_result.update_trial({**stages,0x343:(stages[0x343][0],bad<<32)},self.identity())
                self.assertFalse(r['buffer_switch_verified'])
                self.assertFalse(r['clock_configuration_restored'])
        historical=scanout_result.update_trial(self.fixture(),self.identity())
        self.assertIsNone(historical['initial_clock_configuration'])
        self.assertFalse(historical['clock_configuration_restored'])

    def test_working_bank_result_has_separate_protocol_and_needs_two_frames(self):
        stages={**self.fixture(),0x340:(3,3),0x341:(0x7f910000,0x7f910000),
                0x343:(self.fixture()[0x343][0],1)}
        r=scanout_result.update_trial(stages,self.identity())
        self.assertTrue(r['buffer_switch_verified']);self.assertTrue(r['working_bank_verified'])
        self.assertFalse(r['reader_retirement_verified']);self.assertFalse(r['presentation_authorized'])
        for tag in range(0x340,0x348):
            for pair in (None,(True,0),(0,True),(-1,0),(0,1<<64)):
                invalid=dict(stages)
                if pair is None:del invalid[tag]
                else:invalid[tag]=pair
                self.assertFalse((scanout_result.update_trial(invalid,self.identity()) or {}).get('buffer_switch_verified'))
        for tag,pair in [(0x341,(0x7f140000,0x7f910000)),(0x343,(stages[0x343][0],0x100001)),
                         (0x344,(1,2)),(0x344,(2,1)),(0x342,(1300000,200)),(0x342,(0,200)),
                         (0x345,(1000,1200)),(0x346,(511,13000000))]:
            self.assertFalse(scanout_result.update_trial({**stages,tag:pair},self.identity())['buffer_switch_verified'])

    def test_opt_in_is_separate_from_read_only_and_permanent_images(self):
        scope=owned_probe.capabilities('display-update')
        for field in ('display_update','display_path','display_irq','gpu_clear'):self.assertTrue(scope[field])
        for field in ('gpu_shader','gpu_fault','gpu_job_irq'):self.assertFalse(scope[field])
        for kind in set(owned_probe.KINDS)-{'display-update','gpu-scanout','display-stream'}:
            self.assertFalse(owned_probe.capabilities(kind)['display_update'])
        marker=b'OGEN_NATIVE_DISPLAY_UPDATE_TRIAL_V1'
        core_preview.require_display_update_mode(marker,True,True,True,True)
        core_preview.require_display_update_mode(b'normal OS',False)
        for raw,flags in [(marker,(False,)),(marker*2,(True,True,True,True)),(b'',(True,True,True,True)),
                          (marker,(1,True,True,True)),(marker,(True,False,True,True)),(marker,(True,True,False,True)),
                          (marker,(True,True,True,False))]:
            with self.assertRaises(ValueError):core_preview.require_display_update_mode(raw,*flags)
        self.assertEqual(lab_adapters.ADAPTERS['mt6763-tablet'].display_update_offline_checks,
                         frozenset({'display-update-state-machine'}))

    def test_quiescent_protocol_requires_drained_readers_and_resumed_frames(self):
        stages={**self.fixture(),0x340:(4,3),
                0x341:((2<<32)|0xf0001,(2<<32)|0xf0002),
                0x342:((300<<32)|20,(400<<32)|30),
                0x343:(self.fixture()[0x343][0],1)}
        r=scanout_result.update_trial(stages,self.identity())
        self.assertTrue(r['buffer_switch_verified']);self.assertTrue(r['quiescent_update_verified'])
        self.assertEqual(r['stop_ticks'],[20,30]);self.assertEqual(r['transaction_ticks'],[300,400])
        self.assertFalse(r['reader_retirement_verified']);self.assertFalse(r['presentation_authorized'])
        for tag in range(0x340,0x348):
            for pair in (None,(True,0),(0,True),(-1,0),(0,1<<64)):
                invalid=dict(stages)
                if pair is None:del invalid[tag]
                else:invalid[tag]=pair
                self.assertFalse((scanout_result.update_trial(invalid,self.identity()) or {}).get('buffer_switch_verified'))
        for tag,pair in [(0x341,((2<<32)|1,stages[0x341][1])),
                         (0x341,((2<<32)|0x70001,stages[0x341][1])),
                         (0x341,((2<<32)|0xf0003,stages[0x341][1])),
                         (0x341,((1<<32)|0xf0001,stages[0x341][1])),
                         (0x342,((300<<32)|300,stages[0x342][1])),
                         (0x342,((1300000<<32)|20,stages[0x342][1])),
                         (0x342,(300<<32,stages[0x342][1])),
                         (0x344,(1,2)),(0x345,(1000,1200)),
                         (0x343,(stages[0x343][0],0)),(0x346,(511,13000000))]:
            self.assertFalse(scanout_result.update_trial({**stages,tag:pair},self.identity())['buffer_switch_verified'])


if __name__=='__main__':unittest.main()
