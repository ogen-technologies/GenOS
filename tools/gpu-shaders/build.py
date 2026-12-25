#!/usr/bin/env python3
"""Build the pinned host-only Panfrost compiler. No device or OS-image changes."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
from urllib.request import urlopen

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CACHE = ROOT / '.tools/panfrost'
OPTIONS = ['--buildtype=debug', '--wrap-mode=nofallback', '-Dgallium-drivers=panfrost',
           '-Dvulkan-drivers=', '-Dplatforms=', '-Dglx=disabled', '-Degl=disabled',
           '-Dgbm=disabled', '-Dopengl=false', '-Dgles1=disabled', '-Dgles2=disabled',
           '-Dllvm=disabled', '-Dshared-glapi=disabled', '-Dtools=', '-Dvideo-codecs=',
           '-Dgallium-vdpau=disabled', '-Dgallium-va=disabled', '-Dlibunwind=disabled', '-Dzstd=disabled']


def digest(path):
    with path.open('rb') as stream: return hashlib.file_digest(stream, 'sha256').hexdigest()


def inputs():
    return {'mesa': json.loads((HERE/'compiler.lock.json').read_text()),
            'options': OPTIONS, 'adapter_sha256': {
        name: digest(HERE/name) for name in ('bridge.c', 'meson.build', 'build.py')}}


def environment():
    env = os.environ.copy()
    # Optional distro packages extracted here; never alter host /usr or HOME.
    deps = CACHE/'deps/usr'
    if deps.is_dir():
        env.update(PYTHONPATH=str(deps/'lib/python3/dist-packages'),
                   BISON_PKGDATADIR=str(deps/'share/bison'),
                   PKG_CONFIG_PATH=str(deps/'lib/x86_64-linux-gnu/pkgconfig'),
                   PATH=str(deps/'bin')+os.pathsep+env['PATH'])
    return env


def compiler():
    binary, metadata = CACHE/'bin/ogen-panfrost', CACHE/'bin/compiler.json'
    report = json.loads(metadata.read_text())
    if report['inputs'] != inputs() or report['binary_sha256'] != digest(binary):
        raise ValueError('Compiler changed; rebuild the pinned host tool')
    return binary, report


def build(fetch=False, jobs=4, rebuild=False, keep_build=False):
    if not 1 <= jobs <= 8: raise ValueError('Use 1..8 build jobs')
    CACHE.mkdir(parents=True, exist_ok=True)
    with (CACHE/'build.lock').open('a') as guard:
        try: fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError: raise ValueError('Another compiler build is active') from None
        if not rebuild:
            try: return compiler()[1]
            except (OSError, ValueError, KeyError): pass
        report = build_locked(fetch, jobs)
        if not keep_build:
            for name in ('source', 'build'):
                shutil.rmtree(CACHE/name)
        return report


def build_locked(fetch, jobs):
    build_inputs = inputs()
    lock = build_inputs['mesa']
    archive = CACHE/'mesa.tar.gz'
    if not archive.is_file():
        if not fetch: raise ValueError('Pinned source absent; run build.py --fetch explicitly')
        temporary = archive.with_suffix('.download')
        try:
            with urlopen(lock['url'], timeout=30) as response, temporary.open('xb') as out:
                size = 0
                while chunk := response.read(1024*1024):
                    size += len(chunk)
                    if size > lock['archive_max_bytes']: raise ValueError('Archive exceeds bound')
                    out.write(chunk)
            if digest(temporary) != lock['archive_sha256']: raise ValueError('Archive digest mismatch')
            temporary.replace(archive)
        finally: temporary.unlink(missing_ok=True)
    if archive.stat().st_size > lock['archive_max_bytes'] or digest(archive) != lock['archive_sha256']:
        raise ValueError('Pinned source digest mismatch')
    source_root = CACHE/'source'
    source = source_root/('mesa-mirror-'+lock['commit'])
    # Always restore tracked compiler sources from the verified archive before
    # rebuilding. Downloaded code cannot supply our adapter or Meson arguments.
    with tarfile.open(archive) as package:
        members = package.getmembers()
        if len(members) > 40000 or sum(m.size for m in members) > 1024**3:
            raise ValueError('Expanded archive exceeds bound')
        package.extractall(source_root, filter='data')
    adapter = source/'ogen-offline'; adapter.mkdir(exist_ok=True)
    for name in ('bridge.c','meson.build'): shutil.copyfile(HERE/name, adapter/name)
    root_meson = source/'meson.build'
    # Keep Mesa's pthread ABI, but namespace its emulated once symbols after
    # system headers: glibc now declares C23 call_once under _GNU_SOURCE too.
    # No warning is suppressed and no mutex layout/cast is changed.
    threads = source/'src/c11/threads.h'
    original = '#if defined(HAVE_THRD_CREATE)\n#include <threads.h>\n#else\n'
    replacement = original + '\n#define once_flag ogen_mesa_once_flag\n#define call_once ogen_mesa_call_once\n#undef ONCE_FLAG_INIT\n'
    contents = threads.read_text()
    if contents.count(original) != 1: raise ValueError('Pinned C11 shim changed')
    threads.write_text(contents.replace(original, replacement))
    with root_meson.open('a') as out: out.write("\nsubdir('ogen-offline')\n")
    env = environment(); build_dir = CACHE/'build'
    configure = ['meson','setup',str(build_dir),str(source),*OPTIONS]
    if (build_dir/'build.ninja').exists(): configure.append('--reconfigure')
    subprocess.run(configure, env=env, check=True, timeout=180)
    subprocess.run(['ninja','-C',str(build_dir),'-j',str(jobs),'ogen-offline/ogen-panfrost'],
                   env=env, check=True, timeout=900)
    if inputs() != build_inputs:
        raise ValueError('Compiler inputs changed during build; no tool published')
    destination = CACHE/'bin'; destination.mkdir(exist_ok=True)
    candidate = destination/'ogen-panfrost.new'
    shutil.copyfile(build_dir/'ogen-offline/ogen-panfrost', candidate)
    subprocess.run(['strip',str(candidate)],check=True,timeout=30)
    candidate.chmod(0o755); candidate.replace(destination/'ogen-panfrost')
    report = {'schema':1, 'inputs':build_inputs, 'binary_sha256':digest(destination/'ogen-panfrost'),
              'runtime_linked':False, 'hardware_qualified':False}
    (destination/'compiler.json').write_text(json.dumps(report,indent=2)+'\n')
    shutil.copyfile(source/'docs/license.rst', destination/'Mesa-LICENSE.txt')
    return report


if __name__ == '__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--fetch',action='store_true')
    parser.add_argument('--jobs',type=int,default=4)
    parser.add_argument('--rebuild',action='store_true',help='Rebuild even if the cached tool is verified')
    parser.add_argument('--keep-build',action='store_true',help='Keep compiler sources/objects for debugging')
    args=parser.parse_args()
    try: print(json.dumps(build(args.fetch,args.jobs,args.rebuild,args.keep_build),indent=2))
    except (OSError,ValueError,subprocess.SubprocessError) as error: parser.exit(2,str(error)+'\n')
