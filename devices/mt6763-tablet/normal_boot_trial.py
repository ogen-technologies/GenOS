"""T40-only bounded boot-partition preview and exact original boot rollback.

No partition argument, userdata format or production deployment is exposed.
The recovery workflow stays separate and cannot consume these journals.
"""
from argparse import Namespace
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import core_preview
import port
from device_support import lab,lab_checks,lab_results,lab_probe
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.fastboot import Fastboot,FastbootError,checked_reply,hexadecimal
from device_support.inspection import connect
from device_support.operation import exclusive_usb
from device_support.recovery_trial import (Journal,MAX_JOURNAL_BYTES,enter_bootloader,remote_hash,
    require_battery,require_recovery_board,reboot_original,reversible_trial,root_normal,trace_records,wait_transport)
from device_support.probe_profile import require_trace_layout
from ram_trial import require_no_pending_restore,require_originals
from retained_trial import await_native_departure
from storage_fixture import save
from storage_write_trial import checker_args,pending

KIND='normal-boot-native-preview'


class BootJournal(Journal):
    @classmethod
    def open(cls,path,device,serial,*,require_pending=False):
        path=Path(path).resolve();allowed=(port.ROOT/'state/devices/mt6763-tablet/trials').resolve()
        if device!='mt6763-tablet' or not path.is_relative_to(allowed) or path.name!='session.json':raise ValueError('Board-local normal-boot journal required')
        value=json.loads(read(path,MAX_JOURNAL_BYTES));profile=core_preview.contract()
        if (value.get('schema')!=1 or value.get('device')!=device or value.get('kind')!=KIND
            or value.get('original_sha256')!=profile.stock_boot_sha256
            or value.get('artifact_kind')!=core_preview.KIND or value.get('boot_path')!='boot'
            or not re.fullmatch('[a-f0-9]{64}',value.get('image_sha256',''))
            or not re.fullmatch('[a-f0-9]{32}',value.get('diagnostic_session',''))
            or not re.fullmatch('[a-f0-9]{64}',value.get('unit_selector_sha256',''))
            or (serial and value['unit_selector_sha256']!=hashlib.sha256(serial.encode()).hexdigest())
            or (require_pending and value.get('restore_pending') is not True)):
            raise ValueError('Normal-boot journal identity or original differs')
        instance=cls.__new__(cls);instance.path=path;instance.data=value;instance.serial=serial;return instance


def original_boot(profile,snapshot):
    snapshot=Path(snapshot).resolve();manifest=json.loads(read(snapshot/'manifest.json',65536));entry=manifest.get('partitions',{}).get('boot',{});path=snapshot/'boot.img'
    if (manifest.get('schema')!=1 or manifest.get('device')!=profile.device or entry.get('file')!='boot.img'
        or entry.get('bytes')!=profile.boot_partition_bytes or entry.get('sha256')!=profile.stock_boot_sha256
        or path.is_symlink() or hashlib.sha256(read(path,profile.boot_partition_bytes)).hexdigest()!=profile.stock_boot_sha256):
        raise ValueError('Exact immutable original boot snapshot required')
    return path


def write_boot(transport,profile,image,checksum):
    """The only native trial writer for boot. It accepts no partition selector."""
    data=read(image,profile.boot_partition_bytes)
    if not 2048<=len(data)<=profile.boot_partition_bytes or len(data)>hexadecimal(transport.getvar('max-download-size')) or hashlib.sha256(data).hexdigest()!=checksum:
        raise ValueError('Exact bounded boot artifact required before transfer')
    with tempfile.TemporaryDirectory(prefix='ogen-boot-') as folder:
        staged=Path(folder)/'boot.img';staged.write_bytes(data);staged.chmod(0o400)
        reply=checked_reply(transport.run(['flash','boot',str(staged)],timeout=60))
    if not re.search(r"Writing\s+'boot'\s+OKAY",reply):raise FastbootError('No explicit boot write acknowledgement')
    return reply


def restore(device,profile,original,serial,transport,journal,seconds=900):
    journal.event('restoring_boot',restore_pending=True)
    arrived=wait_transport(device,serial,seconds=seconds,bootloader=transport)
    if arrived is not None:
        adb=root_normal(device,serial,arrived)
        if remote_hash(adb,'recovery')!=profile.stock_recovery_sha256:raise RuntimeError('Recovery changed outside the boot-only preview')
        if remote_hash(adb,'boot')==profile.stock_boot_sha256:
            journal.event('restored_and_verified',restore_pending=False,boot_sha256=profile.stock_boot_sha256,recovery_sha256=profile.stock_recovery_sha256,write_required=False);return
        enter_bootloader(adb,transport)
    require_recovery_board(transport,profile)
    reply=write_boot(transport,profile,original,profile.stock_boot_sha256)
    journal.event('original_boot_written',restore_reply=reply)
    reboot_original(transport,profile,journal)
    adb=root_normal(device,serial,wait_transport(device,serial,seconds=seconds))
    if remote_hash(adb,'boot')!=profile.stock_boot_sha256 or remote_hash(adb,'recovery')!=profile.stock_recovery_sha256:
        raise RuntimeError('Full boot/recovery readback failed after boot restoration')
    journal.event('restored_and_verified',restore_pending=False,boot_sha256=profile.stock_boot_sha256,recovery_sha256=profile.stock_recovery_sha256)


def capture(serial,journal):
    if journal.data.get('restore_pending') is not False or journal.data.get('phase')!='restored_and_verified':raise ValueError('Restore originals before collecting normal-boot evidence')
    device=load('mt6763-tablet');adb=root_normal(device,serial,connect(device,serial))
    records=trace_records(adb)
    journal.event('restored_and_verified',trace_records_after=records,
                  console_observation=core_preview.summarize(journal.data.get('trace_records_before',[]),records,journal.data['diagnostic_session']))


@exclusive_usb(root=lambda:port.ROOT)
def trial(serial,snapshot,image,checks,bootloader_image,return_timeout=900):
    if not 60<=return_timeout<=1800:raise ValueError('Bounded normal-boot return timeout required')
    require_no_pending_restore();port.require_isolated_profile();device=load('mt6763-tablet')
    profile,image,meta=core_preview.validate(device,image)
    if meta.get('normal_boot_probe') is not True or meta.get('boot_path')!='boot' or meta.get('return_to_fastboot') is not True:raise ValueError('Explicit normal-boot preview required')
    args=Namespace(device='mt6763-tablet',image=image,snapshot=snapshot,bootloader_image=bootloader_image)
    lab_checks.require_checks(checks,args);core_preview.require_handoff_check(meta,snapshot)
    if meta.get('input_calibration_unit_sha256')!=hashlib.sha256(serial.encode()).hexdigest():raise ValueError('Selected tablet differs from the calibrated normal-boot image')
    original=original_boot(profile,snapshot)
    from device_support.lab_safety import require
    require(device.id,serial,'write-trial',image,rollback=original,root=port.ROOT)
    adb=root_normal(device,serial,connect(device,serial));require_originals(adb,profile);require_trace_layout(adb,profile);require_battery(adb)
    before=trace_records(adb)
    if core_preview.summarize([],before,meta['diagnostic_session'])['diagnostic_session_matched']:raise ValueError('Normal-boot session already consumed')
    tool=shutil.which('fastboot')
    if not tool:raise RuntimeError('Fastboot unavailable')
    transport=Fastboot(tool,serial);journal=BootJournal('mt6763-tablet',KIND,serial)
    journal.event('preflight_verified',unit_selector_sha256=hashlib.sha256(serial.encode()).hexdigest(),
                  image_sha256=meta['sha256'],original_sha256=profile.stock_boot_sha256,snapshot=str(Path(snapshot).resolve()),
                  diagnostic_session=meta['diagnostic_session'],artifact_kind=meta['kind'],boot_path='boot',trace_records_before=before)
    try:enter_bootloader(adb,transport);require_recovery_board(transport,profile)
    except BaseException:
        if transport.present():reboot_original(transport,profile,journal)
        raise
    def observe():
        reply=checked_reply(transport.run(['reboot'],timeout=8))
        print('UNPLUG_USB_NOW — normal boot preview; reconnect when FASTBOOT appears',flush=True)
        journal.event('normal_boot_requested',reboot_reply=reply,operator_action='unplug-fastboot')
        await_native_departure(transport,45)
        arrived=wait_transport(device,serial,seconds=return_timeout,bootloader=transport)
        if arrived is None:
            require_recovery_board(transport,profile);journal.event('fastboot_return_observed',native_fastboot_return_observed=True)
        else:
            current=root_normal(device,serial,arrived);records=trace_records(current)
            journal.event('normal_boot_returned_to_stock',trace_records_after=records,native_fastboot_return_observed=False)
    reversible_trial(journal,lambda:write_boot(transport,profile,image,meta['sha256']),observe,
                     lambda:restore(device,profile,original,serial,transport,journal,return_timeout))
    capture(serial,journal)
    return journal.path


@exclusive_usb(root=lambda:port.ROOT)
def resume_restore(serial,snapshot,journal_path,seconds=900):
    if not 60<=seconds<=1800:raise ValueError('Bounded boot restoration wait required')
    lab.host_tools();journal=BootJournal.open(journal_path,'mt6763-tablet',serial);profile=core_preview.contract();original=original_boot(profile,snapshot)
    for path in (port.ROOT/'state/devices/mt6763-tablet/trials').glob('*/session.json'):
        if path.resolve()!=journal.path and json.loads(read(path,MAX_JOURNAL_BYTES)).get('restore_pending') is True:
            raise ValueError('Another pending board restoration must be resolved first')
    tool=shutil.which('fastboot')
    if not tool:raise RuntimeError('Fastboot unavailable')
    restore(load('mt6763-tablet'),profile,original,serial,Fastboot(tool,serial),journal,seconds)
    capture(serial,journal)
    return journal.path


def analyze(path):
    journal=BootJournal.open(path,'mt6763-tablet','');s=journal.data;profile=core_preview.contract()
    o=core_preview.summarize(s.get('trace_records_before',[]),s.get('trace_records_after',[]),s['diagnostic_session'])
    o['fastboot_return_observed']=s.get('native_fastboot_return_observed') is True
    restored=(s.get('phase')=='restored_and_verified' and s.get('restore_pending') is False
              and s.get('boot_sha256')==profile.stock_boot_sha256 and s.get('recovery_sha256')==profile.stock_recovery_sha256)
    o['normal_boot_path']=True
    return {'schema':1,'kind':'ogen-native-session-results','device':'mt6763-tablet','device_mutations':False,
            'hardware_authenticated':False,'installation_ready':False,'diagnostic_sha256':s['image_sha256'],
            'unit_selector_sha256':s['unit_selector_sha256'],'diagnostic_image_readback_verified':False,
            'trace_capture_source':'after-exact-boot-restoration','fresh_native_session':o['diagnostic_session_matched'],
            'restoration_verified':restored,'observation':o,'peripherals':o['peripheral_observations'],'findings':o['device_lab_findings']}


def find_ready(args):
    root=port.ROOT/'state/device-lab';unit=hashlib.sha256(args.serial.encode()).hexdigest()
    for folder in sorted(root.iterdir(),reverse=True)[:120]:
        if folder.is_symlink() or not folder.is_dir():continue
        path=folder/'normal-boot-ready.json'
        if path.is_symlink() or not path.is_file():continue
        ready=json.loads(read(path,65536))
        if ready.get('kind')!='ogen-normal-boot-preparation' or ready.get('phase')!='prepared' or ready.get('unit_selector_sha256')!=unit:continue
        for key in ('image','checks'):
            if not Path(ready[key]).resolve().is_relative_to(folder.resolve()):raise ValueError('Normal-boot artifact outside preparation')
        image=Path(ready['image']);_,_,meta=core_preview.validate(load('mt6763-tablet'),image)
        if meta.get('normal_boot_probe') is not True or ready.get('image_sha256')!=meta['sha256']:raise ValueError('Prepared normal-boot image changed')
        if ready.get('touch_profile_sha256')!=hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest():continue
        lab_checks.require_checks(Path(ready['checks']),checker_args(args,image));return path,ready
    return None


def prepare(args):
    require_no_pending_restore();lab.host_tools()
    if not args.calibration_profile or pending(args.serial):raise ValueError('Measured input profile and no retained file fixture required')
    root=port.ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ');root.mkdir(mode=0o700,parents=True,exist_ok=False)
    print('PROBE_PREPARING '+str(root),flush=True)
    image=core_preview.prepare(args.snapshot,root/'normal-boot.img',calibration_profile=args.calibration_profile,return_to_fastboot=True,normal_boot=True)
    checks=checker_args(args,image);checks.output=root/'checks'
    if not lab_checks.run(checks):raise ValueError('Normal boot offline acceptance failed')
    _,_,meta=core_preview.validate(load('mt6763-tablet'),image)
    ready={'schema':1,'kind':'ogen-normal-boot-preparation','phase':'prepared','image':str(image),'image_sha256':meta['sha256'],
           'checks':str(root/'checks/checks.json'),'unit_selector_sha256':hashlib.sha256(args.serial.encode()).hexdigest(),
           'touch_profile_sha256':hashlib.sha256(read(args.calibration_profile,128*1024)).hexdigest()}
    path=root/'normal-boot-ready.json';save(path,ready);print('NORMAL_BOOT_READY — boot-only trial with mandatory exact rollback; userdata excluded',flush=True);return path,ready


def run(args,*,prepare_only=False):
    lab.host_tools();path,ready=find_ready(args) or prepare(args)
    if prepare_only:return path
    ready['phase']='running';save(path,ready)
    try:
        journal=trial(args.serial,args.snapshot,Path(ready['image']),Path(ready['checks']),args.bootloader_image,args.return_timeout)
        ready['journal']=str(journal);save(path,ready)
        native=lab_results.run(Namespace(device='mt6763-tablet',journal=journal,output=path.parent/'results'))
        passed=lab_probe.export_result(path.parent,native,'normal-boot');ready['phase']='complete' if passed else 'measurement-incomplete';save(path,ready);return passed
    except BaseException:
        ready['phase']='needs-restoration-or-capture';save(path,ready);raise


if __name__=='__main__':
    import argparse
    p=argparse.ArgumentParser(description='Restore only the original boot for a journal-bound T40 normal-boot trial')
    p.add_argument('--serial',required=True);p.add_argument('--snapshot',type=Path,required=True);p.add_argument('--journal',type=Path,required=True)
    from device_support.lab_trial import return_timeout
    p.add_argument('--wait-seconds',type=return_timeout,default=900);a=p.parse_args()
    try:print(resume_restore(a.serial,a.snapshot,a.journal,a.wait_seconds))
    except (ValueError,OSError,RuntimeError) as e:p.exit(2,str(e).replace(a.serial,'[selected-device]')+'\n')
