from pathlib import Path
from types import SimpleNamespace
import json
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import lab_result
from device_support import recovery_trial
from test_observations import record


class InterruptedSessionResults(unittest.TestCase):
    def test_restoration_trace_can_recover_native_observations_without_claiming_image_readback(self):
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder);base=root/'state/devices/mt6763-tablet/trials'
            first=base/'first/session.json';resume=base/'resume/session.json'
            first.parent.mkdir(parents=True);resume.parent.mkdir()
            common={'schema':1,'device':'mt6763-tablet','original_sha256':'22'*32}
            original=dict(common,kind='recovery-native-diagnostic',artifact_kind='native-core-preview',
                          image_sha256='ab'*32,diagnostic_session='01'*16,
                          phase='restore_pending',restore_pending=True,trace_records_before=[])
            first.write_text(json.dumps(original))
            traces=[record(1,0x0101010101010101,0x0101010101010101),
                    record(0x90,lab_result.core_preview.CORE,lab_result.core_preview.HEAP_END),
                    record(0x91,0x30d8181d,lab_result.core_preview.CORE),record(0x95,800,1280),
                    record(0x94,13,5000000),record(0x97,585000000,1440)]
            restored=dict(common,kind='recovery-original-restore',resumes=str(first),
                          phase='restored_and_verified',restore_pending=False,
                          boot_sha256='11'*32,recovery_sha256='22'*32,trace_records=traces)
            resume.write_text(json.dumps(restored))
            profile=SimpleNamespace(stock_boot_sha256='11'*32,stock_recovery_sha256='22'*32)
            with patch.object(recovery_trial,'ROOT',root),patch.object(lab_result.core_preview,'contract',return_value=profile):
                pending=lab_result.analyze(first)
                self.assertFalse(pending['restoration_verified'])
                self.assertEqual(pending['findings'][0]['code'],'original-restoration-pending')
                result=lab_result.analyze(resume)
                self.assertTrue(result['restoration_verified']);self.assertTrue(result['fresh_native_session'])
                self.assertFalse(result['diagnostic_image_readback_verified'])
                self.assertTrue(result['observation']['shared_core_main_loop'])
                original.update(phase='restored_after_resume',restore_pending=False,resolved_by=str(resume))
                first.write_text(json.dumps(original))
                self.assertTrue(lab_result.analyze(first)['restoration_verified'])
                restored['resumes']=str(root/'outside/session.json');resume.write_text(json.dumps(restored))
                with self.assertRaises(ValueError):lab_result.analyze(first)


if __name__=='__main__':unittest.main()
