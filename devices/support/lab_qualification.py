"""Local evidence collection/replay; never grants a reusable flash permit."""
from pathlib import Path
import subprocess
import sys

from .catalog import ROOT
from .lab_adapters import ADAPTERS


def arguments(parser):
    parser.add_argument('--device', required=True)
    parser.add_argument('--serial', required=True)
    parser.add_argument('--journal', required=True, type=Path)
    parser.add_argument('--plan', required=True, type=Path)
    parser.add_argument('--reference-observation', type=Path)


def command(args):
    adapter = ADAPTERS.get(args.device)
    if adapter is None or adapter.qualification_entry is None:
        raise ValueError('No reviewed offline qualification collector for this board')
    command = [sys.executable, str(adapter.qualification_entry), '--serial', args.serial,
               '--journal', str(args.journal), '--plan', str(args.plan)]
    reference = getattr(args,'reference_observation',None)
    if reference is not None:
        command += ['--reference-observation',str(reference)]
    return command


def run(args):
    subprocess.run(command(args), cwd=ROOT, check=True)
