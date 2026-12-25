"""Registered post-installation diagnostics with native OGEN rollback.

No generic flash recipe. Unknown devices must provide an ownership-aware BSP
adapter; inventory data can never install an executable or override rollback.
"""
from pathlib import Path
import subprocess
import sys
from .catalog import ROOT
from .lab_adapters import ADAPTERS

STEPS = ('prepare', 'start', 'run', 'restore', 'resume', 'observe', 'confirm-recovery', 'replay', 'status')


def arguments(parser):
    parser.add_argument('--device', required=True)
    parser.add_argument('--kind', required=True)
    parser.add_argument('--serial', required=True)
    parser.add_argument('--step', required=True, choices=STEPS)
    parser.add_argument('--journal', required=True, type=Path)
    parser.add_argument('--stay-fastboot', action='store_true')
    parser.add_argument('--usb-results', action='store_true')
    parser.add_argument('--short-usb', action='store_true')
    for flag in ('plan', 'calibration-profile', 'output'):parser.add_argument('--' + flag, type=Path)
    parser.add_argument('--session');parser.add_argument('--receipt')
    parser.add_argument('--recovery-observation', choices=('recovery-without-intervention','not-recovery','intervened','uncertain'))
    parser.add_argument('--visual-observation',choices=('stable','flicker','unobserved'))


def command(args):
    adapter = ADAPTERS.get(args.device)
    if adapter is None or adapter.owned_probe_entry is None or args.kind not in adapter.owned_probe_kinds:
        raise ValueError('No registered owned-system diagnostic for this device and test')
    if args.step not in STEPS:raise ValueError('Unknown owned-system diagnostic step')
    observation=getattr(args,'recovery_observation',None)
    visual=getattr(args,'visual_observation',None)
    if visual is not None and (args.kind!='system-soak' or args.step!='confirm-recovery'):
        raise ValueError('Display observation belongs to the complete release confirmation')
    if ((args.step=='confirm-recovery') != (observation is not None)
            or observation is not None and (args.kind not in ('runtime-recovery','system-soak','system-boot-fault')
                or observation not in ('recovery-without-intervention','not-recovery','intervened','uncertain'))):
        raise ValueError('Recovery observation is confined to the registered recovery trial')
    stay = getattr(args,'stay_fastboot',False)
    if type(stay) is not bool or stay and args.step != 'restore':
        raise ValueError('Fastboot hold is only available after restoration')
    result = [sys.executable, str(adapter.owned_probe_entry), args.step,
              '--serial', args.serial, '--journal', str(args.journal),'--kind',args.kind]
    for flag in ('plan', 'calibration-profile', 'output', 'session', 'receipt', 'recovery-observation','visual-observation'):
        value = getattr(args, flag.replace('-', '_'), None)
        if value is not None:result.extend(['--' + flag, str(value)])
    if stay:result.append('--stay-fastboot')
    usb=getattr(args,'usb_results',False)
    if type(usb)is not bool or usb and args.step!='prepare':raise ValueError('USB report capability must be prepared explicitly')
    if usb:result.append('--usb-results')
    short=getattr(args,'short_usb',False)
    if type(short)is not bool or (short and (not usb or args.step!='prepare')):
        raise ValueError('Short lifetime is available only for explicitly prepared USB diagnostics')
    if short:result.append('--short-usb')
    return result


def run(args):
    subprocess.run(command(args), cwd=ROOT, check=True)
