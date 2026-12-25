"""Private durable workbench jobs; a detached owner survives HTTP shutdown.

Commands originate only in Workbench.command. The child accepts only the
registered local CLI, never a shell or caller-provided executable.
"""
from datetime import datetime, timezone
from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import sys

from . import lab_repository as repo
from .catalog import ROOT
from .discovery.bundle import read
from .lab_adapters import ADAPTERS
from .lab_workflow import held, slot

LIMIT = 256
ENTRY_POINTS = frozenset(('inspect', 'campaign', 'probe', 'calibrate'))


def request_contract(value):
    """Classify the actual typed command, never a display label in isolation."""
    action,argv=value.get('action'),value['argv']
    if action=='inventory':
        prefix=['inspect'];allowed={'--serial','--device'};required={};readonly=True;resource='usb'
    elif action in ('campaign-create','campaign-refresh','campaign-reconcile'):
        prefix=['campaign',action.removeprefix('campaign-')]
        allowed={'--device','--unit'} if action=='campaign-create' else {'--campaign','--summary'}
        required={};readonly=True;resource='offline'
    elif action in ('campaign-prepare','campaign-collect'):
        prefix=['campaign','run'];allowed={'--campaign','--step','--summary'}
        required={'--step':action.removeprefix('campaign-')};readonly=True
        resource='usb' if action=='campaign-collect' else 'offline'
        if action=='campaign-collect':allowed.add('--serial')
    elif isinstance(action,str) and action.startswith(('probe-','calibrate-','verify-')):
        kind=action.split('-',1)[1]
        if not kind or len(kind)>64:raise ValueError('Invalid workbench action')
        prefix=['probe' if action.startswith('probe-') else 'calibrate']
        allowed={'--device','--serial','--kind','--calibration-profile','--snapshot','--bootloader-image'}
        required={'--kind':kind};readonly=False;resource='usb'
    else:
        raise ValueError('Unknown durable workbench action')
    if argv[:len(prefix)]!=prefix:raise ValueError('Job label differs from its typed command')
    options={};index=len(prefix)
    while index<len(argv):
        flag=argv[index];index+=1
        if flag not in allowed or flag in options:raise ValueError('Unexpected or duplicate workbench option')
        if flag=='--summary':options[flag]=True;continue
        if index>=len(argv) or not argv[index] or argv[index].startswith('-'):
            raise ValueError('Missing workbench option value')
        options[flag]=argv[index];index+=1
    if any(options.get(key)!=expected for key,expected in required.items()):
        raise ValueError('Job label differs from its requested operation')
    if '--serial' in options and repo.unit_selector(options['--serial'])!=value['unit_sha256']:
        raise ValueError('Job selector differs from its command')
    if '--unit' in options and options['--unit']!=value['unit_sha256']:
        raise ValueError('Campaign selector differs from its job')
    return readonly,resource


def publish_progress(journal, phase, *, root=ROOT):
    """UI observation only; a lost projection cannot change restoration policy."""
    selected=os.environ.get('OGEN_LAB_JOB')
    if not selected:return
    path,job=descriptor(root,selected)
    source=repo.local(root,journal)
    owner=repo.object_at(root,source,512*1024)
    device=owner.get('device')
    parts=source.relative_to(Path(root).resolve()).parts
    if (len(parts)!=6 or parts[:2]!=('state','devices') or parts[2]!=device
            or parts[3]!='trials' or parts[5]!='session.json'
            or owner.get('unit_selector_sha256')!=job['unit_sha256']
            or not isinstance(owner.get('kind'),str)):
        raise ValueError('Progress requires an existing device owner journal')
    binding={'schema':1,'job':repo.reference(root,path,16384),
             'journal':str(source.relative_to(Path(root).resolve())),
             'device':device,'kind':owner['kind'],'unit_sha256':job['unit_sha256']}
    bound=path.parent/'owner-binding.json'
    try:
        repo.save(root,bound,binding)
    except FileExistsError:
        if repo.object_at(root,bound,16384)!=binding:
            raise ValueError('A job cannot replace its original owner journal') from None
    repo.save(root,path.parent/'progress.json',{'schema':2,'job':binding['job'],
        'owner':repo.reference(root,bound,16384),'journal':binding['journal'],
        'phase':str(phase)[:96]},replace=True)


def bound_owner(root, path):
    """The mutable UI projection cannot redirect closure to a different trial."""
    _,job=descriptor(root,path)
    binding=repo.object_at(root,path.parent/'owner-binding.json',16384)
    if (binding.get('schema')!=1 or binding.get('job')!=repo.reference(root,path,16384)
            or binding.get('unit_sha256')!=job['unit_sha256']):
        raise ValueError('Job owner binding changed')
    source=repo.local(root,binding['journal'])
    parts=source.relative_to(Path(root).resolve()).parts
    if (len(parts)!=6 or parts[:2]!=('state','devices') or parts[2]!=binding['device']
            or parts[3]!='trials' or parts[5]!='session.json'):
        raise ValueError('Owner outside device trial journals')
    owner=repo.object_at(root,source,512*1024)
    if (owner.get('device')!=binding['device'] or owner.get('kind')!=binding['kind']
            or owner.get('unit_selector_sha256')!=binding['unit_sha256']):
        raise ValueError('Job owner identity changed')
    return source,owner


def progress(root,path):
    current=path.parent/'progress.json'
    if not current.exists():return None
    value=repo.object_at(root,current,16384)
    if value.get('job')!=repo.reference(root,path,16384):raise ValueError('Progress from a different job')
    journal=repo.local(root,value['journal'])
    if not journal.is_relative_to(Path(root).resolve()/'state/devices'):raise ValueError('Invalid progress journal')
    owner=repo.object_at(root,journal,1024*1024)
    if value.get('schema')==2:
        bound=repo.verify_reference(root,value['owner'],16384)
        if bound!=path.parent/'owner-binding.json' or bound_owner(root,path)[0]!=journal:
            raise ValueError('Progress differs from the bound job owner')
    phase=owner.get('phase')
    if not isinstance(phase,str) or len(phase)>96:raise ValueError('Invalid owner phase')
    action=owner.get('operator_action') if phase in ('recovery_requested','normal_boot_requested') else None
    if action not in ('unplug-fastboot','unplug-stock'):action=None
    return {'phase':phase,'operator_action':action,'restore_pending':owner.get('restore_pending') is True,
            'requested_at':next((event.get('at') for event in reversed(owner.get('events',[]))
                                if event.get('phase') in ('recovery_requested','normal_boot_requested')),None)}


def prepare(root, folder, action, command, serial):
    root=Path(root).resolve()
    if (len(command)<3 or len(command)>32 or command[0]!=sys.executable
            or Path(command[1])!=root/'tools/device-lab/main.py' or command[2] not in ENTRY_POINTS
            or any(not isinstance(arg,str) or len(arg)>4096 for arg in command)):
        raise ValueError('Workbench command must come from its typed CLI dispatcher')
    repo.bounded_entries(root,root/'state/device-lab/workbench','*/job.json',LIMIT-1)
    value={'schema':1,'kind':'ogen-lab-job','action':action,'argv':command[2:],
           'unit_sha256':repo.unit_selector(serial),'started_at':datetime.now(timezone.utc).isoformat()}
    request_contract(value)
    return repo.save(root,folder/'job.json',value)


def descriptor(root,path):
    path=repo.local(root,path)
    value=repo.object_at(root,path,16384)
    if (value.get('schema')!=1 or value.get('kind')!='ogen-lab-job'
            or path.parent.parent!=Path(root).resolve()/'state/device-lab/workbench'
            or not isinstance(value.get('argv'),list) or not 1<=len(value['argv'])<=30
            or value['argv'][0] not in ENTRY_POINTS
            or any(not isinstance(arg,str) or len(arg)>4096 for arg in value['argv'])):
        raise ValueError('Invalid durable workbench job')
    repo.checksum(value.get('unit_sha256'))
    request_contract(value)
    return path,value


def projection(root,path):
    path,value=descriptor(root,path)
    outcome=path.parent/'outcome.json'
    result={'action':value['action'],'started_at':value['started_at'],'lines':[],
            'running':held(repo.local(root,path.parent/'.owner.lock')),'returncode':None,
            'phase':'needs-reconciliation','durable':True}
    reconciled=path.parent/'reconciled.json'
    result['owner_progress']=None if reconciled.exists() else progress(root,path)
    if reconciled.exists():
        receipt=repo.object_at(root,reconciled,16384)
        if receipt.get('job')!=repo.reference(root,path,16384) or receipt.get('hardware_qualified') is not False:
            raise ValueError('Invalid job reconciliation')
        if receipt.get('owner'):repo.verify_reference(root,receipt['owner'])
        owners=receipt.get('owners',[])
        if not isinstance(owners,list) or len(owners)>16:
            raise ValueError('Invalid reconciliation evidence')
        for owner in owners:repo.verify_reference(root,owner,512*1024)
        result.update(running=False,phase='reconciled')
    elif outcome.exists():
        receipt=repo.object_at(root,outcome,16384)
        if receipt.get('job')!=repo.reference(root,path,16384) or type(receipt.get('returncode')) is not int:
            raise ValueError('Invalid workbench completion receipt')
        result.update(running=False,returncode=receipt['returncode'],
                      phase='completed' if receipt['returncode']==0 else 'failed')
    elif result['running']:
        result['phase']=('offline' if value['action'].startswith('campaign-')
                         and value['action']!='campaign-collect' else 'collect'
                         if value['action'] in ('inventory','campaign-collect') else 'prepare')
    return result


def latest(root,unit):
    base=Path(root)/'state/device-lab/workbench'
    latest_path=None
    for path in reversed(repo.bounded_entries(root,base,'*/job.json',LIMIT)):
        _,value=descriptor(root,path)
        if value['unit_sha256']==unit:
            if latest_path is None:latest_path=path
            state=projection(root,path)
            if state['running'] or state['phase']=='needs-reconciliation':return path
    return latest_path


def reconcile(path,*,root=ROOT):
    """Close lost acknowledgements from their owner, without replay or success."""
    path,value=descriptor(root,path)
    with repo.locked(root,path.parent/'.owner.lock'), repo.locked(
            root,Path(root)/'state/device-lab/workflows/resources'/(value['unit_sha256']+'.lock')):
        if (path.parent/'outcome.json').exists() or (path.parent/'reconciled.json').exists():
            raise ValueError('Job does not need reconciliation')
        receipt={'schema':1,'job':repo.reference(root,path,16384),'hardware_qualified':False,
                 'outcome':'interrupted-read-only','reconciled_at':datetime.now(timezone.utc).isoformat()}
        readonly,_=request_contract(value)
        not_dispatched=not any((path.parent/name).exists() for name in
                               ('started.json','progress.json','owner-binding.json'))
        if not_dispatched:
            receipt['outcome']='not-dispatched'
        elif not readonly or any((path.parent/name).exists() for name in ('owner-binding.json','progress.json')):
            # An observed hardware owner takes precedence over a read-only
            # label, including unexpected owner publication by a collector.
            owner_path,owner=bound_owner(root,path)
            adapter=ADAPTERS.get(owner['device'])
            if adapter is None or adapter.job_recovery_inspector is None:
                raise ValueError('No reviewed job recovery inspector for this BSP')
            evidence=adapter.job_recovery_inspector(owner_path,value['unit_sha256'],root)
            if not isinstance(evidence,list) or not 1<=len(evidence)<=16:
                raise ValueError('Invalid BSP restoration evidence')
            archived=[]
            for reference in evidence:
                source=repo.verify_reference(root,reference,512*1024)
                data=read(source,512*1024)
                repo.verify_reference(root,reference,512*1024)
                saved=path.parent/'owner-evidence'/(reference['sha256']+'.json')
                try:repo.save_bytes(root,saved,data,512*1024)
                except FileExistsError:
                    if read(saved,512*1024)!=data:raise ValueError('Archived owner outcome differs') from None
                archived.append(repo.reference(root,saved,512*1024))
            receipt.update(outcome='owner-restored-result-unknown',owners=archived)
        repo.save(root,path.parent/'reconciled.json',receipt)
        return receipt


def arguments(parser):
    commands=parser.add_subparsers(dest='job_action',required=True)
    for action in ('status','reconcile'):
        commands.add_parser(action).add_argument('--job',required=True,type=Path)


def cli(args):
    import json
    path,_=descriptor(ROOT,args.job)
    print(json.dumps(reconcile(path) if args.job_action=='reconcile' else projection(ROOT,path),indent=2))


def execute(path,*,root=ROOT):
    path,value=descriptor(root,path)
    with repo.locked(root,path.parent/'.owner.lock'):
        if any((path.parent/name).exists() for name in ('started.json','outcome.json','reconciled.json')):
            raise ValueError('Job already dispatched; reconciliation must not replay it')
        _,resource=request_contract(value)
        try:
            with ExitStack() as locks:
                locks.enter_context(slot(root,resource))
                locks.enter_context(repo.locked(root,Path(root)/'state/device-lab/workflows/resources'/(value['unit_sha256']+'.lock')))
                repo.save(root,path.parent/'started.json',{'schema':1,'job':repo.reference(root,path,16384)})
                code=subprocess.run([sys.executable,str(Path(root)/'tools/device-lab/main.py'),*value['argv']],
                                    cwd=root,check=False,env={**os.environ,'OGEN_LAB_JOB':str(path)}).returncode
        except (RuntimeError,OSError):
            if (path.parent/'started.json').exists():raise
            code=2  # No child was dispatched; a busy resource is not a lost USB action.
        # An exception after dispatch has an uncertain outcome. Do not invent a
        # failed receipt that could permit the next mutation to replay it.
        repo.save(root,path.parent/'outcome.json',{'schema':1,'job':repo.reference(root,path,16384),
            'returncode':code,'finished_at':datetime.now(timezone.utc).isoformat()})
    return code
