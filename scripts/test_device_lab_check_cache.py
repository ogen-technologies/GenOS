"""Only exact successful offline checks may skip a checker subprocess."""
from argparse import Namespace
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab_checks as checks
from device_support.lab_adapters import Adapter


class CheckCache(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        board=self.root/'devices/test';board.mkdir(parents=True)
        self.entry=board/'checks.py';self.entry.write_text('reviewed')
        self.image=self.root/'image.img';self.image.write_bytes(b'exact-image')
        self.image.with_suffix('.json').write_text('{}')
        self.boot=self.root/'lk';self.boot.write_bytes(b'bootloader')
        self.snapshot=self.root/'originals';self.snapshot.mkdir()
        (self.snapshot/'boot.img').write_bytes(b'original')
        adapter=Adapter(self.entry,self.entry,frozenset(),snapshot_files=('boot.img',),
                        offline_checks=frozenset({'complete-suite'}))
        for ctx in (patch.object(checks,'ROOT',self.root),patch.object(checks,'ADAPTERS',{'test':adapter})):
            ctx.start();self.addCleanup(ctx.stop)
        self.report={'schema':1,'kind':'ogen-native-image-check-batch','device':'test',
                     'all_checks_passed':True,'device_mutations':False,'installation_ready':False,
                     'checks':[{'id':'complete-suite','passed':True}]}
        self.count=0

    def args(self):
        self.count+=1
        return Namespace(device='test',image=self.image,snapshot=self.snapshot,bootloader_image=self.boot,
                         output=self.root/f'checks-{self.count}',reuse=True)

    def response(self):
        return {'status':'ok','data':json.dumps(self.report).encode()}

    def test_second_exact_run_has_no_process_and_keeps_original_receipt(self):
        a=self.args()
        with patch.object(checks,'bounded',return_value=self.response()) as runner:
            self.assertTrue(checks.run(a));self.assertTrue(checks.run(self.args()))
            runner.assert_called_once()
        result=json.loads((self.root/'checks-2/checks.json').read_text())
        self.assertFalse(result['reuse']['physical_measurement_reused'])
        self.assertEqual(result['checked_binding'],checks.bindings(a))

    def test_sources_image_and_environment_changes_force_real_checks(self):
        with patch.object(checks,'bounded',return_value=self.response()) as runner:
            checks.run(self.args())
            self.entry.write_text('new reviewed checker');checks.run(self.args())
            self.image.write_bytes(b'new image');checks.run(self.args())
            with patch.dict(checks.os.environ,{'QEMU':'different-runner'}):checks.run(self.args())
            self.assertEqual(runner.call_count,4)

    def test_ui_edit_does_not_invalidate_but_imported_checker_does(self):
        ui=self.root/'devices/support/lab_workbench.py';ui.parent.mkdir(parents=True);ui.write_text('x = 1')
        dependency=self.entry.parent/'validation.py';dependency.write_text('value = 1')
        self.entry.write_text('import validation')
        with patch.object(checks,'bounded',return_value=self.response()) as runner:
            checks.run(self.args());ui.write_text('x = 2');checks.run(self.args());runner.assert_called_once()
            dependency.write_text('value = 2');checks.run(self.args());self.assertEqual(runner.call_count,2)

    def test_unknown_dynamic_import_keeps_conservative_dependency_set(self):
        other=self.entry.parent/'dynamic.py';other.write_text('value = 1')
        self.entry.write_text('import importlib\nimportlib.import_module(selected_name)')
        with patch.object(checks,'bounded',return_value=self.response()) as runner:
            checks.run(self.args());other.write_text('value = 2');checks.run(self.args());self.assertEqual(runner.call_count,2)

    def test_changed_inputs_during_execution_and_failed_checks_are_not_cached(self):
        def changed(*_args,**_kwargs):
            self.image.write_bytes(b'mutated-during-check');return self.response()
        with patch.object(checks,'bounded',side_effect=changed):self.assertFalse(checks.run(self.args()))
        self.assertFalse((self.root/'state').exists())
        self.report['checks'][0]['passed']=False
        with patch.object(checks,'bounded',return_value=self.response()):self.assertFalse(checks.run(self.args()))
        self.assertFalse((self.root/'state').exists())

    def test_corrupt_cache_is_rejected_not_used_as_a_flash_permit(self):
        args=self.args()
        with patch.object(checks,'bounded',return_value=self.response()):checks.run(args)
        checks.cache_path(args).write_text('{"all_checks_passed":true}')
        with patch.object(checks,'bounded') as runner:
            self.assertFalse(checks.run(self.args()));runner.assert_not_called()

    def test_independent_power_charger_or_scene_adapters_keep_their_additional_checks(self):
        for scope in ('charger_read','native_scene','power_read'):
            adapter=Adapter(self.entry,self.entry,frozenset(),offline_checks=frozenset({'base'}),
                            **{scope+'_offline_checks':frozenset({'isolated-scope'})})
            for enabled in (False,True):
                self.image.with_suffix('.json').write_text(json.dumps({scope+'_probe':enabled}))
                expected={'base','isolated-scope'}if enabled else {'base'}
                self.assertEqual(checks.checks_for(self.args(),adapter),frozenset(expected))
