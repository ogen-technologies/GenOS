"""Reproducible input identity for target-scoped releases, not per-unit images."""
from pathlib import Path
import os
import subprocess
from . import lab_repository as repo
from .catalog import ROOT
from .lab_checks import digest_file


def configuration(recipe):
    # Public trust inputs are identified by bytes, never by workstation paths.
    # Runtime disks/network toggles are deliberately not compilation inputs.
    files={}
    for name,limit in {'GEN_OS_STORE_CA':8192,'GEN_OS_CLOUD_CA':8192,'GEN_OS_UPDATE_ROOT':128*1024,
                       'GEN_OS_UPDATE_INSTALLED':8192}.items():
        value=os.environ.get(name)
        files[name]=digest_file(Path(value),limit) if value else None
    environment={name:value for name,value in os.environ.items()
                 if name.startswith('CARGO_PROFILE_RELEASE_') or name in (
                     'GEN_OS_STORE_HOST','GEN_OS_STORE_IP','GEN_OS_STORE_PORT',
                     'GEN_OS_CLOUD_HOST','GEN_OS_CLOUD_IP','GEN_OS_CLOUD_PORT',
                     'GEN_OS_UPDATE_PIN','GEN_OS_UPDATE_TEST_CONSENT',
                     'GEN_OS_BSP_STAGE','OGEN_PROBE_SESSION','CARGO','RUSTC',
                     'RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS')}
    result={'recipe':recipe.describe(),'public_input_hashes':files,'environment':environment}
    from . import project_bindings
    result['project_bindings']=project_bindings.identity(os.environ.get('GEN_OS_PROJECT_BINDINGS'))
    if 'native-inference' in getattr(getattr(recipe,'variant',None),'features',()):
        from . import pc_inference
        image=pc_inference.capsule(recipe.variant.name)
        model=pc_inference.model(recipe.variant.name)
        result['inference_public_inputs']={
            'capsule_sha256':pc_inference.hashed(image,32*1024*1024),
            'capsule_manifest_sha256':pc_inference.hashed(image.with_suffix('.json'),16384),
            'model_sha256':pc_inference.hashed(model,1536*1024*1024),
            'model_bytes':model.stat().st_size,
            'lock_sha256':pc_inference.hashed(ROOT/'native/inference/models.lock.json',65536),
            'admission':'unqualified-optional-profile',
        }
    return result


def inputs(recipe,*,root=ROOT):
    root=Path(root)
    files={root/'Cargo.toml',root/'Cargo.lock',root/'rust-toolchain.toml'}
    files.update(root/relative for relative in ('scripts/build_kernel.py','scripts/check_elf.py',
        'scripts/display_profiles.py','devices/support/build.py','devices/support/recipe.py',
        'devices/support/artifacts.py','devices/support/catalog.py','devices/support/release_build.py',
        'devices/support/deployment_adapters.py','devices/support/pc.py','devices/support/project_bindings.py'))
    files.update(root/'vendor/gen-cypher/rust'/name for name in ('Cargo.toml','build.rs')
                 if (root/'vendor/gen-cypher/rust'/name).is_file())
    if getattr(recipe.device,'kernel',None):
        # Boot composition may live outside the selected board directory (the
        # UEFI loader and signing tool). Its exact bytes belong to provenance.
        files.update(root/path.relative_to(ROOT) for path in recipe.device.kernel.extra_sources)
    for relative in ('crates','kernel','user','vendor/gen-cypher/rust/src',
                     'vendor/smoltcp','vendor/mqtt-protocol-core',f'devices/{recipe.device.id}'):
        folder=root/relative
        for path in folder.rglob('*'):
            if any(part in ('target','.git','node_modules','__pycache__','.pytest_cache') for part in path.relative_to(folder).parts): continue
            if path.is_file(): files.add(path)
            if len(files)>20000: raise ValueError('Release source budget exceeded')
    if 'native-inference' in getattr(getattr(recipe,'variant',None),'features',()):
        files.add(root/'devices/support/pc_inference.py')
        for directory in ('native/inference','tools/inference-lab'):
            files.update(p for p in (root/directory).rglob('*')
                         if p.is_file() and p.suffix in ('.rs','.toml','.cpp','.json','.py'))
    sources={str(path.relative_to(root)):digest_file(repo.local(root,path),16*1024**2)
             for path in sorted(files) if path.exists()}
    toolchain=subprocess.run(['rustc','-vV'],check=True,capture_output=True,timeout=10).stdout
    import hashlib
    result={'schema':1,'source_sha256':repo.identity(sources),
            'toolchain_sha256':hashlib.sha256(toolchain).hexdigest(),
            'configuration_sha256':repo.identity(configuration(recipe)),
            'bsp_sha256':recipe.bsp_sha256,'source_count':len(sources)}
    if recipe.device.id=='qemu-x86-64-uefi':
        from .pc_qualification import source_identity
        result['native_sources_sha256']=source_identity(root=root)
    return result


def finish(recipe,image,before,*,root=ROOT):
    if inputs(recipe,root=root)!=before:
        raise ValueError('Build inputs changed during compilation; no release provenance issued')
    return repo.save(root,Path(image).with_suffix('.provenance.json'),{
        **before,'kind':'ogen-release-build','image':repo.reference(root,image,repo.IMAGE_LIMIT),
        'device':recipe.device.id,'variant':recipe.variant.name,'os_version':recipe.os_version,
        'scope':'target','provisioning_abi':1},replace=True)
