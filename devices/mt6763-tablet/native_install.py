"""T40 native enrollment and permanent boot, with a separate durable journal.

No userdata fastboot flash/erase and no recovery/firmware/GPT writer. Conversion
is performed by the explicit Rust enrollment image while the legacy OS is off.
After conversion, failures stay in/resume Fastboot instead of booting legacy data.
"""
import argparse
from datetime import datetime,timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import core_preview
import installation_check
import installation_image
import port
from device_support import lab_safety
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.fastboot import Fastboot,FastbootError,checked_reply,hexadecimal
from device_support.inspection import connect
from device_support.operation import exclusive_usb
from device_support.recovery_trial import Journal,enter_bootloader,require_battery,require_recovery_board,root_normal,reboot_original
from normal_boot_trial import original_boot,write_boot
from ram_trial import require_no_pending_restore,require_originals
from retained_trial import await_native_departure
from storage_fixture import save

KIND='ogen-native-installation'
BASE=port.ROOT/'state/devices/mt6763-tablet/installation'

class InstallJournal(Journal):
    def __init__(self,serial,plan):
        self.serial=serial
        self.path=port.ROOT/'state/devices/mt6763-tablet/installations'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')/'session.json'
        self.path.parent.mkdir(mode=0o700,parents=True,exist_ok=False)
        self.data={'schema':1,'device':'mt6763-tablet','kind':KIND,'events':[],
                   'unit_selector_sha256':hashlib.sha256(serial.encode()).hexdigest(),
                   'original_boot_sha256':core_preview.contract().stock_boot_sha256,
                   'data_conversion_may_have_started':False,'installation_complete':False,'plan':plan}
        self.event('prepared')
    @classmethod
    def open(cls,path,serial):
        path=Path(path).resolve();allowed=(port.ROOT/'state/devices/mt6763-tablet/installations').resolve()
        if not path.is_relative_to(allowed) or path.name!='session.json':raise ValueError('Board-local installation journal required')
        value=json.loads(read(path,512*1024))
        if (value.get('schema')!=1 or value.get('kind')!=KIND or value.get('device')!='mt6763-tablet'
                or value.get('unit_selector_sha256')!=hashlib.sha256(serial.encode()).hexdigest()
                or value.get('original_boot_sha256')!=core_preview.contract().stock_boot_sha256):
            raise ValueError('Installation journal belongs to another unit or boot baseline')
        journal=cls.__new__(cls);journal.path=path;journal.serial=serial;journal.data=value;return journal

def reservation(serial,journal):
    path=port.ROOT/'state/device-installations'/(hashlib.sha256(serial.encode()).hexdigest()+'.json')
    path.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
    save(path,{'schema':1,'device':'mt6763-tablet','exclusive_native_volume':True,'journal':str(journal.path)})

def require_reservation(serial,journal):
    path=port.ROOT/'state/device-installations'/(hashlib.sha256(serial.encode()).hexdigest()+'.json')
    value=json.loads(read(path,16384))
    if (value.get('schema')!=1 or value.get('device')!='mt6763-tablet'
            or value.get('exclusive_native_volume')is not True
            or Path(value.get('journal','')).resolve()!=journal.path):
        raise ValueError('This journal does not own the selected installation reservation')

def transport(serial):
    tool=shutil.which('fastboot')
    if not tool:raise RuntimeError('Fastboot unavailable')
    return Fastboot(tool,serial)

def require_geometry(t,profile):
    require_recovery_board(t,profile)
    # Host writes ONLY boot; its Fastboot geometry remains mandatory. Userdata
    # is never flashed here. Its authority comes from BOTH verified native GPTs,
    # exact partition GUID/range and the legacy preimage, not an LK getvar claim.
    observed={'userdata_authority':'native-dual-gpt-only','native_userdata_bytes':44523487*512,
              'fastboot_userdata_bytes':None,'claim_matches_native':False}
    try:
        size=hexadecimal(t.getvar('partition-size:userdata'))
        observed.update(fastboot_userdata_bytes=size,claim_matches_native=size==44523487*512)
    except (FastbootError,subprocess.TimeoutExpired):
        observed['fastboot_claim_unavailable']=True
    return observed

def validate_plan(p,serial):
    unit=hashlib.sha256(serial.encode()).hexdigest()
    if (p.get('schema')!=1 or p.get('kind')!='ogen-native-installation-plan'
            or p.get('device')!='mt6763-tablet' or p.get('unit_selector_sha256')!=unit):
        raise ValueError('Selected-unit installation plan required')
    metas=[]
    for name in ('enrollment','standalone'):
        entry=p[name];meta=installation_check.require(Path(entry['checks']),Path(entry['image']),Path(p['snapshot']),Path(p['bootloader']))
        if (meta['installation_mode']!=name or meta['sha256']!=entry['sha256']
                or meta.get('input_calibration_unit_sha256')!=unit):raise ValueError('Exact calibrated installation artifact required')
        metas.append(meta)
    if metas[0]['ownership']!=metas[1]['ownership'] or metas[0]['ownership_descriptor_sha256']!=metas[1]['ownership_descriptor_sha256']:
        raise ValueError('Enrollment and permanent images target different installations')
    original_boot(core_preview.contract(),p['snapshot'])
    return p

def read_plan(path,serial):
    return validate_plan(json.loads(read(path,65536)),serial)

@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def capture_legacy_head(serial,snapshot):
    """One private 512-byte read, never a mounted filesystem or flash writer."""
    profile=core_preview.contract();original_boot(profile,snapshot)
    adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial))
    require_originals(adb,profile)
    reply=subprocess.run(adb.prefix+['exec-out','dd if=/dev/block/by-name/userdata bs=512 count=1 2>/dev/null'],capture_output=True,timeout=15,check=True)
    if len(reply.stdout)!=512:raise ValueError('Exact legacy-sector capture failed')
    path=BASE/'legacy-head.bin'
    with path.open('xb')as stream:
        path.chmod(0o600);stream.write(reply.stdout);stream.flush()
        import os
        os.fsync(stream.fileno())
    return path

def prepare(serial,snapshot,bootloader,calibration):
    require_no_pending_restore();BASE.mkdir(mode=0o700,parents=True,exist_ok=True)
    if not (BASE/'legacy-head.bin').exists():capture_legacy_head(serial,snapshot)
    prefix=BASE/'owned-prefix.img';installation_image.validate_prefix(prefix)
    plan={'schema':1,'kind':'ogen-native-installation-plan','device':'mt6763-tablet',
          'unit_selector_sha256':hashlib.sha256(serial.encode()).hexdigest(),
          'snapshot':str(Path(snapshot).resolve()),'bootloader':str(Path(bootloader).resolve()),
          'requires_explicit_data_reset':True,'legacy_data_preservation_promised':False,
          'rollback':'Restore exact original boot while remaining in Fastboot, then perform legacy recovery factory reset; never boot legacy OS directly over OGEN userdata.'}
    stamp=datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    for enrollment,name in ((True,'enrollment'),(False,'standalone')):
        image=BASE/(name+'-'+stamp+'.img');checks=image.with_suffix('.checks.json')
        installation_image.prepare(snapshot,image,prefix,calibration,enrollment=enrollment)
        installation_check.run(image,Path(snapshot),Path(bootloader),checks)
        meta=json.loads(read(image.with_suffix('.json'),16384))
        plan[name]={'image':str(image),'checks':str(checks),'sha256':meta['sha256']}
    output=BASE/('plan-'+stamp+'.json');save(output,plan)
    read_plan(output,serial)
    print('INSTALLATION_ARTIFACTS_PREPARED — hardware safety admission still required: '+str(output),flush=True)
    return output

@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def enroll(serial,plan,seconds=900,*,allow_data_reset=False):
    if allow_data_reset is not True:raise ValueError('Explicit userdata reset authorization required for enrollment')
    if not 60<=seconds<=1800:raise ValueError('Bounded return timeout required')
    require_no_pending_restore()
    pointer=port.ROOT/'state/device-installations'/(hashlib.sha256(serial.encode()).hexdigest()+'.json')
    if pointer.exists():raise ValueError('An installation already owns this unit; resume its journal')
    p=read_plan(plan,serial);device=load('mt6763-tablet');profile=core_preview.contract()
    # Qualify the permanent candidate BEFORE enrollment can convert userdata.
    # Offline image checks and observing the welcome screen are insufficient.
    for mode,stage in (('standalone','permanent'),('enrollment','write-trial')):
        lab_safety.require(device.id,serial,stage,Path(p[mode]['image']),
                           rollback=Path(p['snapshot'])/'boot.img',root=port.ROOT)
    t=transport(serial);adb=root_normal(device,serial,connect(device,serial));require_originals(adb,profile);require_battery(adb)
    response=subprocess.run(adb.prefix+['exec-out','dd if=/dev/block/by-name/userdata bs=512 count=1 2>/dev/null'],capture_output=True,timeout=15,check=True)
    legacy=read(Path(p['enrollment']['image']).parent/'legacy-head.bin',512)
    if len(response.stdout)!=512 or response.stdout!=legacy:
        raise ValueError('Live legacy sector changed since image preparation; no boot or userdata write performed')
    j=InstallJournal(serial,p)
    try:
        enter_bootloader(adb,t)
        geometry=require_geometry(t,profile)
    except BaseException:
        if t.present():reboot_original(t,profile,j)
        j.event('preflight_rejected_before_conversion')
        raise
    j.event('boot_target_verified',geometry_observation=geometry)
    j.event('enrollment_boot_write_pending',boot_write_pending=True)
    reservation(serial,j)
    try:
        reply=write_boot(t,profile,Path(p['enrollment']['image']),p['enrollment']['sha256'])
        j.event('enrollment_boot_written',boot_write_pending=False,boot_reply=reply)
        # Persist conversion intent before normal boot, never infer success from
        # transfer ACK. This reservation blocks all ordinary diagnostic restores.
        j.event('enrollment_boot_requested',data_conversion_may_have_started=True)
        checked_reply(t.run(['reboot'],timeout=15))
        print('UNPLUG_USB_NOW — native volume enrollment; reconnect only when FASTBOOT appears',flush=True)
        await_native_departure(t,45)
        deadline=time.monotonic()+seconds
        while not t.present():
            if time.monotonic()>=deadline:raise RuntimeError('Enrollment has no Fastboot return; journal remains resumable, use physical Fastboot menu')
            time.sleep(2)
        geometry=require_geometry(t,profile)
        j.event('enrollment_fastboot_returned',automatic_fastboot_observed=True,awaiting_first_run_observation=True,
                returned_geometry_observation=geometry)
        print('ENROLLMENT_RETURNED '+str(j.path),flush=True)
        return j.path
    except BaseException:
        j.event('installation_needs_resume',do_not_boot_legacy=True)
        raise

@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def commit(serial,journal,*,observed_first_run=False):
    j=InstallJournal.open(journal,serial)
    if observed_first_run is not True or j.data.get('phase')!='enrollment_fastboot_returned':
        raise ValueError('Confirm the first-run UI after the automatic enrollment return before installing permanent boot')
    require_reservation(serial,j)
    p=validate_plan(j.data['plan'],serial)
    lab_safety.require('mt6763-tablet',serial,'permanent',Path(p['standalone']['image']),
                       rollback=Path(p['snapshot'])/'boot.img',root=port.ROOT)
    t=transport(serial);profile=core_preview.contract()
    if not t.present():raise RuntimeError('Reconnect the selected unit in Fastboot before commit')
    require_geometry(t,profile)
    j.event('permanent_boot_write_pending',boot_write_pending=True,first_run_ui_observed=True)
    reply=write_boot(t,profile,Path(p['standalone']['image']),p['standalone']['sha256'])
    j.event('permanent_boot_written',boot_write_pending=False,boot_reply=reply)
    j.event('permanent_boot_requested')
    checked_reply(t.run(['reboot'],timeout=15))
    print('UNPLUG_USB_NOW — permanent OGEN boot; no timed reset',flush=True)
    await_native_departure(t,0)
    j.event('awaiting_permanent_ui_observation',bootloader_acknowledged=True)
    return j.path

@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def resume_return(serial,journal):
    j=InstallJournal.open(journal,serial)
    require_reservation(serial,j)
    if j.data.get('phase')!='installation_needs_resume' or j.data.get('data_conversion_may_have_started')is not True:
        raise ValueError('No interrupted enrollment return to reconcile')
    validate_plan(j.data['plan'],serial)
    t=transport(serial)
    if not t.present():raise RuntimeError('Selected tablet must be reconnected in Fastboot')
    require_geometry(t,core_preview.contract())
    j.event('enrollment_fastboot_returned',automatic_fastboot_observed=False,resumed_return=True,
            awaiting_first_run_observation=True)
    return j.path

def confirm(serial,journal):
    j=InstallJournal.open(journal,serial)
    if j.data.get('phase') not in ('awaiting_permanent_ui_observation','awaiting_update_ui_observation'):raise ValueError('No permanent boot awaiting observation')
    require_reservation(serial,j)
    history=list(j.data.get('ogen_updates',[]))
    for entry in reversed(history):
        if entry.get('candidate',{}).get('sha256')==j.data.get('current_ogen_boot',{}).get('sha256'):
            entry['ui_observed']=True;break
    j.event('installation_observed',installation_complete=True,permanent_ui_observed=True,ogen_updates=history)
    return j.path

@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def rollback_boot(serial,journal):
    j=InstallJournal.open(journal,serial);t=transport(serial);profile=core_preview.contract()
    require_reservation(serial,j)
    if not t.present():raise RuntimeError('Rollback requires physical Fastboot; legacy boot will not be requested')
    require_geometry(t,profile);original=original_boot(profile,j.data['plan']['snapshot'])
    j.event('rollback_boot_write_pending',boot_write_pending=True)
    reply=write_boot(t,profile,original,profile.stock_boot_sha256)
    j.event('original_boot_written_remain_fastboot',boot_write_pending=False,boot_reply=reply,
            legacy_userdata_reinitialization_required=j.data['data_conversion_may_have_started'])
    return j.path

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('step',choices=('prepare','prepare-update','enroll','resume-return','commit','update','rollback-update','confirm','rollback-boot','status'))
    parser.add_argument('--serial',required=True);parser.add_argument('--plan',type=Path);parser.add_argument('--journal',type=Path)
    parser.add_argument('--snapshot',type=Path);parser.add_argument('--bootloader-image',type=Path);parser.add_argument('--calibration-profile',type=Path)
    parser.add_argument('--image',type=Path);parser.add_argument('--checks',type=Path)
    parser.add_argument('--output',type=Path);parser.add_argument('--graphics',choices=('cpu','native'))
    parser.add_argument('--observed-first-run',action='store_true');parser.add_argument('--observed-running',action='store_true')
    parser.add_argument('--allow-data-reset',action='store_true')
    args=parser.parse_args()
    try:
        if (args.output is not None or args.graphics is not None) and args.step!='prepare-update':
            raise ValueError('Update output and graphics selection are preparation-only inputs')
        if args.step=='prepare':
            if not all((args.snapshot,args.bootloader_image,args.calibration_profile)):raise ValueError('Snapshot, bootloader and measured calibration required')
            result=prepare(args.serial,args.snapshot,args.bootloader_image,args.calibration_profile)
        elif args.step=='enroll':
            if not args.plan:raise ValueError('Prepared exact installation plan required')
            result=enroll(args.serial,args.plan,allow_data_reset=args.allow_data_reset)
        else:
            if not args.journal:raise ValueError('Selected-unit installation journal required')
            if args.step=='prepare-update':
                if not args.calibration_profile:raise ValueError('Measured calibration required')
                from native_update import prepare as prepare_update
                result=prepare_update(args.serial,args.journal,args.calibration_profile,args.output,
                                      graphics=args.graphics or 'cpu')
            elif args.step=='commit':result=commit(args.serial,args.journal,observed_first_run=args.observed_first_run)
            elif args.step=='update':
                if not args.image or not args.checks:raise ValueError('Exact checked permanent image required')
                from native_update import update
                result=update(args.serial,args.journal,args.image,args.checks,observed_running=args.observed_running)
            elif args.step=='rollback-update':
                from native_update import restore_previous
                result=restore_previous(args.serial,args.journal)
            elif args.step=='confirm':
                if not args.observed_running:raise ValueError('Permanent UI observation required')
                result=confirm(args.serial,args.journal)
            elif args.step=='rollback-boot':result=rollback_boot(args.serial,args.journal)
            elif args.step=='resume-return':result=resume_return(args.serial,args.journal)
            else:result=json.dumps(InstallJournal.open(args.journal,args.serial).data,indent=2)
        print(result,flush=True);return 0
    except (ValueError,OSError,RuntimeError,subprocess.SubprocessError) as error:
        parser.exit(2,str(error).replace(args.serial,'[selected-device]')+'\n')

if __name__=='__main__':raise SystemExit(main())
