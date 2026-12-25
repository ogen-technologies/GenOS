"""Prepare once, then consume the exact accepted two-sector experiment.

Readiness can be checked before asking the observer to unplug. The ordinary
Device Lab action reuses that preparation after rehashing every checked input.
"""
from argparse import Namespace
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path

import core_preview
import port
import storage_fixture
import storage_reference
from device_support import lab,lab_checks,lab_results,lab_probe
from device_support.catalog import load
from device_support.discovery.bundle import read


def checker_args(args,image):
    return Namespace(device='mt6763-tablet',image=Path(image),snapshot=args.snapshot,
                     bootloader_image=args.bootloader_image,output=None)


def pending(serial):
    root=port.ROOT/'state/device-lab';unit=hashlib.sha256(serial.encode()).hexdigest();result=[]
    for folder in sorted(root.iterdir(),reverse=True)[:120]:
        if folder.is_symlink() or not folder.is_dir():continue
        path=folder/'fixture/manifest.json'
        if path.is_symlink() or not path.is_file():continue
        value=json.loads(read(path,65536))
        if value.get('kind') in (storage_fixture.KIND,'ogen-native-encrypted-volume-fixture') and value.get('unit_selector_sha256')==unit and value.get('cleanup_pending') is True:
            result.append(path)
    return result


def find_ready(args):
    root=port.ROOT/'state/device-lab';unit=hashlib.sha256(args.serial.encode()).hexdigest()
    for folder in sorted(root.iterdir(),reverse=True)[:120]:
        if folder.is_symlink() or not folder.is_dir():continue
        path=folder/'storage-write-ready.json'
        if path.is_symlink() or not path.is_file():continue
        value=json.loads(read(path,65536))
        if value.get('kind')!='ogen-storage-write-preparation' or value.get('phase')!='prepared' or value.get('unit_selector_sha256')!=unit:continue
        if value.get('touch_profile_sha256')!=hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest():continue
        for key in ('image','fixture','checks','reference'):
            candidate=Path(value[key]).resolve()
            if not candidate.is_relative_to(folder.resolve()):raise ValueError('Prepared write artifact outside its private session')
        image=Path(value['image']);_,_,meta=core_preview.validate(load('mt6763-tablet'),image)
        if meta.get('sha256')!=value.get('image_sha256') or meta.get('storage_write_probe') is not True:
            raise ValueError('Prepared write image no longer matches its accepted scope')
        storage_fixture.validate(json.loads(read(value['fixture'],65536)),args.serial)
        lab_checks.require_checks(Path(value['checks']),checker_args(args,image))
        return path,value
    return None


def prepare(args):
    lab.host_tools()
    if pending(args.serial):
        raise ValueError('A disposable file is still retained. Resume its prepared trial or clean its journal-bound inode before preparing another.')
    root=port.ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    root.mkdir(mode=0o700,parents=True,exist_ok=False)
    print('PROBE_PREPARING '+str(root),flush=True)
    reference=storage_reference.capture(args.serial,root/'reference')
    fixture=None
    try:
        fixture=storage_fixture.prepare(args.serial,root/'fixture',root/'reference')
        image=core_preview.prepare(args.snapshot,root/'storage-write.img',
                                   calibration_profile=args.calibration_profile,write_fixture=fixture)
        checks=checker_args(args,image);checks.output=root/'checks'
        if not lab_checks.run(checks):raise ValueError('The complete write-image acceptance batch did not pass')
        meta=json.loads(read(image.with_suffix('.json'),65536))
        ready={'schema':1,'kind':'ogen-storage-write-preparation','phase':'prepared',
               'unit_selector_sha256':reference['unit_selector_sha256'],'image':str(image),
               'image_sha256':meta['sha256'],'fixture':str(fixture),'reference':str(root/'reference/reference.json'),
               'checks':str(root/'checks/checks.json'),
               'touch_profile_sha256':hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest()}
        path=root/'storage-write-ready.json';storage_fixture.save(path,ready)
        print('WRITE_PROBE_READY — exact image checked; two file-data sectors, three writes maximum',flush=True)
        return path,ready
    except BaseException:
        if fixture is not None:
            try:storage_fixture.finish(args.serial,fixture,after_reset=False)
            except Exception:print('WRITE_FIXTURE_RETAINED — cleanup manifest: '+str(fixture),flush=True)
        raise


def run(args,*,prepare_only=False):
    lab.host_tools()
    item=find_ready(args) or prepare(args)
    path,ready=item
    if prepare_only:return path
    # consume before any boot request; a crashed runner cannot silently repeat it
    ready['phase']='running';storage_fixture.save(path,ready)
    image=Path(ready['image']);fixture=Path(ready['fixture']);journal=None
    try:
        from retained_trial import run as trial
        journal=trial(image,args.snapshot,args.serial,core_preview=True,return_timeout=args.return_timeout,
            storage_reference=json.loads(read(ready['reference'],16384)),write_fixture=fixture)
        ready['journal']=str(journal);storage_fixture.save(path,ready)
        storage_fixture.finalize(args.serial,journal)
        native=lab_results.run(Namespace(device='mt6763-tablet',journal=journal,output=path.parent/'results'))
        passed=lab_probe.export_result(path.parent,native,'storage-write')
        ready['phase']='complete' if passed else 'measurement-incomplete';storage_fixture.save(path,ready)
        return passed
    except BaseException:
        ready['phase']='needs-restoration-or-fixture-cleanup';storage_fixture.save(path,ready)
        print('WRITE_FIXTURE_RETAINED — complete rollback then finalize this prepared session: '+str(path),flush=True)
        raise
