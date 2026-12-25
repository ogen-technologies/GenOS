#!/usr/bin/env python3
"""Trusted T40 guided calibration, from a fresh image through checked rollback."""
import argparse
from argparse import Namespace
from datetime import datetime,timezone
import json
from pathlib import Path
import sys
import core_preview
import port
from device_support import lab,lab_checks,lab_calibration,lab_results,lab_probe
from device_support.discovery.bundle import read,sha256

def run(args):
    if getattr(args,'prepare_only',False) and getattr(args,'probe',None) not in ('storage-write','storage-volume','boot-return','normal-boot'):
        raise ValueError('Preparation-only is registered only for the bounded storage-write experiment')
    if getattr(args,'probe',None)=='storage-write':
        import storage_write_trial
        return storage_write_trial.run(args,prepare_only=getattr(args,'prepare_only',False))
    if getattr(args,'probe',None)=='storage-volume':
        import storage_volume_trial
        return storage_volume_trial.run(args,prepare_only=getattr(args,'prepare_only',False))
    if getattr(args,'probe',None)=='boot-return':
        import boot_return_trial
        return boot_return_trial.run(args,prepare_only=getattr(args,'prepare_only',False))
    if getattr(args,'probe',None)=='normal-boot':
        import normal_boot_trial
        return normal_boot_trial.run(args,prepare_only=getattr(args,'prepare_only',False))
    directory=port.ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    reused=getattr(args,'calibration_profile',None)
    probe=getattr(args,'probe',None)
    print(('PROBE_PREPARING ' if probe else 'CALIBRATION_PREPARING ')+str(directory),flush=True)
    reference=None
    if probe=='storage-layout':
        import storage_reference
        lab.host_tools()
        reference=storage_reference.capture(args.serial,directory/'reference')
    image=core_preview.prepare(args.snapshot,directory/((probe or 'touch-calibration')+'.img'),
                               calibration_profile=reused,storage_info=probe in ('storage-info','storage-layout'),
                               storage_layout=probe=='storage-layout')
    lab.host_tools()
    checks=Namespace(device='mt6763-tablet',image=image,snapshot=args.snapshot,bootloader_image=args.bootloader_image,
                     output=directory/'checks')
    if not lab_checks.run(checks):raise ValueError('Offline calibration acceptance failed')
    print(('PROBE_READY — ' if probe else 'CALIBRATION_READY — ')+('OGEN with retained profile; no targets' if reused else 'five targets on the tablet')+'; keep USB until the unplug signal',flush=True)
    from retained_trial import run as trial
    journal=trial(image,args.snapshot,args.serial,core_preview=True,return_timeout=args.return_timeout,
                  storage_reference=reference)
    result=lab_results.run(Namespace(device='mt6763-tablet',journal=journal,output=directory/'results'))
    if probe:
        return lab_probe.export_result(directory,result,probe)
    if reused:
        observation=result['observation'];calibration=observation.get('touch_calibration') or {}
        passed=lab_calibration.verified_reuse(result)
        verification={'schema':1,'kind':'ogen-touch-verification','device':'mt6763-tablet','passed':passed,
                      'profile_sha256':sha256(read(reused,128*1024)),'diagnostic_sha256':result['diagnostic_sha256'],
                      'fresh_native_session':result['fresh_native_session'],'restoration_verified':result['restoration_verified'],
                      'hal_delivered':calibration.get('hal_delivered'),'new_calibration_measurement':False,
                      'storage_controller_survey':observation.get('storage_controller_survey')}
        lab.write(directory/'touch-verification.json',json.dumps(verification,indent=2)+'\n')
        print(('CALIBRATION_VERIFIED ' if passed else 'CALIBRATION_VERIFICATION_INCOMPLETE ')+str(directory/'touch-verification.json'),flush=True)
        return passed
    metadata=json.loads(image.with_suffix('.json').read_text())
    binding={'original_fdt_sha256':sha256(read(args.snapshot/'runtime.dtb',0x80000)),
             'controller_firmware_sha256':metadata['touch_firmware_sha256'],
             'unit_selector_sha256':sha256(args.serial.encode()),'display':[800,1280]}
    try:
        profile=lab_calibration.profile(result,device='mt6763-tablet',binding=binding)
    except ValueError as error:
        print('CALIBRATION_INCOMPLETE '+str(error),flush=True);return False
    lab.write(directory/'touch-profile.json',json.dumps(profile,indent=2)+'\n')
    print('CALIBRATION_COMPLETE '+str(directory/'touch-profile.json'),flush=True)
    return True

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--serial',required=True);parser.add_argument('--snapshot',type=Path,required=True)
    parser.add_argument('--kind',choices=('touch',),default='touch')
    parser.add_argument('--bootloader-image',type=Path,required=True)
    parser.add_argument('--calibration-profile',type=Path)
    parser.add_argument('--probe',choices=('storage-info','storage-layout','storage-write','storage-volume','boot-return','normal-boot'))
    parser.add_argument('--prepare-only',action='store_true',help='prepare/check the write experiment without rebooting the tablet')
    from device_support.lab_trial import return_timeout
    parser.add_argument('--return-timeout',type=return_timeout,default=900)
    args=parser.parse_args()
    try:raise SystemExit(0 if run(args) else 2)
    except (ValueError,OSError,RuntimeError) as error:parser.exit(2,str(error).replace(args.serial,'[selected-device]')+'\n')
