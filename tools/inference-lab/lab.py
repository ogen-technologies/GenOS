#!/usr/bin/env python3
"""Pinned local inference acquisition/build. No host install, vault or device I/O."""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import tarfile
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / 'target/native-inference'
LOCK = ROOT / 'native/inference/models.lock.json'


def assets():
    value = json.loads(LOCK.read_text())
    if value.get('schema') != 1 or value.get('scope') != 'ogen-local-inference-assets':
        raise ValueError('Unknown inference asset lock')
    return value['assets']


def fingerprint(path):
    digest = hashlib.sha256()
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, 'rb') as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode):
            raise ValueError('Regular asset file required')
        while block := stream.read(1024 * 1024):
            digest.update(block)
        after = os.fstat(stream.fileno())
        if (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns):
            raise ValueError('Asset changed while hashing')
    return before.st_size, digest.hexdigest()


def checked(path, entry):
    if fingerprint(path) != (entry['bytes'], entry['sha256']):
        raise ValueError('Asset bytes differ from the pinned model/source')
    return path


def acquire(name):
    entry = assets()[name]
    folder = CACHE / ('downloads' if entry['kind'] == 'source' else 'models')
    folder.mkdir(parents=True, exist_ok=True); folder.chmod(0o700)
    output = folder / entry['file']
    if output.exists() or output.is_symlink():
        return checked(output, entry)
    with tempfile.TemporaryDirectory(prefix='.acquire-', dir=folder) as temporary:
        stage = Path(temporary) / 'asset'
        request = urllib.request.Request(entry['url'], headers={'User-Agent': 'OGEN-inference-lab/1'})
        started = time.monotonic(); size = 0; digest = hashlib.sha256()
        with urllib.request.urlopen(request, timeout=45) as response, stage.open('xb') as stream:
            os.fchmod(stream.fileno(), 0o600)
            if response.geturl().split(':', 1)[0] != 'https':
                raise ValueError('Model redirect must retain HTTPS')
            length = response.headers.get('Content-Length')
            if length is not None and int(length) != entry['bytes']:
                raise ValueError('Asset download size differs from the lock')
            while block := response.read(1024 * 1024):
                size += len(block)
                if size > entry['bytes'] or time.monotonic() - started > 1800:
                    raise ValueError('Asset acquisition budget exceeded')
                digest.update(block); stream.write(block)
            stream.flush(); os.fsync(stream.fileno())
        if (size, digest.hexdigest()) != (entry['bytes'], entry['sha256']):
            raise ValueError('Downloaded asset identity differs from the lock')
        try:
            os.link(stage, output, follow_symlinks=False)
        except FileExistsError:
            checked(output, entry)
    return output


def source(name):
    entry = assets()[name]
    if entry['kind'] != 'source':
        raise ValueError('A pinned source archive is required')
    archive = checked(CACHE / 'downloads' / entry['file'], entry)
    folder = CACHE / 'sources' / (name + '-' + entry['commit'])
    if folder.exists():
        if folder.is_symlink() or not (folder / '.ogen-source.json').is_file():
            raise ValueError('Source cache has no matching origin')
        if json.loads((folder / '.ogen-source.json').read_text()) != entry:
            raise ValueError('Source cache origin differs')
        verify_source_tree(folder,archive)
        return folder
    folder.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.source-', dir=folder.parent) as temporary:
        stage = Path(temporary) / 'tree'; stage.mkdir(mode=0o700)
        total = 0; count = 0; prefix = None
        with tarfile.open(archive, 'r:gz') as packed:
            for member in packed:
                count += 1
                parts = PurePosixPath(member.name).parts
                if not parts or member.name.startswith('/') or '..' in parts or count > 20000:
                    raise ValueError('Invalid source archive path/budget')
                prefix = prefix or parts[0]
                if parts[0] != prefix or member.issym() or member.islnk() or member.isdev() or member.issparse():
                    raise ValueError('Invalid source archive member')
                output = stage.joinpath(*parts[1:])
                if member.isdir():
                    output.mkdir(parents=True, exist_ok=True); continue
                if not member.isfile() or member.size > 64 * 1024**2:
                    raise ValueError('Invalid source archive type/extent')
                total += member.size
                if total > 512 * 1024**2:
                    raise ValueError('Source archive expansion budget')
                output.parent.mkdir(parents=True, exist_ok=True)
                with packed.extractfile(member) as incoming, output.open('xb') as stream:
                    shutil.copyfileobj(incoming, stream, 1024 * 1024)
                output.chmod(0o600 | (member.mode & 0o111))
        (stage / '.ogen-source.json').write_text(json.dumps(entry, sort_keys=True))
        stage.rename(folder)
    verify_source_tree(folder,archive)
    return folder


def verify_source_tree(folder,archive):
    """Bind every cached source byte to the already verified immutable tar."""
    files={};prefix=None;total=0
    with tarfile.open(archive,'r:gz')as packed:
        for member in packed:
            parts=PurePosixPath(member.name).parts
            if not parts or member.name.startswith('/')or '..'in parts:raise ValueError('Source path')
            prefix=prefix or parts[0]
            if parts[0]!=prefix or member.issym()or member.islnk()or member.isdev()or member.issparse():raise ValueError('Source type')
            if member.isdir():continue
            if not member.isfile()or member.size>64*1024**2:raise ValueError('Source extent')
            relative=Path(*parts[1:]);total+=member.size
            if total>512*1024**2 or len(files)>=20000 or relative in files:raise ValueError('Source tree budget/duplicate')
            with packed.extractfile(member)as incoming:
                digest=hashlib.file_digest(incoming,'sha256').hexdigest()
            if fingerprint(folder/relative)!=(member.size,digest):raise ValueError('Cached source differs from pinned archive')
            files[relative.as_posix()]=digest
    actual=set()
    for path in folder.rglob('*'):
        if path.is_symlink():raise ValueError('Cached source link')
        if path.is_file()and path.name!='.ogen-source.json':
            relative=path.relative_to(folder).as_posix()
            if relative=='bindings/javascript/package.json' and folder.name=='whisper-source-d1be6fde11ac6e0407606b4e42fe72d34add8037':
                # Pinned CMake emits this JS manifest in its source directory
                # even with every example disabled. It is not compiler input;
                # accept only the exact deterministic template substitutions.
                template=(folder/'bindings/javascript/package-tmpl.json').read_bytes()
                if path.read_bytes()not in (template.replace(b'@WHISPER_VERSION@',b'1.9.5'),template.replace(b'@WHISPER_VERSION@',b'1.9.5-dev')):raise ValueError('Unexpected generated Whisper manifest')
                continue
            actual.add(relative)
    if actual!=set(files):raise ValueError('Cached source has unpinned members')
    return hashlib.sha256(json.dumps(files,sort_keys=True,separators=(',',':')).encode()).hexdigest()


def build_llama(profile='sse2'):
    if profile not in ('sse2','avx2'):raise ValueError('Explicit admitted compiler ISA profile required')
    tree = source('llama-source')
    build = CACHE / ('build/llama-cpu-'+profile)
    flags = '-O2 -march=x86-64 -msse2 -mno-avx -mno-avx2 -mno-fma -ffunction-sections -fdata-sections'
    if profile=='avx2':flags='-O2 -march=x86-64 -mavx2 -mfma -mf16c -mbmi2 -msse4.2 -ffunction-sections -fdata-sections'
    options = ['-DCMAKE_BUILD_TYPE=Release', '-DBUILD_SHARED_LIBS=OFF', '-DGGML_BACKEND_DL=OFF',
        '-DGGML_NATIVE=OFF', '-DGGML_OPENMP=OFF', '-DGGML_BLAS=OFF', '-DGGML_CUDA=OFF',
        '-DGGML_VULKAN=OFF', '-DGGML_METAL=OFF', '-DGGML_AVX=OFF', '-DGGML_AVX2=OFF',
        '-DGGML_AVX512=OFF', '-DGGML_FMA=OFF', '-DGGML_F16C=OFF', '-DLLAMA_BUILD_COMMON=OFF',
        '-DGGML_BMI2=OFF', '-DGGML_SSE42=OFF',
        '-DLLAMA_BUILD_TESTS=OFF', '-DLLAMA_BUILD_TOOLS=OFF', '-DLLAMA_BUILD_SERVER=OFF',
        '-DLLAMA_BUILD_EXAMPLES=OFF', '-DLLAMA_BUILD_APP=OFF', '-DLLAMA_BUILD_UI=OFF',
        '-DGGML_CCACHE=OFF', '-DCMAKE_C_FLAGS=' + flags, '-DCMAKE_CXX_FLAGS=' + flags]
    if profile=='avx2':
        enabled={'GGML_AVX','GGML_AVX2','GGML_FMA','GGML_F16C','GGML_BMI2','GGML_SSE42'}
        options=[option.replace('=OFF','=ON')if option[2:].split('=',1)[0]in enabled else option for option in options]
    subprocess.run(['cmake', '-S', str(tree), '-B', str(build), '-G', 'Ninja', *options], check=True)
    subprocess.run(['cmake', '--build', str(build), '--target', 'llama', '--parallel', '2'], check=True)
    worker = ROOT / 'native/inference/worker.cpp'
    binary = CACHE / ('ogen-llama-capsule'+('-avx2'if profile=='avx2'else''))
    libraries = [build / path for path in ('src/libllama.a', 'ggml/src/libggml-cpu.a',
        'ggml/src/libggml.a', 'ggml/src/libggml-base.a')]
    # The schema converter needs exactly these three pure upstream helpers.
    # Copy their pinned bodies verbatim rather than linking common.cpp's OS,
    # networking, CLI and environment machinery into the isolated capsule.
    common = (tree/'common/common.cpp').read_text()
    bodies=[]
    for name in ('join','split','repeat'):
        matches=re.findall(r'^std::(?:string|vector<std::string>) string_'+name+r'\([^\n]*\) \{.*?^\}',common,re.M|re.S)
        if len(matches)!=1:raise ValueError('Pinned schema helper boundary differs')
        bodies.append(matches[0])
    support=build/'ogen-schema-support.cpp'
    support.write_text('// Verbatim MIT helpers from pinned llama.cpp common.cpp.\n#include <string>\n#include <vector>\n#include <sstream>\n'+'\n\n'.join(bodies)+'\n')
    subprocess.run(['g++', *flags.split(), '-fno-pie', '-no-pie', '-static',
        '-Wl,-Ttext-segment=0x60000000', '-Wl,--gc-sections', '-Wl,-z,noexecstack',
        '-Wl,-z,relro', '-Wl,-z,now', '-Wl,--build-id=none',
        '-Wl,--wrap=ggml_backend_load_all', '-Wl,--wrap=ggml_backend_load_all_from_path',
        '-I' + str(tree / 'include'), '-I' + str(tree / 'ggml/include'),
        '-I' + str(tree / 'common'), '-I' + str(tree / 'vendor'), str(worker),
        str(tree/'common/json-schema-to-grammar.cpp'), str(tree/'common/json-schema.cpp'), str(tree/'common/unicode.cpp'), str(tree/'common/json.cpp'), str(tree/'common/trie.cpp'), str(support),
        '-Wl,--start-group', *map(str, libraries), '-Wl,--end-group', '-lm', '-pthread',
        '-o', str(binary)], check=True)
    capsule_hash = fingerprint(binary)
    inputs = {'schema': 1, 'scope': 'host-built-inference-capsule', 'engine': assets()['llama-source'],
        'model': 'selected-by-rust-verified-asset', 'isa': 'x86_64-sse2'if profile=='sse2'else'x86_64-avx2-fma', 'threads': 1,
        'worker_sha256': fingerprint(worker)[1], 'image_bytes': capsule_hash[0],
        'schema_helpers_sha256': fingerprint(support)[1], 'prefill_batch':128,
        'image_sha256': capsule_hash[1], 'native_ogen_admitted': False,
        'cxx_runtime': subprocess.run(['g++', '--version'], capture_output=True, check=True, text=True).stdout.splitlines()[0],
        'source_tree_sha256':verify_source_tree(tree,checked(CACHE/'downloads'/assets()['llama-source']['file'],assets()['llama-source'])),
        'static_runtime':{name:fingerprint(Path(subprocess.run(['g++','-print-file-name='+name],capture_output=True,check=True,text=True).stdout.strip()).resolve())[1]
                          for name in ('libc.a','libstdc++.a','libgcc.a','libgcc_eh.a','libm.a','libpthread.a')},
        'archives': {str(lib.relative_to(build)): fingerprint(lib)[1] for lib in libraries}}
    binary.with_suffix('.json').write_text(json.dumps(inputs, indent=2) + '\n')
    return build


def build_whisper(profile='avx2'):
    if profile not in ('sse2','avx2'):raise ValueError('Explicit CPU profile required')
    tree=source('whisper-source');build=CACHE/('build/whisper-cpu-'+profile)
    flags='-O2 -march=x86-64 -msse2 -mno-avx -mno-avx2 -mno-fma -ffunction-sections -fdata-sections'
    if profile=='avx2':flags='-O2 -march=x86-64 -mavx2 -mfma -mf16c -mbmi2 -msse4.2 -ffunction-sections -fdata-sections'
    options=['-DCMAKE_BUILD_TYPE=Release','-DBUILD_SHARED_LIBS=OFF','-DGGML_BACKEND_DL=OFF','-DGGML_NATIVE=OFF',
             '-DGGML_OPENMP=OFF','-DGGML_BLAS=OFF','-DGGML_CUDA=OFF','-DGGML_VULKAN=OFF','-DGGML_METAL=OFF',
             '-DGGML_AVX512=OFF','-DGGML_AMX_TILE=OFF','-DGGML_AMX_INT8=OFF','-DGGML_AMX_BF16=OFF',
             '-DWHISPER_BUILD_TESTS=OFF','-DWHISPER_BUILD_EXAMPLES=OFF','-DWHISPER_BUILD_SERVER=OFF','-DWHISPER_BUILD_IS_DEV=OFF',
             '-DGGML_CCACHE=OFF','-DCMAKE_C_FLAGS='+flags,'-DCMAKE_CXX_FLAGS='+flags]
    options+=['-DGGML_'+name+'='+('ON'if profile=='avx2'else'OFF')for name in('AVX','AVX2','FMA','F16C','BMI2','SSE42')]
    subprocess.run(['cmake','-S',str(tree),'-B',str(build),'-G','Ninja',*options],check=True)
    subprocess.run(['cmake','--build',str(build),'--target','whisper','--parallel','2'],check=True)
    worker=ROOT/'native/inference/whisper.cpp';binary=CACHE/('ogen-whisper-capsule-'+profile)
    libraries=[build/p for p in('src/libwhisper.a','ggml/src/libggml-cpu.a','ggml/src/libggml.a','ggml/src/libggml-base.a')]
    subprocess.run(['g++',*flags.split(),'-fno-pie','-no-pie','-static','-Wl,-Ttext-segment=0x60000000',
                    '-Wl,--gc-sections','-Wl,-z,noexecstack','-Wl,-z,relro','-Wl,-z,now','-Wl,--build-id=none',
                    '-Wl,--wrap=ggml_backend_load_all','-Wl,--wrap=ggml_backend_load_all_from_path',
                    '-I'+str(tree/'include'),'-I'+str(tree/'ggml/include'),str(worker),
                    '-Wl,--start-group',*map(str,libraries),'-Wl,--end-group','-lm','-pthread','-o',str(binary)],check=True)
    entry=assets()['whisper-source']
    binary.with_suffix('.json').write_text(json.dumps({'schema':1,'engine':entry,'worker_sha256':fingerprint(worker)[1],
        'image_sha256':fingerprint(binary)[1],'image_bytes':binary.stat().st_size,'threads':1,'isa':'x86_64-'+profile,
        'source_tree_sha256':verify_source_tree(tree,checked(CACHE/'downloads'/entry['file'],entry)),
        'native_ogen_admitted':False,'native_audio_capture_admitted':False},indent=2)+'\n')
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    fetch = commands.add_parser('acquire'); fetch.add_argument('asset', choices=assets())
    extract = commands.add_parser('source'); extract.add_argument('asset', choices=['llama-source', 'whisper-source'])
    compile=commands.add_parser('build-llama');compile.add_argument('--profile',choices=('sse2','avx2'),default='sse2')
    voice=commands.add_parser('build-whisper');voice.add_argument('--profile',choices=('sse2','avx2'),default='avx2')
    args = parser.parse_args()
    value = acquire(args.asset) if args.action == 'acquire' else source(args.asset) if args.action == 'source' else build_whisper(args.profile) if args.action=='build-whisper' else build_llama(args.profile)
    print(value)


if __name__ == '__main__':
    main()
