#!/usr/bin/env python3
"""Frozen-source IA diagnostic builds in the existing Cargo caches.

Copies public build sources only, never state, models, toolchains or target.
The distinct receipt is intentionally rejected by the release library.
"""
import argparse,fcntl,hashlib,json,os,shutil,subprocess,tarfile,tempfile
from pathlib import Path
import sys
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'scripts'))
from device_support.recipe import resolve_recipe
from device_support import artifacts,pc_inference
from check_elf import check
CACHE=ROOT/'target/native-inference'
SKIP={'target','.git','node_modules','__pycache__','.pytest_cache','.venv','.mypy_cache'}
SUFFIX={'.rs','.toml','.lock','.json','.py','.S','.ld','.h','.c','.cpp','.cmake','.txt','.md','.map','.def','.inc','.csv','.sh','.bin','.dat','.cbor','.pem','.svg','.ttf','.wgsl','.glsl','.spv'}

def paths():
    result={ROOT/name for name in ('Cargo.toml','Cargo.lock','rust-toolchain.toml')}
    for name in ('crates','kernel','user','devices','vendor','native','tools','scripts'):
        for parent,directories,files in os.walk(ROOT/name,followlinks=False):
            directories[:]=[part for part in directories if part not in SKIP and not (Path(parent)/part).is_symlink()]
            for file in files:
                path=Path(parent)/file
                if file.startswith('.env') or file in ('credentials','id_rsa','id_ed25519'):continue
                if name in ('crates','kernel','native','user','vendor') or path.suffix in SUFFIX or file in ('LICENSE','CMakeLists.txt'):
                    if path.is_symlink():raise ValueError('Snapshot build source may not be a symlink')
                    result.add(path)
                    if len(result)>20000:raise ValueError('Snapshot source count exceeded')
    return sorted(result)

def capture():
    CACHE.mkdir(parents=True,exist_ok=True)
    records={};size=0
    with tempfile.TemporaryDirectory(prefix='.snapshot-',dir=CACHE)as temporary:
        stage=Path(temporary)/'source';stage.mkdir(mode=0o700)
        for source in paths():
            if not source.is_file() or source.stat().st_size>16*1024**2:raise ValueError('Snapshot file bound/type')
            data=source.read_bytes();size+=len(data)
            if size>256*1024**2:raise ValueError('Snapshot byte budget')
            relative=str(source.relative_to(ROOT));records[relative]=hashlib.sha256(data).hexdigest()
            output=stage/relative;output.parent.mkdir(parents=True,exist_ok=True);output.write_bytes(data)
            shutil.copystat(source,output,follow_symlinks=False)
        for relative,digest in records.items():
            if hashlib.sha256((ROOT/relative).read_bytes()).hexdigest()!=digest:raise ValueError('Source changed during snapshot capture; no build started')
        if {str(path.relative_to(ROOT))for path in paths()}!=set(records):raise ValueError('Source list changed during capture')
        # Other owners can be between editing a manifest and refreshing their
        # lock. Resolve ONLY this captured copy, offline, and archive the exact
        # resulting lock as a source input. The real workspace lock is untouched.
        with Path('/tmp/ogen-cargo-resolution.lock').open('a')as lock:
            fcntl.flock(lock,fcntl.LOCK_EX)
            subprocess.run(['cargo','metadata','--offline','--format-version','1','--manifest-path',str(stage/'Cargo.toml')],stdout=subprocess.DEVNULL,check=True)
        records['Cargo.lock']=hashlib.sha256((stage/'Cargo.lock').read_bytes()).hexdigest()
        identity=hashlib.sha256(json.dumps(records,sort_keys=True,separators=(',',':')).encode()).hexdigest()
        archives=CACHE/'source-archives';archives.mkdir(exist_ok=True);archive=archives/(identity+'.tar.gz')
        if not archive.exists():
            with tarfile.open(archive,'x:gz',format=tarfile.USTAR_FORMAT)as out:
                for relative in records:out.add(stage/relative,arcname=relative,recursive=False)
        folder=CACHE/'source-snapshot';previous=CACHE/'source-snapshot.previous'
        if previous.exists():shutil.rmtree(previous)
        if folder.exists():folder.rename(previous)
        stage.rename(folder)
        if previous.exists():shutil.rmtree(previous)
    return folder,identity,records,archive

def build(variant='inference-preview'):
    lock=CACHE/'.snapshot-build.lock';CACHE.mkdir(parents=True,exist_ok=True)
    with lock.open('a')as owner:
        fcntl.flock(owner,fcntl.LOCK_EX)
        recipe=resolve_recipe('qemu-x86-64-uefi',variant,'1280x800','desktop',{'inference-selftest'})
        source,identity,records,archive=capture()
        print('SOURCE_FROZEN '+identity,flush=True)
        common=['--manifest-path',str(source/'Cargo.toml'),'--offline','--locked','--release','--target','x86_64-unknown-none']
        env=dict(os.environ,RUSTFLAGS='-C relocation-model=static -C opt-level=s')
        subprocess.run(['cargo','build','-p','gen-user-demo','-p','gen-user-builtin','-p','gen-project-runner','--target-dir',str(ROOT/'target/user'),*common],cwd=ROOT,env=env,check=True)
        frozen=CACHE/'frozen-inputs';frozen.mkdir(exist_ok=True)
        inputs={}
        for key,path in [('GEN_OS_USER_ELF',ROOT/'target/user/x86_64-unknown-none/release/gen-user-demo'),('GEN_OS_APPS_ELF',ROOT/'target/user/x86_64-unknown-none/release/gen-user-builtin'),('GEN_OS_PROJECT_ELF',ROOT/'target/user/x86_64-unknown-none/release/gen-project-runner'),('GEN_OS_INFERENCE_ELF',pc_inference.capsule(variant))]:
            data=path.read_bytes();digest=hashlib.sha256(data).hexdigest();output=frozen/digest
            if not output.exists():
                with output.open('xb')as stream:stream.write(data)
            if hashlib.sha256(output.read_bytes()).hexdigest()!=digest:raise ValueError('Frozen executable changed')
            inputs[key]=str(output)
        env=dict(os.environ,**inputs,GEN_OS_DEVICE=recipe.device.id,GEN_OS_DEVICE_VARIANT=recipe.variant.name,
            RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft" -C relocation-model=static --cfg aes_force_soft --cfg polyval_force_soft --cfg chacha20_force_soft')
        env.update(recipe.display.environment())
        features=','.join((recipe.device.kernel.feature,*recipe.variant.features,*recipe.features))
        subprocess.run(['cargo','build','-p','gen-kernel','--target-dir',str(recipe.cache),'--no-default-features','--features',features,*common],cwd=ROOT,env=env,check=True)
        check(recipe.elf,device=recipe.device)
        for relative,digest in records.items():
            if hashlib.sha256((source/relative).read_bytes()).hexdigest()!=digest:raise ValueError('Frozen source changed during build')
        image=artifacts.publish(recipe)
        receipt={'schema':1,'kind':'ogen-inference-snapshot-build','scope':'isolated-diagnostic','source_sha256':identity,'variant':variant,
            'source_archive':str(archive.relative_to(ROOT)),'source_archive_sha256':hashlib.sha256(archive.read_bytes()).hexdigest(),'source_count':len(records),'bsp_sha256':recipe.bsp_sha256,
            'image':{'path':str(image.relative_to(ROOT)),'sha256':hashlib.sha256(image.read_bytes()).hexdigest(),'bytes':image.stat().st_size},
            'capsule_sha256':Path(inputs['GEN_OS_INFERENCE_ELF']).name,'native_assistant_admitted':False,
            'release_promotion_admitted':False,'duplicated_target_directory':False}
        image.with_suffix('.provenance.json').write_text(json.dumps(receipt,indent=2)+'\n')
        (ROOT/'artifacts/inference-snapshot-build.json').write_text(json.dumps(receipt,indent=2)+'\n')
        print(image)

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--variant',choices=('inference-preview','inference-2b-preview','inference-avx2-preview'),default='inference-preview')
    build(parser.parse_args().variant)
