"""Registered observations inside a retained reference environment, not a flash API."""
from pathlib import Path
import subprocess
import sys
from .catalog import ROOT
from .lab_adapters import ADAPTERS


def arguments(parser):
    parser.add_argument('--device',required=True);parser.add_argument('--serial',required=True)
    parser.add_argument('--journal',required=True,type=Path)
    parser.add_argument('--step',choices=('prepare','run','results'),required=True)
    parser.add_argument('--output',type=Path);parser.add_argument('--plan',type=Path)
    parser.add_argument('--observation',type=Path)
    parser.add_argument('--profile',help='Reviewed observation profile registered by the device adapter')


def command(args):
    adapter=ADAPTERS.get(args.device)
    if adapter is None or adapter.reference_probe_entry is None:
        raise ValueError('No reviewed reference-environment collector for this device')
    observation=getattr(args,'observation',None)
    profile=getattr(args,'profile',None)
    if profile is not None and (args.step!='prepare' or profile not in adapter.reference_profiles):
        raise ValueError('Reference profile must be registered and fixed at preparation')
    if args.step=='results':
        if adapter.reference_results_entry is None or args.output is not None or args.plan is None or observation is None:
            raise ValueError('Result replay requires its prepared plan and raw observation')
        return [sys.executable,str(adapter.reference_results_entry),'--serial',args.serial,
                '--journal',str(args.journal),'--plan',str(args.plan),'--observation',str(observation)]
    if observation is not None:raise ValueError('Observations are only accepted during local replay')
    if args.step not in ('prepare','run'):raise ValueError('Unknown reference observation step')
    if (args.step=='prepare' and (args.output is None or args.plan is not None)
            or args.step=='run' and (args.plan is None or args.output is not None)):
        raise ValueError('Preparation and execution inputs are separate')
    result = [sys.executable,str(adapter.reference_probe_entry),args.step,'--serial',args.serial,
            '--journal',str(args.journal),
            '--output' if args.step=='prepare' else '--plan',str(args.output if args.step=='prepare' else args.plan)]
    if profile is not None:result+=['--profile',profile]
    return result


def run(args):
    subprocess.run(command(args),cwd=ROOT,check=True)
