"""Trusted host check registry. A device JSON cannot provide a command."""
from datetime import datetime,timezone
import argparse
import json
import hashlib
import os
import stat
from pathlib import Path
import sys

from .catalog import ROOT, identifier
from .discovery.transports import bounded
from .lab import write
from .lab_adapters import ADAPTERS


def digest_file(path, maximum=256*1024**2):
    descriptor=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    with os.fdopen(descriptor,'rb') as stream:
        info=os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size>maximum:
            raise ValueError('Invalid or oversized check input')
        checksum,total=hashlib.sha256(),0
        while data:=stream.read(65536):
            total+=len(data)
            if total>maximum:raise ValueError('Check input grew beyond its bound')
            checksum.update(data)
        return checksum.hexdigest()


def bindings(args):
    adapter=ADAPTERS[args.device]
    paths={'image':args.image,'metadata':args.image.with_suffix('.json'),
           'bootloader':args.bootloader_image}
    paths.update({'snapshot/'+name:args.snapshot/name for name in adapter.snapshot_files})
    inputs={label:digest_file(path) for label,path in paths.items()}
    sources=set((ROOT/'devices/support').rglob('*.py'))|set(adapter.offline_entry.parent.glob('*.py'))
    sources.update(adapter.offline_entry.parent/name for name in adapter.offline_data_files)
    sources.update(path for path in (ROOT/'scripts').glob('*.py') if not path.name.startswith('test_'))
    sources.update((ROOT/'scripts/device_support').glob('*.py'))
    from .lab_dependencies import source_closure
    python={path for path in sources if path.suffix=='.py'}
    sources=(sources-python)|source_closure(ROOT,adapter.offline_entry,python)
    # Non-Python/dynamically consumed data remain explicit adapter dependencies.
    sources.update(adapter.offline_entry.parent/name for name in adapter.offline_data_files)
    sources.update(adapter.offline_entry.parent/name for name in
                   ('device.json','probe.json','porting.json','development.json')
                   if (adapter.offline_entry.parent/name).is_file())
    checksum=hashlib.sha256()
    for path in sorted(sources):
        checksum.update(str(path.relative_to(ROOT)).encode()+b'\0'+digest_file(path,2*1024**2).encode()+b'\0')
    environment={name:os.environ.get(name) for name in
                 ('QEMU','QEMU_DATA','PATH','PYTHONPATH','LD_LIBRARY_PATH','QEMU_MODULE_DIR')}
    return {'binding_schema':2,'inputs':inputs,'tool_sources_sha256':checksum.hexdigest(),
            'source_dependencies':[str(path.relative_to(ROOT)) for path in sorted(sources)],
            'python_runner_sha256':digest_file(Path(sys.executable).resolve()),
            'environment_sha256':hashlib.sha256(json.dumps(environment,sort_keys=True).encode()).hexdigest()}


def require_checks(path,args):
    from .discovery.bundle import read
    report=json.loads(read(Path(path),1024**2))
    adapter=ADAPTERS.get(args.device)
    expected=checks_for(args,adapter) if adapter else frozenset()
    if (not isinstance(report,dict) or adapter is None or report.get('schema')!=1
            or report.get('kind')!='ogen-native-image-check-batch' or report.get('device')!=args.device
            or report.get('all_checks_passed') is not True or report.get('device_mutations') is not False
            or report.get('installation_ready') is not False or not isinstance(report.get('checks'),list)
            or len(report['checks'])!=len(expected) or not expected
            or any(not isinstance(check,dict) or not isinstance(check.get('id'),str)
                   or check.get('passed') is not True for check in report['checks'])
            or {check.get('id') for check in report['checks']}!=expected
            or report.get('input_stability_verified') is not True or report.get('checked_binding')!=bindings(args)):
        raise ValueError('Accepted checks do not match the exact current image, originals and tool sources')


def checks_for(args,adapter):
    """A write flag adds reviewed checks; metadata can never remove the base."""
    if not (adapter.write_offline_checks or adapter.return_offline_checks or adapter.normal_boot_offline_checks or adapter.gpu_dependency_offline_checks or adapter.gpu_identity_offline_checks or adapter.gpu_reset_offline_checks or adapter.gpu_irq_offline_checks or adapter.gpu_memory_offline_checks or adapter.gpu_dma_offline_checks or adapter.gpu_clear_offline_checks or adapter.gpu_job_irq_offline_checks or adapter.gpu_fault_offline_checks or adapter.gpu_shader_offline_checks or adapter.gpu_sampled_offline_checks or adapter.gpu_effects_offline_checks or adapter.gpu_materials_offline_checks or adapter.gpu_vertex_offline_checks or adapter.gpu_raster_offline_checks or adapter.display_irq_offline_checks or adapter.display_path_offline_checks or adapter.display_update_offline_checks or adapter.gpu_scanout_offline_checks or adapter.display_stream_offline_checks or adapter.native_scene_offline_checks or adapter.charger_read_offline_checks or adapter.power_read_offline_checks or adapter.charge_trial_offline_checks or adapter.runtime_trial_offline_checks or adapter.recovery_trial_offline_checks or adapter.usb_report_offline_checks):return adapter.offline_checks
    from .discovery.bundle import read
    metadata=json.loads(read(args.image.with_suffix('.json'),65536))
    if not isinstance(metadata,dict):raise ValueError('Image metadata object required')
    return (adapter.offline_checks
            | (adapter.write_offline_checks if metadata.get('storage_write_probe') is True or metadata.get('storage_volume_probe') is True else frozenset())
            | (adapter.return_offline_checks if metadata.get('return_to_fastboot') is True else frozenset())
            | (adapter.normal_boot_offline_checks if metadata.get('normal_boot_probe') is True else frozenset())
            | (adapter.gpu_dependency_offline_checks if metadata.get('gpu_dependency_probe') is True else frozenset())
            | (adapter.gpu_identity_offline_checks if metadata.get('gpu_identity_probe') is True else frozenset())
            | (adapter.gpu_reset_offline_checks if metadata.get('gpu_reset_probe') is True else frozenset())
            | (adapter.gpu_irq_offline_checks if metadata.get('gpu_irq_probe') is True else frozenset())
            | (adapter.gpu_memory_offline_checks if metadata.get('gpu_memory_probe') is True else frozenset())
            | (adapter.gpu_dma_offline_checks if metadata.get('gpu_dma_probe') is True else frozenset())
            | (adapter.gpu_clear_offline_checks if metadata.get('gpu_clear_probe') is True else frozenset())
            | (adapter.gpu_job_irq_offline_checks if metadata.get('gpu_job_irq_probe') is True else frozenset())
            | (adapter.gpu_fault_offline_checks if metadata.get('gpu_fault_probe') is True else frozenset())
            | (adapter.gpu_shader_offline_checks if metadata.get('gpu_shader_probe') is True else frozenset())
            | (adapter.gpu_sampled_offline_checks if metadata.get('gpu_sampled_probe') is True else frozenset())
            | (adapter.gpu_effects_offline_checks if metadata.get('gpu_effects_probe') is True else frozenset())
            | (adapter.gpu_vertex_offline_checks if metadata.get('gpu_vertex_probe') is True else frozenset())
            | (adapter.gpu_raster_offline_checks if metadata.get('gpu_raster_probe') is True else frozenset())
            | (adapter.gpu_materials_offline_checks if metadata.get('gpu_materials_probe') is True else frozenset())
            | (adapter.display_irq_offline_checks if metadata.get('display_irq_probe') is True else frozenset())
            | (adapter.display_path_offline_checks if metadata.get('display_path_probe') is True else frozenset())
            | (adapter.display_update_offline_checks if metadata.get('display_update_probe') is True else frozenset())
            | (adapter.gpu_scanout_offline_checks if metadata.get('gpu_scanout_probe') is True else frozenset())
            | (adapter.display_stream_offline_checks if metadata.get('display_stream_probe') is True else frozenset())
            | (adapter.charger_read_offline_checks if metadata.get('charger_read_probe') is True else frozenset())
            | (adapter.charge_trial_offline_checks if metadata.get('charge_trial_probe') is True else frozenset())
            | (adapter.power_read_offline_checks if metadata.get('power_read_probe') is True else frozenset())
            | (adapter.native_scene_offline_checks if metadata.get('native_scene_probe') is True else frozenset())
            | (adapter.recovery_trial_offline_checks if metadata.get('recovery_trial_probe') is True else frozenset())
            | (adapter.runtime_trial_offline_checks if metadata.get('runtime_trial_probe') is True else frozenset())
            | (adapter.usb_report_offline_checks if metadata.get('lab_usb_report') is True else frozenset()))


def arguments(parser):
    parser.add_argument('--device',required=True)
    parser.add_argument('--image',required=True,type=Path)
    parser.add_argument('--snapshot',required=True,type=Path)
    parser.add_argument('--bootloader-image',required=True,type=Path)
    parser.add_argument('--output',type=Path,help='new private check-result directory')
    parser.add_argument('--reuse',action='store_true',help='reuse only an exact successful image/input/tool/environment check receipt')


def cache_path(args):
    from . import lab_repository as repository
    key={'binding':bindings(args),'checks':sorted(checks_for(args,ADAPTERS[args.device]))}
    return ROOT/'state/devices'/identifier(args.device)/'check-cache'/(repository.identity(key)+'.json')


def reuse_checks(args):
    """No reduced checks: the existing exact-input verifier remains authoritative."""
    from . import lab_repository as repository
    path=cache_path(args)
    if not path.exists():return None
    repository.local(ROOT,path)
    require_checks(path,args)
    report=repository.object_at(ROOT,path,1024**2)
    report['reuse']={'source':str(path.relative_to(ROOT)),'physical_measurement_reused':False}
    return report


def cache_checks(args, report):
    from . import lab_repository as repository
    if not report.get('all_checks_passed') or not report.get('input_stability_verified'):return
    path=cache_path(args)
    # Revalidate the output against current inputs before publishing a cache key.
    if report.get('checked_binding')!=bindings(args):return
    with repository.locked(ROOT,path.parent/'.cache.lock'):
        if path.exists():require_checks(path,args);return
        if len(repository.bounded_entries(ROOT,path.parent,'*.json',128))>=128:
            # Cache pressure cannot invalidate a successful fresh verification.
            return
        repository.save(ROOT,path,report)


def run(args):
    identifier(args.device)
    stamp=datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    directory=args.output or ROOT/'state/device-lab'/stamp
    directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    adapter=ADAPTERS.get(args.device)
    if adapter is None:
        report={'schema':1,'kind':'ogen-native-image-check-batch','device':args.device,
                'all_checks_passed':False,'device_mutations':False,'installation_ready':False,
                'checks':[{'id':'board-check-adapter','passed':False,'status':'not-implemented'}]}
    else:
        try:
            before=bindings(args)
            expected=checks_for(args,adapter)
            if getattr(args,'reuse',False):
                reused=reuse_checks(args)
                if reused is not None:
                    write(directory/'checks.json',json.dumps(reused,indent=2)+'\n')
                    print('Vérifications exactes réutilisées : '+str(directory/'checks.json'))
                    return True
        except (ValueError,OSError) as error:
            report={'schema':1,'kind':'ogen-native-image-check-batch','device':args.device,
                    'all_checks_passed':False,'device_mutations':False,'installation_ready':False,
                    'checks':[{'id':'check-input-binding','passed':False,'status':'unavailable','reason':str(error)}]}
            write(directory/'checks.json',json.dumps(report,indent=2)+'\n')
            print('Vérifications : '+str(directory/'checks.json'))
            return False
        response=bounded([sys.executable,str(adapter.offline_entry),'--image',str(args.image.resolve()),
                          '--snapshot',str(args.snapshot.resolve()),'--bootloader-image',str(args.bootloader_image.resolve())],
                         maximum=1024**2,seconds=120)
        try:
            report=json.loads(response['data'])
            if (not isinstance(report,dict) or report.get('kind')!='ogen-native-image-check-batch'
                    or report.get('device')!=args.device or report.get('device_mutations') is not False
                    or report.get('installation_ready') is not False
                    or not isinstance(report.get('checks'),list) or not report['checks']
                    or any(not isinstance(check,dict) or not isinstance(check.get('id'),str) for check in report['checks'])
                    or (expected and (len(report['checks'])!=len(expected)
                        or {check.get('id') for check in report['checks']}!=expected))):
                raise ValueError('Invalid check-runner report')
            report['all_checks_passed']=(response['status']=='ok' and report.get('all_checks_passed') is True
                                         and all(check.get('passed') is True for check in report['checks']))
            report['checked_binding']=before
            report['input_stability_verified']=before==bindings(args)
            if not report['input_stability_verified']:report['all_checks_passed']=False
        except (ValueError,UnicodeError,OSError) as error:
            report={'schema':1,'kind':'ogen-native-image-check-batch','device':args.device,
                    'all_checks_passed':False,'device_mutations':False,'installation_ready':False,
                    'checks':[{'id':'host-check-runner','passed':False,
                               'status':'invalid-report' if response['status']=='ok' else response['status'],
                               'reason':str(error)[:1024]}]}
    write(directory/'checks.json',json.dumps(report,indent=2)+'\n')
    if getattr(args,'reuse',False) and report.get('all_checks_passed'):
        cache_checks(args,report)
    print('Vérifications : '+str(directory/'checks.json'))
    return report['all_checks_passed']


def main(argv=None):
    p=argparse.ArgumentParser(description='OGEN Device Lab — vérifications groupées hors matériel')
    arguments(p);args=p.parse_args(argv)
    try:return 0 if run(args) else 2
    except (ValueError,OSError,RuntimeError) as error:p.exit(2,str(error)+'\n')
