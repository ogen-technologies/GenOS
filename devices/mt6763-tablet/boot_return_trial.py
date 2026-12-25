"""One exact 45-second OGEN-to-Fastboot return qualification, no file fixture."""
from argparse import Namespace
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path
import core_preview
import port
from device_support import lab,lab_checks,lab_results,lab_probe
from device_support.catalog import load
from device_support.discovery.bundle import read
from storage_write_trial import checker_args,pending
from storage_fixture import save


def find_ready(args):
    root=port.ROOT/'state/device-lab';unit=hashlib.sha256(args.serial.encode()).hexdigest()
    for folder in sorted(root.iterdir(),reverse=True)[:120]:
        if folder.is_symlink() or not folder.is_dir():continue
        path=folder/'boot-return-ready.json'
        if path.is_symlink() or not path.is_file():continue
        value=json.loads(read(path,65536))
        if value.get('kind')!='ogen-boot-return-preparation' or value.get('phase')!='prepared' or value.get('unit_selector_sha256')!=unit:continue
        if value.get('touch_profile_sha256')!=hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest():continue
        for key in ('image','checks'):
            if not Path(value[key]).resolve().is_relative_to(folder.resolve()):raise ValueError('Return artifact outside private preparation')
        image=Path(value['image']);_,_,meta=core_preview.validate(load('mt6763-tablet'),image)
        if meta.get('sha256')!=value.get('image_sha256') or meta.get('return_to_fastboot') is not True:raise ValueError('Prepared native return image changed')
        lab_checks.require_checks(Path(value['checks']),checker_args(args,image))
        return path,value
    return None


def prepare(args):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore();lab.host_tools()
    if not args.calibration_profile:raise ValueError('Measured selected-unit touch profile required for an automatic return trial')
    if pending(args.serial):raise ValueError('Finalize the existing factory file before another native trial')
    root=port.ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ');root.mkdir(mode=0o700,parents=True,exist_ok=False)
    print('PROBE_PREPARING '+str(root),flush=True)
    image=core_preview.prepare(args.snapshot,root/'boot-return.img',calibration_profile=args.calibration_profile,return_to_fastboot=True)
    checks=checker_args(args,image);checks.output=root/'checks'
    if not lab_checks.run(checks):raise ValueError('Native return offline acceptance did not pass')
    _,_,meta=core_preview.validate(load('mt6763-tablet'),image)
    ready={'schema':1,'kind':'ogen-boot-return-preparation','phase':'prepared','image':str(image),'image_sha256':meta['sha256'],
           'checks':str(root/'checks/checks.json'),'unit_selector_sha256':hashlib.sha256(args.serial.encode()).hexdigest(),
           'touch_profile_sha256':hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest()}
    path=root/'boot-return-ready.json';save(path,ready)
    print('BOOT_RETURN_READY — keep USB until signal; reconnect when FASTBOOT appears',flush=True)
    return path,ready


def run(args,*,prepare_only=False):
    lab.host_tools();path,ready=find_ready(args) or prepare(args)
    if prepare_only:return path
    ready['phase']='running';save(path,ready)
    try:
        from retained_trial import run as trial
        journal=trial(Path(ready['image']),args.snapshot,args.serial,core_preview=True,return_timeout=args.return_timeout)
        ready['journal']=str(journal);save(path,ready)
        native=lab_results.run(Namespace(device='mt6763-tablet',journal=journal,output=path.parent/'results'))
        passed=lab_probe.export_result(path.parent,native,'boot-return')
        ready['phase']='complete' if passed else 'measurement-incomplete';save(path,ready)
        return passed
    except BaseException:
        ready['phase']='needs-restoration';save(path,ready);raise
