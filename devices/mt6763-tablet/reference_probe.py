"""Measure inside the retained stock Recovery without replacing OGEN/recovery.

Only the repository-built Rust collector can be sent. The standard Recovery
may update its own logs/boot-control state; the collector cannot write storage,
mount filesystems, exec another program or reboot. Results remain unqualified
until their actual public observations are received and interpreted.
"""
import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import secrets
import re
import shutil
import subprocess
import sys
from datetime import datetime, timezone

import port
sys.path.insert(0,str(port.ROOT/'scripts'))
import maintenance
import qualification
import reference_check
import reference_package
import reference_scatter
import charger_access_check
from device_support.discovery.bundle import read
from device_support.discovery.transports import bounded
from device_support.operation import exclusive_usb
from device_support import lab_usb
from storage_fixture import save

BOARD=Path(__file__).resolve().parent
MANIFEST=BOARD/'reference-probe/Cargo.toml'
CACHE=port.ROOT/'target/device-probe/reference-contracts'
TARGET='aarch64-unknown-none-softfloat'
KIND='ogen-t40-reference-observation-plan'
PROFILES=('baseline','charger-readback','charger-log','retained-ogen')


def selected_reference(serial,journal,profile):
    """A failure-log read never completes or replaces the pending restoration."""
    if profile!='retained-ogen':
        j,rollback=maintenance.reservation(serial,journal)
        return j,rollback,rollback,{}
    import owned_probe
    j,rollback=owned_probe.current(serial,journal,preparation=True)
    probe=j.data.get('owned_probe',{})
    if (j.data.get('phase')!='awaiting_owned_probe_return'
            or j.data.get('boot_write_pending')is not False
            or probe.get('probe')!='system-soak'
            or probe.get('bootloader_launch_acknowledged')is not True
            or not re.fullmatch('[0-9a-f]{32}',probe.get('attempt_id',''))
            or not re.fullmatch('[0-9a-f]{32}',probe.get('diagnostic_session',''))):
        raise ValueError('Retained log requires the exact launched, pending complete-system trial')
    image=qualification.local_path(port.ROOT,probe['image'])
    boot=read(image,32*1024**2)
    if hashlib.sha256(boot).hexdigest()!=probe['sha256']:
        raise ValueError('Pending trial image changed')
    return j,rollback,{'image':str(image),'sha256':probe['sha256']}, {
        'retained_session':probe['diagnostic_session'],'retained_attempt':probe['attempt_id'],
        'retained_image_sha256':probe['sha256']}


def sources():
    paths=[BOARD/name for name in ('reference_probe.py','reference_package.py','reference_check.py','reference_scatter.py','charger_access_check.py')]
    paths.extend(p for p in (BOARD/'reference-probe').rglob('*')
                 if p.is_file() and p.suffix in ('.rs','.toml','.lock','.ld'))
    digest=hashlib.sha256()
    for path in sorted(paths):
        digest.update(str(path.relative_to(port.ROOT)).encode()+b'\0'+qualification.digest(path,1024**2).encode()+b'\0')
    return digest.hexdigest()


def checks(binary, boot, session, profile='baseline',retained=None):
    if profile not in PROFILES:raise ValueError('Unknown reference profile')
    if profile=='retained-ogen':
        return {name:reference_check.execute(binary,boot,session=session,
                    retained_session=retained['retained_session'],**options)
                for name,options in (('selected-trace',{}),('missing-trace',{'retained_missing':True}),
                    ('foreign-trace',{'retained_foreign':True}),('split-records',{'retained_split':True}),
                    ('sandbox-refusal',{'deny_filter':True}))}
    results={}
    for name,options in (('readback-and-power',{}),('sandbox-refusal',{'deny_filter':True}),
                         ('foreign-partition',{'wrong_partition':True}),('missing-sensors',{'missing_power':True})):
        results[name]=reference_check.execute(binary,boot,session=session,charger=profile=='charger-readback',charger_log=profile=='charger-log',**options)
    if profile=='charger-readback':
        for name, options in (('missing-charger',{'missing_charger':True}),
                              ('foreign-filesystem',{'foreign_fs':True}),
                              ('final-sandbox-refusal',{'deny_second_filter':True}),
                              ('charger-io-error',{'charger_io_error':True})):
            results[name]=reference_check.execute(binary,boot,session=session,charger=True,**options)
    if profile=='charger-log':
        for name,options in (('log-denied',{'log_error':-13}),('log-missing',{'log_missing':True}),
                             ('log-stale',{'log_stale':True}),('log-truncated',{'log_truncated':True}),
                             ('log-periodic-renewal',{'log_periodic':True}),
                             ('log-inflight-renewal',{'log_periodic':True,'log_inflight':True}),
                             ('log-delayed-first-publication',{'log_initial_partial':True}),
                             ('log-wait-interrupted',{'log_stale':True,'log_wait_error':True})):
            results[name]=reference_check.execute(binary,boot,session=session,charger_log=True,**options)
    return results


def partition_preflight(snapshot):
    recovery=reference_package.reference_file(snapshot,b'sbin/recovery',reference_scatter.RECOVERY_EXECUTABLE_SHA)
    return reference_scatter.check(recovery)


def prepare(serial,journal,output,profile='baseline'):
    if profile not in PROFILES:raise ValueError('Unknown reference profile')
    j,rollback,selected,retained=selected_reference(serial,journal,profile)
    root=port.ROOT
    directory=Path(output).absolute()
    qualification.local_path(root,str(directory),root/'state/devices/mt6763-tablet/reference-probes')
    directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    key=reference_package.reference_key(Path(j.data['plan']['snapshot']))
    session=secrets.token_hex(16);before=sources()
    boot=read(Path(selected['image']),32*1024**2)
    if hashlib.sha256(boot).hexdigest()!=selected['sha256']:raise ValueError('Selected BOOT changed')
    env=port.environment()
    env.update(OGEN_REFERENCE_SESSION=session,OGEN_REFERENCE_BOOT_BYTES=str(len(boot)),
               OGEN_REFERENCE_BOOT_SHA256=selected['sha256'],
               OGEN_RETAINED_SESSION=retained.get('retained_session',''))
    args=['--offline','--locked','--manifest-path',str(MANIFEST),'--target-dir',str(CACHE)]
    features='native,'+profile if profile!='baseline' else 'native'
    for command in (['cargo','fmt','--manifest-path',str(MANIFEST),'--','--check'],
                    ['cargo','test',*args],['cargo','clippy',*args,'--all-targets','--','-D','warnings'],
                    ['cargo','clippy',*args,'--release','--target',TARGET,'--features',features,'--','-D','warnings'],
                    ['cargo','build',*args,'--release','--target',TARGET,'--features',features]):
        subprocess.run(command,cwd=root,env=env,check=True,timeout=120)
    binary=read(CACHE/TARGET/'release/ogen-reference-probe',1024**2)
    result=checks(binary,boot,session,profile,retained) if retained else checks(binary,boot,session,profile)
    result['reference-partition-preflight']=partition_preflight(Path(j.data['plan']['snapshot']))
    if profile=='charger-readback':
        result['exact-charger-read-selector']=charger_access_check.run(Path(j.data['plan']['snapshot']))
    if profile=='charger-log':
        result['exact-charger-log']=charger_access_check.log_contract(Path(j.data['plan']['snapshot']))
    if before!=sources():raise ValueError('Collector sources changed during compilation')
    manifest={'schema':1,'kind':KIND,'session':session,'device':'mt6763-tablet',
              'unit_sha256':j.data['unit_selector_sha256'],'source_sha256':before,
              'boot_sha256':selected['sha256'],'boot_bytes':len(boot),
              'collector_sha256':hashlib.sha256(binary).hexdigest(),
              'reference_recovery_sha256':reference_package.RECOVERY_SHA,
              'partition_comparison_sha256':hashlib.sha256(reference_scatter.content()).hexdigest(),
              'process_deadline_seconds':75 if profile=='charger-log' else 45,'collector_storage_write_allowed':False,
              'automatic_reboot_allowed':False,'native_ogen_driver':False}
    if profile=='charger-readback':manifest.update(profile=profile,charger_report_schema=2)
    if profile=='charger-log':manifest.update(profile=profile,charger_log_schema=3)
    if retained:manifest.update(profile=profile,**retained)
    package=reference_package.build(binary,manifest,key)
    path=directory/'reference-observation.zip';path.write_bytes(package);path.chmod(0o600)
    save(directory/'verification.json',{'schema':1,'kind':'ogen-reference-collector-offline-check',
        'source_sha256':before,'collector_sha256':manifest['collector_sha256'],
        'results':result,'native_hardware_tested':False})
    plan={**manifest,'journal':str(j.path),'rollback':rollback,'package':str(path),
          'package_sha256':hashlib.sha256(package).hexdigest()}
    save(directory/'plan.json',plan)
    return directory/'plan.json'


def validate(serial,journal,path):
    path=Path(path).absolute()
    qualification.local_path(port.ROOT,str(path),port.ROOT/'state/devices/mt6763-tablet/reference-probes')
    plan=json.loads(read(path,65536))
    profile=plan.get('profile','baseline') if isinstance(plan,dict) else ''
    if profile not in PROFILES:raise ValueError('Unknown reference profile')
    j,rollback,selected,retained=selected_reference(serial,journal,profile)
    if (not isinstance(plan,dict) or type(plan.get('schema')) is not int or plan.get('schema')!=1
            or plan.get('kind')!=KIND or plan.get('device')!='mt6763-tablet'
            or not isinstance(plan.get('session'),str) or not re.fullmatch('[0-9a-f]{32}',plan['session'])
            or plan.get('unit_sha256')!=j.data['unit_selector_sha256'] or plan.get('journal')!=str(j.path)
            or plan.get('rollback')!=rollback or plan.get('source_sha256')!=sources()
            or plan.get('collector_storage_write_allowed')is not False
            or plan.get('automatic_reboot_allowed')is not False or plan.get('native_ogen_driver')is not False
            or type(plan.get('process_deadline_seconds')) is not int
            or plan.get('process_deadline_seconds')!=(75 if plan.get('profile')=='charger-log' else 45)
            or type(plan.get('boot_bytes')) is not int
            or plan.get('reference_recovery_sha256')!=reference_package.RECOVERY_SHA):
        raise ValueError('Exact current reference-observation plan required')
    retained_fields=('retained_session','retained_attempt','retained_image_sha256')
    if any(plan.get(key)!=retained.get(key) or (key in plan)!=(key in retained) for key in retained_fields):
        raise ValueError('Retained trace selection changed')
    if (profile=='charger-readback' and (type(plan.get('charger_report_schema')) is not int
                                       or plan['charger_report_schema']!=2)
            or profile!='charger-readback' and 'charger_report_schema' in plan
            or profile=='charger-log' and (type(plan.get('charger_log_schema')) is not int
                                          or plan['charger_log_schema']not in (2,3))
            or profile!='charger-log' and 'charger_log_schema' in plan):
        raise ValueError('Exact charger report schema required')
    package=qualification.local_path(port.ROOT,plan['package'])
    if package!=path.parent/'reference-observation.zip':raise ValueError('Package must belong to this session directory')
    data=read(package,1024**2)
    if hashlib.sha256(data).hexdigest()!=plan['package_sha256']:raise ValueError('Package changed')
    key=reference_package.reference_key(Path(j.data['plan']['snapshot']))
    binary,manifest=reference_package.verify(data,key)
    expected={k:v for k,v in plan.items() if k not in ('journal','rollback','package','package_sha256')}
    if manifest!=expected or hashlib.sha256(binary).hexdigest()!=plan['collector_sha256']:
        raise ValueError('Collector or public manifest changed')
    boot=read(Path(selected['image']),32*1024**2)
    if len(boot)!=plan['boot_bytes'] or hashlib.sha256(boot).hexdigest()!=plan['boot_sha256']:
        raise ValueError('Exact BOOT readback range changed')
    if retained:checks(binary,boot,plan['session'],profile,retained)
    else:checks(binary,boot,plan['session'],profile)
    partition_preflight(Path(j.data['plan']['snapshot']))
    if profile=='charger-readback':
        charger_access_check.run(Path(j.data['plan']['snapshot']))
    if profile=='charger-log':
        charger_access_check.log_contract(Path(j.data['plan']['snapshot']))
    return j,plan,data


@contextmanager
def sealed_source(data):
    """Give ADB immutable verified bytes, not a pathname that can change later."""
    fd=os.memfd_create('ogen-reference-observation',os.MFD_CLOEXEC|os.MFD_ALLOW_SEALING)
    try:
        view=memoryview(data)
        while view:
            written=os.write(fd,view)
            if written<=0:raise OSError('Incomplete reference package snapshot')
            view=view[written:]
        fcntl.fcntl(fd,fcntl.F_ADD_SEALS,
                    fcntl.F_SEAL_WRITE|fcntl.F_SEAL_GROW|fcntl.F_SEAL_SHRINK|fcntl.F_SEAL_SEAL)
        os.lseek(fd,0,os.SEEK_SET)
        yield Path(f'/proc/{os.getpid()}/fd/{fd}')
    finally:
        os.close(fd)


@exclusive_usb(root=lambda:port.ROOT,purpose='installation')
def run(serial,journal,plan):
    j,p,data=validate(serial,journal,plan)
    entry='retained-failure-log'
    if p.get('profile')!='retained-ogen':
        pending=port.ROOT/'state/devices/mt6763-tablet/maintenance'/j.data['unit_selector_sha256']/'pending.json'
        if not pending.exists() and not pending.is_symlink():
            # A user may already have entered the preserved Recovery. Recheck
            # the acknowledged BOOT/USB-policy restoration; do not demand an
            # extra Fastboot/reboot cycle just to read it. This grants neither
            # a firmware write nor a charging/installation qualification.
            maintenance.reservation(serial,journal)
            entry=('manual-after-observed-installation' if j.data.get('phase')=='installation_observed'
                   else 'manual-after-acknowledged-restoration')
        else:
            context=json.loads(read(pending,65536))
            if (not isinstance(context,dict) or context.get('kind')!='ogen-reference-maintenance' or context.get('schema')!=1
                or context.get('unit_selector_sha256')!=j.data['unit_selector_sha256']
                or context.get('installation_journal')!=str(j.path)
                or context.get('command')!=list(maintenance.COMMAND)
                or context.get('state')!='awaiting-reference-observation'
                or context.get('original_recovery_sha256')!=reference_package.RECOVERY_SHA):
                raise ValueError('Selected preserved Recovery request required')
            entry='acknowledged-recovery-request'
    result_path=Path(plan).absolute().parent/'execution.json'
    if result_path.exists():raise ValueError('Reference observation already requested; never retry automatically')
    adb=shutil.which('adb')
    if not adb:raise RuntimeError('ADB tool unavailable')
    port_name=lab_usb.selected_port(serial)
    response=bounded([adb,'-s',serial,'get-state'],maximum=4096,seconds=10)
    if response['status']!='ok' or response['data'].strip()!=b'sideload':
        raise RuntimeError('Select Apply update from ADB in the unchanged reference Recovery first')
    if lab_usb.selected_port(serial)!=port_name:raise RuntimeError('Selected Recovery USB port changed')
    result={'schema':1,'kind':'ogen-reference-observation-execution','session':p['session'],
            'unit_sha256':j.data['unit_selector_sha256'],'package_sha256':p['package_sha256'],
            'recorded_at':datetime.now(timezone.utc).isoformat(),'state':'request-pending',
            'recovery_entry':entry,
            'physical_usb_port':port_name,'firmware_partition_replacement_requested':False,
            'reference_recovery_may_write_own_logs_and_boot_control':True,
            'public_results_observed':False,'charging_qualified':False}
    save(result_path,result)
    print('KEEP_USB_CONNECTED — reference collector only; no OGEN/recovery replacement',flush=True)
    try:
        with sealed_source(data) as package:
            sent=bounded([adb,'-s',serial,'sideload',str(package)],maximum=65536,seconds=120)
        result.update(state='awaiting-public-observation' if sent['status']=='ok' else 'transport-uncertain',
                      transport_status=sent['status'],returncode=sent['returncode'],
                      reply=sent['data'].decode('utf-8','replace').replace(serial,'[selected-device]'))
        save(result_path,result)
        if sent['status']!='ok':raise RuntimeError('Reference transport did not confirm completion; no retry')
    except BaseException:
        if result['state']=='request-pending':
            result['state']='transport-uncertain';save(result_path,result)
        raise
    return result_path


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('step',choices=('prepare','run'))
    parser.add_argument('--serial',required=True);parser.add_argument('--journal',required=True,type=Path)
    parser.add_argument('--output',type=Path);parser.add_argument('--plan',type=Path)
    parser.add_argument('--profile',choices=PROFILES)
    args=parser.parse_args()
    try:
        if args.step=='prepare':
            if args.output is None or args.plan is not None:raise ValueError('Preparation requires a new output directory')
            print(prepare(args.serial,args.journal,args.output,args.profile or 'baseline'))
        else:
            if args.profile is not None:raise ValueError('Execution profile is bound by its plan')
            if args.plan is None or args.output is not None:raise ValueError('Execution requires its exact prepared plan')
            print(run(args.serial,args.journal,args.plan))
    except (OSError,ValueError,RuntimeError,subprocess.SubprocessError) as error:
        parser.exit(2,str(error).replace(args.serial,'[selected-device]')+'\n')
