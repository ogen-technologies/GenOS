"""Offline, adapter-owned native results and reusable dependency findings."""
import json
from datetime import datetime, timezone
from pathlib import Path
import sys

from .catalog import ROOT, identifier
from .discovery.transports import bounded
from .lab import write
from .lab_adapters import ADAPTERS


def arguments(parser):
    parser.add_argument('--device',required=True)
    parser.add_argument('--journal',type=Path,required=True)
    parser.add_argument('--output',type=Path,help='new private result directory')


def run(args):
    identifier(args.device)
    adapter=ADAPTERS.get(args.device)
    if adapter is None or adapter.results_entry is None:
        raise ValueError('Native session normalizer not implemented for this board')
    response=bounded([sys.executable,str(adapter.results_entry),'--journal',str(args.journal.resolve())],
                     maximum=1024**2,seconds=30)
    if response['status']!='ok':
        raise ValueError('Native result normalization failed; no USB operation performed')
    report=json.loads(response['data'])
    if (not isinstance(report,dict) or report.get('kind')!='ogen-native-session-results'
            or report.get('device')!=args.device or report.get('device_mutations') is not False
            or report.get('installation_ready') is not False or report.get('hardware_authenticated') is not False):
        raise ValueError('Invalid native results contract')
    stamp=datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    directory=args.output or ROOT/'state/device-lab'/stamp
    directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    write(directory/'native-results.json',json.dumps(report,indent=2)+'\n')
    print('Résultats natifs : '+str(directory/'native-results.json'))
    print('Session native : '+('fraîche' if report.get('fresh_native_session') else 'non confirmée'))
    print('Restauration : '+('vérifiée' if report.get('restoration_verified') else 'en attente ou non confirmée'))
    for finding in report.get('findings',[]):
        print(finding['peripheral']+' · '+finding['code'])
    return report
