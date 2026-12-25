import unittest
import json
from argparse import Namespace
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import tempfile
from unittest.mock import patch
from device_support import lab_graphics
from device_support.discovery import graphics

class GraphicsInventory(unittest.TestCase):
    def test_unknown_device_keeps_every_qualification_without_claiming_support(self):
        report=graphics.inventory({})
        self.assertFalse(report['accelerated_ready'])
        self.assertIsNone(report['native_identity'])
        self.assertEqual(len(report['native_tests']),12)
        self.assertEqual(graphics.ready_batch(report['native_tests'])['tests'],[])

    def test_contradictory_original_os_and_dtb_never_select_a_driver(self):
        facts={'device_tree':{'controllers':[{'node':'/gpu','compatible':['arm,mali-midgard'],
                'declared_regions':[{'start':1234,'size':4096}],
                'dependencies':{'references':[{'property':'clocks','provider':'/clock','arguments':[1]}]}}]}}
        result=graphics.inventory(facts,'GLES: ARM, Mali-G71, secret-account@example.test','gpu_id=0x60002000')
        self.assertEqual(result['contradictions'][0]['code'],'gpu-family-conflict')
        self.assertEqual(result['claims'][0]['model'],'Mali-G71')
        self.assertEqual(result['claims'][1]['gpu_id'],0x60002000)
        self.assertNotIn('secret-account',str(result))
        self.assertFalse(result['accelerated_ready'])
        self.assertIsNone(result['native_identity'])

    def test_compatible_tests_share_one_session_but_failure_blocks_dependents(self):
        tests=graphics.test_plan('display.gpu-'+t[0] for t in graphics.TESTS)
        resources={r for t in tests for r in t['required_resources']}
        plan=graphics.ready_batch(tests,resources=resources)
        self.assertEqual(plan['tests'],[t['id'] for t in tests])
        self.assertTrue(plan['abort_dependents_on_failure'])
        self.assertEqual(graphics.ready_batch(tests,resources=resources-{'gpu-mmu'})['tests'],
                         ['display.gpu-identity','display.gpu-reset','display.gpu-irqs'])
        resumed=graphics.ready_batch(tests,passed=['display.gpu-identity'],resources=resources-{'power-state'})
        self.assertEqual(resumed['tests'][0],'display.gpu-reset')
        with self.assertRaises(ValueError):graphics.ready_batch(tests,passed=['foreign-test'])

    def test_id_families_are_not_inferred_from_arbitrary_product_strings(self):
        self.assertEqual(graphics.family('Crewlander T40'),'unknown')
        self.assertEqual(graphics.inventory({},'Better than Mali-G71!')['native_identity'],None)

    def test_offline_export_is_private_exclusive_and_never_promotes_claims(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)/'report.json'
            args = Namespace(bundle=Path(temp)/'bundle', dtb=None, device=None,
                             renderer_claim='', output=path, snapshot=None)
            analyzed = {'observations': {'graphics': graphics.inventory({})},
                        'survey_manifest_sha256': 'a'*64}
            with patch.object(lab_graphics.analysis, 'analyze', return_value=analyzed), redirect_stdout(StringIO()):
                report = lab_graphics.run(args)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                self.assertFalse(report['device_mutations'])
                self.assertFalse(report['graphics']['accelerated_ready'])
                self.assertEqual(json.loads(path.read_text()), report)
                with self.assertRaises(FileExistsError): lab_graphics.run(args)
                args.output = None; args.snapshot = Path(temp)
                with self.assertRaisesRegex(ValueError, 'registered offline'): lab_graphics.run(args)

if __name__=='__main__': unittest.main()
