"""Explicit, registered maintenance operations; never a generic OEM console."""
from pathlib import Path
import subprocess
import sys

from .catalog import ROOT
from .lab_adapters import ADAPTERS


def arguments(parser):
    parser.add_argument('--device', required=True)
    parser.add_argument('--serial', required=True)
    parser.add_argument('--journal', required=True, type=Path)
    parser.add_argument('--action', dest='maintenance_action', choices=('inspect', 'identify', 'reference-recovery', 'refresh-fastboot', 'watch-rescue', 'confirm-rescue', 'finish'), required=True)
    parser.add_argument('--reference-observation',type=Path)
    parser.add_argument('--screen',choices=('fastboot-before-reconnect','not-fastboot','uncertain'))


def command(args):
    adapter = ADAPTERS.get(args.device)
    if (adapter is None or adapter.maintenance_entry is None
            or args.maintenance_action not in adapter.maintenance_actions):
        raise ValueError('No reviewed maintenance operation for this board and action')
    reference,screen=getattr(args,'reference_observation',None),getattr(args,'screen',None)
    if ((reference is not None) != (args.maintenance_action=='watch-rescue')
            or (screen is not None) != (args.maintenance_action=='confirm-rescue')):
        raise ValueError('Rescue observation inputs are explicit and action-specific')
    command=[sys.executable, str(adapter.maintenance_entry), args.maintenance_action,
             '--serial', args.serial, '--journal', str(args.journal)]
    if reference is not None:command+=['--reference-observation',str(reference)]
    if screen is not None:
        if screen not in ('fastboot-before-reconnect','not-fastboot','uncertain'):
            raise ValueError('Unknown physical screen observation')
        command+=['--screen',screen]
    return command


def run(args):
    subprocess.run(command(args), cwd=ROOT, check=True)
