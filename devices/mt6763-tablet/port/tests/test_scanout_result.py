import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import scanout_result


class DisplayObservation(unittest.TestCase):
    def fixture(self):
        # Exact raw register order, with a single BGRA-like full-screen layer.
        words=[2,2,1,(1280<<16)|800,0,1,2]
        words.extend([0x3000,(1280<<16)|800,0,3200,0x7f140000])
        words.extend([0]*16)
        result={0x310:(1,1<<32),0x318:(13000000,13000054)}
        for index in range(7):
            a,b,c,d=words[index*4:index*4+4]
            result[0x311+index]=(a|(b<<32),c|(d<<32))
        return result

    def test_complete_sample_never_qualifies_presentation_or_memory_ownership(self):
        result=scanout_result.summarize(self.fixture())
        self.assertTrue(result['complete']);self.assertTrue(result['repeat_equal'])
        self.assertEqual(result['register_reads'],54);self.assertEqual(result['register_writes'],0)
        self.assertEqual(result['sample_duration_ticks'],54)
        self.assertEqual(result['layers'][0]['source_bus_address'],0x7f140000)
        self.assertEqual((result['layers'][0]['width'],result['layers'][0]['height']),(800,1280))
        self.assertTrue(result['sampled_idle'])
        for key in ('vblank_verified','reader_retirement_verified','gpu_to_display_mapping_verified',
                    'presentation_authorized','accelerated_ready'):
            self.assertIs(result[key],False)

    def test_changed_configuration_preserves_raw_evidence_without_claiming_equality(self):
        result=scanout_result.summarize({**self.fixture(),0x310:(1,0)})
        self.assertTrue(result['complete']);self.assertFalse(result['repeat_equal'])
        self.assertFalse(result['presentation_authorized'])

    def test_transport_failure_has_no_successful_partial_snapshot(self):
        result=scanout_result.summarize({0x310:(1,1),0x318:(100,105)})
        self.assertTrue(result['status_consistent']);self.assertTrue(result['read_error'])
        self.assertFalse(result['complete']);self.assertFalse(result['repeat_equal'])
        self.assertEqual(result['layers'],[])
        self.assertFalse(scanout_result.summarize({**self.fixture(),0x310:(1,1)})['status_consistent'])

    def test_corrupt_missing_and_wrong_version_records_cannot_be_complete(self):
        cases=[{0x310:(True,1<<32)},{0x310:(2,1<<32)},{0x310:(1,True)},
               {0x310:(1,3)},{0x310:(1,1<<33)},{0x318:(2,1)},
               {0x318:(True,3)},{0x311:(0,1<<64)},{0x311:(-1,0)},
               {0x317:(0,1<<32)}]
        for change in cases:
            with self.subTest(change=change):
                result=scanout_result.summarize({**self.fixture(),**change})
                self.assertFalse(result['complete']);self.assertFalse(result['repeat_equal'])
        for tag in range(0x311,0x319):
            data=self.fixture();del data[tag]
            self.assertFalse(scanout_result.summarize(data)['complete'])
        self.assertIsNone(scanout_result.summarize({}))

    def test_display_marker_cannot_escape_isolated_raster_diagnostic(self):
        marker=b'OGEN_NATIVE_SCANOUT_OBSERVATION_V1'
        core_preview.require_scanout_observation(marker,True,True,True)
        core_preview.require_scanout_observation(b'production',False)
        for raw,flags in ((marker,(False,False,False)),(marker,(True,False,True)),
                (marker,(True,True,False)),(marker*2,(True,True,True)),
                (b'',(True,True,True)),(marker,(1,True,True)),(marker,(True,1,True))):
            with self.assertRaises(ValueError):core_preview.require_scanout_observation(raw,*flags)


if __name__=='__main__':unittest.main()
