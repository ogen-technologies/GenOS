import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import scanout_path_check
import scanout_result
from device_support import lab_adapters,lab_checks


class DisplayPath(unittest.TestCase):
    def fixture(self, changed=0):
        words=[0,0,0x3e,0,1,800,1280,0,0,0,1,0x3f,0,1,1,0x1f,0,0]
        words.extend([1,0,0,1,0x1510]+[0]*15+[0,0])
        stages={0x330:(1,changed),0x33b:(100,200)}
        for i in range(10):
            a,b,c,d=words[i*4:i*4+4];stages[0x331+i]=(a|(b<<32),c|(d<<32))
        return stages

    def test_full_observation_preserves_raw_fields_without_presentation_grant(self):
        result=scanout_result.path_observation(self.fixture())
        self.assertTrue(result['complete']);self.assertTrue(result['status_consistent'])
        self.assertEqual(result['register_reads'],76);self.assertEqual(result['register_writes'],0)
        self.assertFalse(result['larb0']['ovl0_translation_enabled'])
        self.assertFalse(result['rdma0']['memory_mode'])
        self.assertEqual(result['mutexes'][0]['modules'],0x1510)
        for key in ('accelerated_ready','vblank_verified','gpu_to_display_mapping_verified','reader_retirement_verified','presentation_authorized'):
            self.assertIs(result[key],False)

    def test_all_transitions_and_failures_are_preserved_without_partial_success(self):
        for index in range(38):
            result=scanout_result.path_observation(self.fixture(1<<index))
            self.assertTrue(result['complete']);self.assertEqual(result['changed_words'],1<<index)
            self.assertEqual(result['larb0']['repeat_equal'],index>=2)
        result=scanout_result.path_observation({0x330:(1,1<<63),0x33b:(100,200)})
        self.assertTrue(result['read_error']);self.assertFalse(result['complete'])
        self.assertFalse(scanout_result.path_observation(self.fixture(1<<63))['status_consistent'])

    def test_truncated_corrupt_and_foreign_wire_records_reject_success(self):
        for tag in range(0x330,0x33c):
            for pair in (None,(True,0),(0,True),(-1,0),(0,1<<64)):
                stages=self.fixture()
                if pair is None: del stages[tag]
                else:stages[tag]=pair
                self.assertFalse((scanout_result.path_observation(stages)or{}).get('complete'),(tag,pair))
        for patch in ({0x330:(2,0)},{0x330:(1,1<<38)},{0x33a:(0,1)},{0x33b:(200,100)}):
            self.assertFalse(scanout_result.path_observation({**self.fixture(),**patch})['complete'])

    def test_scope_and_integrity_are_additive_and_production_remains_closed(self):
        scope=owned_probe.capabilities('display-path')
        for key in ('display_path','display_irq','gpu_clear'):self.assertTrue(scope[key])
        for key in ('gpu_shader','gpu_job_irq','gpu_fault'):self.assertFalse(scope[key])
        for kind in set(owned_probe.KINDS)-{'display-path','display-update','gpu-scanout','display-stream'}:self.assertFalse(owned_probe.capabilities(kind)['display_path'])
        marker=b'OGEN_NATIVE_DISPLAY_PATH_READ_ONLY_V1'
        core_preview.require_display_path_mode(marker,True,True,True)
        core_preview.require_display_path_mode(b'normal',False)
        for data,flags in ((marker,(False,)),(marker*2,(True,True,True)),(b'',(True,True,True)),(marker,(1,True,True)),(marker,(True,False,True)),(marker,(True,True,False))):
            with self.assertRaises(ValueError):core_preview.require_display_path_mode(data,*flags)
        adapter=lab_adapters.ADAPTERS['mt6763-tablet']
        self.assertIn('display-path',adapter.owned_probe_kinds)
        self.assertEqual(adapter.display_path_offline_checks,frozenset({'original-display-path-read-abi'}))
        with self.assertRaises(ValueError):scanout_path_check.inspect(bytes(32),[])


if __name__=='__main__':unittest.main()
