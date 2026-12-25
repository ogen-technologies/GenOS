"""Typed installation adapters, separate from read surveys and bounded trials.

Unknown hardware never receives a generic flash recipe. A new BSP registers its
own enrollment, ownership and rollback implementation after native qualification.
"""
from pathlib import Path
import subprocess
import sys
from .catalog import ROOT

ADAPTERS={'mt6763-tablet':ROOT/'devices/mt6763-tablet/native_install.py'}
STEPS=('prepare','prepare-update','enroll','resume-return','commit','update','rollback-update','confirm','rollback-boot','status')

def arguments(parser):
    parser.add_argument('--device',required=True)
    parser.add_argument('--serial',required=True)
    parser.add_argument('--step',choices=STEPS,required=True)
    for flag in ('plan','journal','snapshot','bootloader-image','calibration-profile','image','checks','output'):
        parser.add_argument('--'+flag,type=Path)
    parser.add_argument('--graphics',choices=('cpu','native'))
    for flag in ('allow-data-reset','observed-first-run','observed-running'):
        parser.add_argument('--'+flag,action='store_true')

def command(args):
    entry=ADAPTERS.get(args.device)
    if entry is None:raise ValueError('No qualified installation adapter for this device; run its inventory/native porting pipeline first')
    if args.step not in STEPS:raise ValueError('Unknown typed installation step')
    result=[sys.executable,str(entry),args.step,'--serial',args.serial]
    if (getattr(args,'graphics',None) is not None or getattr(args,'output',None) is not None) and args.step!='prepare-update':
        raise ValueError('Graphics and output are update-preparation inputs only')
    for flag in ('plan','journal','snapshot','bootloader-image','calibration-profile','image','checks','output','graphics'):
        value=getattr(args,flag.replace('-','_'),None)
        if value is not None:result.extend(['--'+flag,str(value)])
    for flag in ('allow-data-reset','observed-first-run','observed-running'):
        if getattr(args,flag.replace('-','_'),False):result.append('--'+flag)
    return result

def run(args):
    subprocess.run(command(args),cwd=ROOT,check=True)
