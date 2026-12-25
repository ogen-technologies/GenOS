"""Prepare and consume one encrypted-volume qualification, with exact rollback."""
from argparse import Namespace
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path
import core_preview
import port
import storage_fixture
import storage_volume_fixture as volume
import storage_reference
from device_support import lab,lab_checks,lab_results,lab_probe
from device_support.catalog import load
from device_support.discovery.bundle import read
from storage_write_trial import checker_args,pending


def find_ready(args):
    root=port.ROOT/'state/device-lab';unit=hashlib.sha256(args.serial.encode()).hexdigest()
    for folder in sorted(root.iterdir(),reverse=True)[:120]:
        if folder.is_symlink() or not folder.is_dir():continue
        path=folder/'storage-volume-ready.json'
        if path.is_symlink() or not path.is_file():continue
        value=json.loads(read(path,65536))
        if value.get('kind')!='ogen-storage-volume-preparation' or value.get('phase')!='prepared' or value.get('unit_selector_sha256')!=unit:continue
        if value.get('touch_profile_sha256')!=hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest():continue
        for key in ('image','fixture','checks','reference'):
            if not Path(value[key]).resolve().is_relative_to(folder.resolve()):raise ValueError('Factory artifact outside private session')
        image=Path(value['image']);_,_,meta=core_preview.validate(load('mt6763-tablet'),image)
        if meta.get('sha256')!=value.get('image_sha256') or meta.get('storage_volume_probe') is not True:raise ValueError('Prepared factory volume image changed')
        volume.validate_unit(json.loads(read(value['fixture'],65536)),unit)
        lab_checks.require_checks(Path(value['checks']),checker_args(args,image))
        return path,value
    return None


def prepare(args):
    lab.host_tools()
    if pending(args.serial):raise ValueError('An owned factory file is still retained; resume or clean that exact preparation first')
    root=port.ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    root.mkdir(mode=0o700,parents=True,exist_ok=False)
    print('PROBE_PREPARING '+str(root),flush=True)
    reference=storage_reference.capture(args.serial,root/'reference');fixture=None
    try:
        fixture=volume.prepare(args.serial,root/'fixture',root/'reference')
        image=core_preview.prepare(args.snapshot,root/'storage-volume.img',calibration_profile=args.calibration_profile,volume_fixture=fixture)
        checks=checker_args(args,image);checks.output=root/'checks'
        if not lab_checks.run(checks):raise ValueError('Complete factory volume acceptance did not pass')
        meta=json.loads(read(image.with_suffix('.json'),65536))
        ready={'schema':1,'kind':'ogen-storage-volume-preparation','phase':'prepared',
               'unit_selector_sha256':reference['unit_selector_sha256'],'image':str(image),'image_sha256':meta['sha256'],
               'fixture':str(fixture),'reference':str(root/'reference/reference.json'),'checks':str(root/'checks/checks.json'),
               'touch_profile_sha256':hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest()}
        path=root/'storage-volume-ready.json';storage_fixture.save(path,ready)
        print('VOLUME_PROBE_READY — real v7 encrypted store; guarded disposable extent only',flush=True)
        return path,ready
    except BaseException:
        if fixture is not None:
            try:volume.finish(args.serial,fixture,after_reset=False)
            except Exception:print('VOLUME_FIXTURE_RETAINED — cleanup manifest: '+str(fixture),flush=True)
        raise


def run(args,*,prepare_only=False):
    lab.host_tools();path,ready=find_ready(args) or prepare(args)
    if prepare_only:return path
    ready['phase']='running';storage_fixture.save(path,ready)
    try:
        from retained_trial import run as trial
        journal=trial(Path(ready['image']),args.snapshot,args.serial,core_preview=True,return_timeout=args.return_timeout,
            storage_reference=json.loads(read(ready['reference'],16384)),volume_fixture=Path(ready['fixture']))
        ready['journal']=str(journal);storage_fixture.save(path,ready)
        volume.finalize(args.serial,journal)
        native=lab_results.run(Namespace(device='mt6763-tablet',journal=journal,output=path.parent/'results'))
        passed=lab_probe.export_result(path.parent,native,'storage-volume')
        ready['phase']='complete' if passed else 'measurement-incomplete';storage_fixture.save(path,ready)
        return passed
    except BaseException:
        ready['phase']='needs-restoration-or-fixture-cleanup';storage_fixture.save(path,ready)
        print('VOLUME_FIXTURE_RETAINED — restore originals then finalize this preparation: '+str(path),flush=True)
        raise
