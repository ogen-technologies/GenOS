#!/usr/bin/env python3
"""Compile registered compositor shaders twice, offline, into research artifacts.

This produces actual Mali machine code, not a qualified driver package. Native
identity, shader ABI/blend/IO bindings and pixel agreement still require hardware
qualification. No output is copied into an OS image or sent to a device.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import build
from frontend import normalize
import native_metadata
import vertex_abi

SOURCES = ('ui.vert.tgsi','ui.frag.tgsi','texture.frag.tgsi','layer.frag.tgsi',
           'backdrop.frag.tgsi','glass.frag.tgsi','blur.frag.tgsi')
FOLDER = build.ROOT/'kernel/src/drivers/shaders'


def compiler_product(gpu_id):
    if type(gpu_id) is not int or not 0 <= gpu_id <= 0xffffffff:
        raise ValueError('GPU_ID must be an unsigned 32-bit measured word')
    product = gpu_id >> 16
    model = product & 0xf00f if product & 0xf000 else product
    if model not in (0x860,0x6000):
        raise ValueError('Supported compiler targets are T860 and G71; no inferred GPU identity')
    return model


def target(gpu_id):
    return 't860' if compiler_product(gpu_id) == 0x860 else 'g71'


def validate_metadata(metadata, size, gpu_id, name):
    vertex_abi.validate(metadata, name)
    if (metadata['bytes'] != size or size % 16
        or metadata['product'] != compiler_product(gpu_id)
        or metadata['stage'] != ('vertex' if name.endswith('.vert.tgsi') else 'fragment')):
        raise ValueError('Native metadata target, stage or size mismatch')
    for key, maximum in (('work_registers', 256), ('tls_bytes', 16*1024*1024),
                         ('wls_bytes', 16*1024*1024), ('first_tag', 15),
                         ('ubo_count', 32), ('sampler_count', 32), ('attribute_count', 32),
                         ('sysval_ubo', 32)):
        if type(metadata[key]) is not int or not 0 <= metadata[key] <= maximum:
            raise ValueError('Invalid native shader metadata: '+key)
    if compiler_product(gpu_id) == 0x6000 and metadata['first_tag'] != 0:
        raise ValueError('Midgard tag in Bifrost program')
    sysvals = metadata['sysvals']
    if (not isinstance(sysvals, list) or len(sysvals) > 32
        or any(type(item) is not int or not 0 <= item <= 0xffffffff for item in sysvals)
        or (sysvals and metadata['sysval_ubo'] >= metadata['ubo_count'])):
        raise ValueError('Invalid system uniform metadata')
    native_metadata.validate(metadata.get('native'), compiler_product(gpu_id), metadata['stage'], size)
    # This frontend explicitly disables UBO-to-push lowering. A nonzero count
    # would need an additional word-binding table, not an inferred upload.
    if metadata['native']['push_count'] != 0:
        raise ValueError('Unexpected pushed uniforms in the no-push compiler contract')


def compile_shaders(gpu_id, output, profile='compositor'):
    if profile == 'compositor':
        sources, folder = SOURCES, FOLDER
    elif profile == 'diagnostic-flat':
        sources, folder = ('diagnostic-flat.frag.tgsi',), build.HERE/'sources'
    elif profile == 'diagnostic-sampled':
        sources, folder = ('diagnostic-sampled.frag.tgsi',), build.HERE/'sources'
    else:
        raise ValueError('Unknown trusted shader profile')
    family = target(gpu_id)
    executable, compiler = build.compiler()
    output.mkdir(parents=True, exist_ok=False, mode=0o700)
    manifest = {'schema':1, 'kind':'ogen-offline-mali-research', 'abi':1,
                'profile':profile,
                'requested_gpu_id':gpu_id, 'compiler_target':family,
                'compiler_product':compiler_product(gpu_id),
                'revision':gpu_id & 0xffff, 'compiler':compiler,
                'frontend_sha256':{name:build.digest(build.HERE/name)
                                   for name in ('compile.py','frontend.py','native_metadata.py','vertex_abi.py')},
                'hardware_qualified':False, 'runtime_loadable':False,
                'driver_abi_complete':False, 'reproducible':True, 'shaders':{}}
    # Compiler diagnostics/optimization controls must not depend on the shell.
    env = {'PATH':os.defpath, 'LC_ALL':'C'}
    for name in sources:
        source = folder/name
        if not 0 < source.stat().st_size < 16384: raise ValueError('Unbounded shader source')
        source_bytes = source.read_bytes()
        normalized = normalize(source_bytes)
        first = None
        for iteration in range(2):
            with tempfile.TemporaryDirectory(prefix='ogen-shader-') as temp:
                code = Path(temp)/'shader.bin'
                snapshot = Path(temp)/'shader.tgsi'
                snapshot.write_bytes(normalized)
                result = subprocess.run([str(executable),family,str(snapshot),str(code),hex(vertex_abi.masks(name)[1])],
                                        env=env,capture_output=True,text=True,timeout=30)
                if result.returncode or result.stderr.strip():
                    raise ValueError(f'{name}: compiler failed ({result.returncode}): {result.stderr[-4096:]}')
                metadata = json.loads(result.stdout)
                if not 0 < code.stat().st_size <= 65536: raise ValueError('Unbounded native code')
                data = code.read_bytes()
                validate_metadata(metadata, len(data), gpu_id, name)
                sample = (data, metadata)
                if iteration == 0: first = sample
                elif sample != first: raise ValueError(f'{name}: compiler output is not reproducible')
        binary_name = name.removesuffix('.tgsi')+'.bin'
        with (output/binary_name).open('xb') as stream: stream.write(first[0])
        manifest['shaders'][name] = {**first[1], 'file':binary_name,
             'source_sha256':hashlib.sha256(source_bytes).hexdigest(),
             'normalized_sha256':hashlib.sha256(normalized).hexdigest(),
             'code_sha256':hashlib.sha256(first[0]).hexdigest(),
             'entry':0, 'fits_no_spill_contract':first[1]['tls_bytes']==0 and first[1]['wls_bytes']==0}
    if build.compiler()[1] != compiler or manifest['frontend_sha256'] != {
        name:build.digest(build.HERE/name) for name in ('compile.py','frontend.py','native_metadata.py','vertex_abi.py')
    }:
        raise ValueError('Compiler or frontend changed during compilation')
    # Published only after every pair matched; partial directories have no
    # complete manifest and cannot be treated as a successful bundle.
    (output/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    return manifest


if __name__ == '__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gpu-id',type=lambda text:int(text,0),required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--profile',choices=('compositor','diagnostic-flat','diagnostic-sampled'),default='compositor')
    args=parser.parse_args()
    try:
        result=compile_shaders(args.gpu_id,args.output,args.profile)
        print(f"PASS: {len(result['shaders'])} reproducible native programs for {result['compiler_target']}; hardware unqualified")
    except (OSError,ValueError,KeyError,subprocess.SubprocessError) as error: parser.exit(2,str(error)+'\n')
