import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from copy import deepcopy

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
import build
from frontend import normalize
spec = importlib.util.spec_from_file_location('ogen_compile', HERE/'compile.py')
compiler = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compiler)


def native(stage='vertex', product=0x860):
    return {'schema':1, 'preload':[0,0], 'texture_count':0, 'push_count':0,
            'ubo_mask':0, 'contains_barrier':False, 'writes_global':False,
            'varying_inputs':[], 'varying_outputs':[],
            'fragment': {'writes_depth':False, 'writes_stencil':False,
                         'writes_coverage':False, 'can_discard':False,
                         'sample_shading':False, 'outputs_written':1}
                         if stage=='fragment' else None,
            'blend':[{'type':160,'format':1,'return_offset':0} for _ in range(8)]
                     if stage=='fragment' and product==0x6000 else []}


class OfflineCompiler(unittest.TestCase):
    def test_legacy_aliases_preserve_negation_and_refuse_unknown_operands(self):
        original = b'VERT\nSUB TEMP[0].x, IN[1], -TEMP[2].xxxx\nABS TEMP[0], -IN[1]\nEND\n'
        translated = normalize(original)
        self.assertIn(b'ADD TEMP[0].x, IN[1], TEMP[2].xxxx', translated)
        self.assertIn(b'MOV TEMP[0], |IN[1]|', translated)
        self.assertEqual(normalize(translated), translated)
        for invalid in (b'VERT\0\nEND', b'SUB TEMP[0], IN[1], unsafe()',
                        b'ABS TEMP[0], IN[1], TEMP[2]'):
            with self.assertRaises(ValueError): normalize(invalid)

    def test_unknown_products_and_stale_tool_never_start_a_compilation(self):
        for raw in (-1,0,0xffffffff,0x100000000,0x60a10002,0x70a00002,True):
            with self.assertRaises(ValueError): compiler.target(raw)
        self.assertEqual(compiler.target(0x08602000),'t860')
        self.assertEqual(compiler.target(0x60001000),'g71')
        self.assertEqual(compiler.target(0x60a00002),'g71')
        self.assertEqual(compiler.compiler_product(0x60a00002),0x6000)
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder); (root/'bin').mkdir()
            (root/'bin/ogen-panfrost').write_bytes(b'changed')
            (root/'bin/compiler.json').write_text(json.dumps({'inputs':{},'binary_sha256':'0'*64}))
            with patch.object(build,'CACHE',root), self.assertRaises(ValueError): build.compiler()

    def test_nondeterminism_or_diagnostics_cannot_publish_a_complete_manifest(self):
        for diagnostic in (False,True):
            with tempfile.TemporaryDirectory() as folder:
                root=Path(folder); source=root/'inputs';source.mkdir()
                (source/'ui.vert.tgsi').write_text('VERT\nEND\n')
                output=root/'out'; calls=[]
                def run(args,**kwargs):
                    calls.append(args)
                    Path(args[3]).write_bytes(bytes([len(calls)])*16)
                    metadata = {'bytes':16, 'product':0x860, 'stage':'vertex',
                                'vertex_input_mask':255, 'vertex_sint_mask':242,
                                'work_registers':1, 'tls_bytes':0, 'wls_bytes':0,
                                'first_tag':8, 'ubo_count':1, 'sampler_count':0,
                                'attribute_count':1, 'sysval_ubo':1, 'sysvals':[], 'native':native()}
                    return subprocess.CompletedProcess(args,0,json.dumps(metadata),
                                                       'Unhandled intrinsic' if diagnostic else '')
                with patch.object(compiler.build,'compiler',return_value=(Path('/unused'),{})), \
                     patch.object(compiler,'FOLDER',source), patch.object(compiler,'SOURCES',('ui.vert.tgsi',)), \
                     patch.object(compiler.subprocess,'run',side_effect=run):
                    with self.assertRaises(ValueError): compiler.compile_shaders(0x08602000,output)
                self.assertEqual(len(calls), 1 if diagnostic else 2)
                self.assertFalse((output/'manifest.json').exists())

    def test_wrong_native_stage_product_and_uniform_binding_are_rejected(self):
        metadata = {'bytes':16, 'product':0x860, 'stage':'vertex',
                    'vertex_input_mask':255, 'vertex_sint_mask':242,
                    'work_registers':1, 'tls_bytes':0, 'wls_bytes':0,
                    'first_tag':8, 'ubo_count':1, 'sampler_count':0,
                    'attribute_count':1, 'sysval_ubo':1, 'sysvals':[], 'native':native()}
        compiler.validate_metadata(metadata, 16, 0x08602000, 'ui.vert.tgsi')
        g71 = {**metadata, 'product':0x6000, 'first_tag':0}
        compiler.validate_metadata(g71, 16, 0x60a00002, 'ui.vert.tgsi')
        for change in ({'product':0x60a0}, {'first_tag':8}):
            with self.assertRaises(ValueError):
                compiler.validate_metadata({**g71, **change}, 16, 0x60a00002, 'ui.vert.tgsi')
        for change in ({'product':0x6000}, {'stage':'fragment'},
                       {'sysvals':[1]}, {'bytes':32}, {'tls_bytes':-1},
                       {'vertex_input_mask':127}, {'vertex_sint_mask':0},
                       {'vertex_sint_mask':True}):
            with self.assertRaises(ValueError):
                compiler.validate_metadata({**metadata, **change}, 16, 0x08602000, 'ui.vert.tgsi')

    def test_explicit_input_types_follow_instance_wire_types_and_refuse_unknown_programs(self):
        from vertex_abi import masks, validate
        self.assertEqual(masks('ui.vert.tgsi'),(255,242))
        for name in compiler.SOURCES:
            if name.endswith('.frag.tgsi'):
                self.assertEqual(masks(name),(0,0))
                with self.assertRaises(ValueError):validate({'vertex_input_mask':255,'vertex_sint_mask':242},name)
        with self.assertRaises(ValueError):masks('third-party.vert.tgsi')

    def test_native_bindings_refuse_missing_truncated_or_cross_stage_metadata(self):
        from native_metadata import validate
        good=native('fragment',0x6000)
        validate(good,0x6000,'fragment',192)
        validate({**good,'varying_inputs':[[32,14],[0,0],[0,0],[39,16]]},0x6000,'fragment',192)
        changes=[None, {}, {**good,'schema':True}, {**good,'preload':[0,-1]},
                 {**good,'preload':[False,0]}, {**good,'preload':[0,1<<32]},
                 {**good,'contains_barrier':1}, {**good,'push_count':129},
                 {**good,'fragment':None}, {**good,'blend':[]},
                 {**good,'varying_inputs':[[1,1]]*2},
                 {**good,'varying_inputs':[[128,1]]},
                 {**good,'varying_inputs':[[32,0]]},
                 {**good,'varying_outputs':[[1,1]]*33}]
        for field,value in [('format',6),('return_offset',192),('return_offset',9),('type',True)]:
            changed=deepcopy(good);changed['blend'][0][field]=value;changes.append(changed)
        for bad in changes:
            with self.assertRaises(ValueError): validate(bad,0x6000,'fragment',192)
        with self.assertRaises(ValueError): validate(good,0x6000,'vertex',192)
        with self.assertRaises(ValueError): validate(good,0x860,'fragment',192)


if __name__=='__main__': unittest.main()
