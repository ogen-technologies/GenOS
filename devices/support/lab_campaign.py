"""Resumable per-unit campaigns over the existing Lab, never a second flasher.

Analysis/preparation are offline. Collection and native execution are separate
explicit actions. An interrupted native action is reconciled, never retried.
"""
from argparse import Namespace
from datetime import datetime, timezone
import json
from pathlib import Path
import secrets

from .catalog import ROOT, identifier
from .discovery import analysis, bundle
from .discovery.coverage import describe, batches
from .lab_adapters import ADAPTERS
from . import lab_repository as repo

MAX_CAPTURES=16
MAX_REPORTS=256
MAX_ATTEMPTS=128
CONFIG_LIMIT=256*1024
GOALS=('full-port','gpu-runtime')
UNFINISHED=('running','needs-reconciliation')


def unfinished(value):
    return bool(value.get('operation') and value['operation']['state'] in UNFINISHED)


def now():
    return datetime.now(timezone.utc).isoformat()


def open_campaign(path,root=ROOT):
    path=repo.local(root,path)
    if path.is_dir():path/= 'campaign.json'
    value=repo.object_at(root,path,CONFIG_LIMIT)
    if value.get('schema')!=1 or value.get('kind')!='ogen-device-campaign':
        raise ValueError('Invalid campaign schema')
    device=identifier(value.get('device'));unit=repo.checksum(value.get('unit_sha256'))
    campaign=identifier(value.get('id'))
    expected=Path(root).resolve()/'state/devices'/device/'units'/unit/'campaigns'/campaign/'campaign.json'
    if path!=expected or value.get('goal') not in GOALS:
        raise ValueError('Campaign is outside its device/unit namespace')
    if (not isinstance(value.get('surveys'),list) or len(value['surveys'])>MAX_CAPTURES
            or not isinstance(value.get('attempts',[]),list) or len(value.get('attempts',[]))>MAX_ATTEMPTS
            or type(value.get('revision'))is not int or not 0<=value['revision']<MAX_REPORTS):
        raise ValueError('Campaign history exceeds its bound')
    operation=value.get('operation')
    if operation is not None and (not isinstance(operation,dict)
            or operation.get('step') not in ('collect','prepare','native')
            or operation.get('state') not in (*UNFINISHED,'completed','failed','reconciled')
            or not isinstance(operation.get('id'),str)
            or len(operation['id'])!=32
            or any(c not in '0123456789abcdef' for c in operation['id'])):
        raise ValueError('Invalid campaign operation journal')
    if any(not isinstance(item,dict) or set(item)!={'manifest','unit_association'}
           or item['unit_association'] not in ('operator-selected-existing-capture','selected-usb-transaction')
           for item in value['surveys']):
        raise ValueError('Invalid survey attachment')
    return path,value


def save_campaign(root,path,value):
    if len(repo.encoded(value))>CONFIG_LIMIT:
        raise ValueError('Campaign configuration exceeds its byte budget')
    repo.save(root,path,value,replace=True)


def create(device,unit,*,goal='full-port',root=ROOT,plan=None,journal=None,survey=None,reference=None):
    identifier(device);repo.checksum(unit)
    if goal not in GOALS:raise ValueError('Unknown campaign goal')
    key=datetime.now(timezone.utc).strftime('%Y%m%d-%H%M%S')+'-'+secrets.token_hex(4)
    folder=Path(root).resolve()/'state/devices'/device/'units'/unit/'campaigns'/key
    if len(repo.bounded_entries(root,folder.parent,'*/campaign.json',64))>=64:
        raise ValueError('Unit campaign budget exhausted')
    value={'schema':1,'kind':'ogen-device-campaign','id':key,'device':device,'unit_sha256':unit,
           'goal':goal,'created_at':now(),'revision':0,'surveys':[],'plan':None,
           'journal':None,'reference_observation':None,'operation':None,'latest_report':None,
           'attempts':[],
           'device_mutations':False,'deployment_authorized':False}
    path=folder/'campaign.json'
    if plan:value['plan']=repo.reference(root,plan)
    if journal:value['journal']=str(repo.local(root,journal).relative_to(Path(root).resolve()))
    if reference:value['reference_observation']=repo.reference(root,reference)
    if survey:
        bundle.load(repo.local(root,survey))
        value['surveys'].append({'manifest':repo.reference(root,repo.local(root,survey)/'manifest.json'),
                                 'unit_association':'operator-selected-existing-capture'})
    # Validate the registered board/unit context before publishing a dossier.
    board_state(value,root)
    repo.save(root,path,value)
    refresh(path,root=root)
    return path


def board_state(value,root,*,recovery_reference=None):
    adapter=ADAPTERS.get(value['device'])
    context={'unit':value['unit_sha256'],'journal':value.get('journal'),
             'attempts':value.get('attempts',[]),'operation':value.get('operation')}
    if recovery_reference is not None:
        context['recovery_reference']=str(repo.verify_reference(root,recovery_reference))
    if value.get('plan'):
        context['plan']=str(repo.verify_reference(root,value['plan']))
    if adapter and adapter.campaign_inspector:
        return adapter.campaign_inspector(context,Path(root))
    if value.get('plan') or value.get('journal'):
        raise ValueError('This board has no reviewed campaign/image decoder')
    return {'device':value['device'],'unit':value['unit_sha256'],'candidate':None,
            'measurements':[],'issues':[],'restoration_pending':False,'maintenance_pending':None,
            'remaining_driver_work':[],'accelerated_ready':False,'deployment_authorized':False}


def surveys(value,root):
    fields={};captures=[];identities={};issues=[];hardware={};matches=[]
    ordered=[]
    for item in value['surveys']:
        manifest=repo.verify_reference(root,item['manifest'],65536)
        captured,records=bundle.load(manifest.parent)
        if not isinstance(captured.get('collected_at_utc'),str):
            raise ValueError('Survey timestamp is missing')
        timestamp=datetime.fromisoformat(captured['collected_at_utc'].replace('Z','+00:00'))
        if timestamp.tzinfo is None or timestamp>datetime.now(timezone.utc):
            raise ValueError('Survey must have a past timestamp with a timezone')
        ordered.append((timestamp,item,manifest,captured,records))
    for _,item,manifest,captured,records in sorted(ordered,key=lambda row:row[0]):
        report=analysis.analyze(manifest.parent)
        facts=report['observations']
        # Retain source-labelled claims for triage. Detailed controller trees
        # remain in the replayable bundle, not copied into every revision.
        for name in ('architecture','declared_board','declared_hardware',
                     'cpu_parts_declared_by_kernel','cpu_count_declared_by_kernel',
                     'memtotal_claim_bytes','mmc_capacity_claim_bytes','display_runtime_pixels',
                     'partition_hashes','boot_security_claims','graphics'):
            if facts.get(name) and facts[name]!='unknown':
                hardware[name]={'value':facts[name],'source':item['manifest']}
        matches.extend(report.get('candidate_profiles',[]))
        for name in ('architecture','declared_board','declared_hardware'):
            seen=facts.get(name)
            if seen and seen!='unknown':identities.setdefault(name,set()).add(str(seen))
        for name,field in facts.get('capture_fields',{}).items():
            if field.get('status')!='not-collected':
                fields[name]={**field,'capture_sha256':item['manifest']['sha256'],
                              'collected_at':captured['collected_at_utc']}
        captures.append({'adapter':captured['adapter'],'manifest':item['manifest'],
                         'collected_at':captured['collected_at_utc'],
                         'association':item['unit_association'],
                         'complete_records':sum(r['status']=='ok' for r in captured['records'].values()),
                         'records':len(records)})
        issues.extend(report.get('issues',[])[:32])
    conflicts=[{'code':'conflicting-capture-identity','field':key,'values':sorted(values)}
               for key,values in identities.items() if len(values)>1]
    # Conflicting identity observations are retained separately, never merged
    # into a supposedly complete usable configuration.
    domains=describe({'capture_fields':fields if not conflicts else {}},value['device'])
    return {'captures':captures,'domains':domains,'batches':batches(domains),
            'hardware_claims':hardware,'candidate_profiles':matches[:32],
            'identity_conflicts':conflicts,'issues':issues[:64],
            'static_inventory_only':True,'hardware_authenticated':False}


def actions(value,board,inventory):
    result=[];candidate=board.get('candidate')
    if unfinished(value):
        return [{'id':'reconcile','mode':'offline','automatic':True,
                 'reason':'An unfinished host action must be reconciled before another action.'}]
    if board['restoration_pending']:
        result.append({'id':'restore-reserved-image','mode':'maintenance','automatic':False,
                       'reason':'Resume the existing unit journal before any new physical trial.'})
    if not inventory['captures']:
        result.append({'id':'collect','mode':'installed-os-or-bootloader','automatic':True,
                       'reason':'Capture the complete accessible inventory in one bounded transaction.'})
    if inventory['identity_conflicts']:
        result.append({'id':'review-identity','mode':'offline','automatic':False,
                       'reason':'Resolve conflicting hardware descriptions; no merged configuration is usable.'})
    if candidate:
        if candidate['checks_status']!='current':
            result.append({'id':'prepare','mode':'offline','automatic':True,
                           'reason':'Revalidate the exact image, originals and current tools; reuse only an exact receipt.'})
        if board.get('maintenance_pending'):
            result.append({'id':'finish-maintenance','mode':'bootloader','automatic':False,
                           'reason':'Return from the reference environment and close its existing maintenance journal.'})
        measured=board.get('measurements',[])
        verified=bool(candidate['measurements']) and all(any(
            row.get('id')==name and row.get('status')=='observed-pass'
            and row.get('session')==candidate['session']
            and row.get('image_sha256')==candidate['image']['sha256']
            for row in measured)for name in candidate['measurements'])
        if verified:
            result.append({'id':'advance-driver-or-system-qualification','mode':'offline','automatic':False,
                           'reason':'The exact candidate campaign already passed; retain its evidence and prepare the next implementation. Historical proof does not admit permanent installation.'})
        else:
            result.append({'id':'native','mode':'bootloader','automatic':False,
                           'report_collection_automatic':candidate['automatic_report'],
                           'requires':['current-image-checks','current-safety-admission','usb-access','resolved-recovery'],
                           'reason':'One registered diagnostic already includes its foundation tests, report collection and rollback.'})
    else:
        result.append({'id':'implement-or-prepare-bsp','mode':'offline','automatic':False,
                       'reason':'No exact candidate is attached; inventory cannot generate a hardware driver or flash recipe.'})
    return result


def analyze(value,root):
    inventory=surveys(value,root);board=board_state(value,root)
    candidate=board.get('candidate')
    measured=board.get('measurements',[])
    # Full-port coverage remains visible even when working on only the GPU.
    return {'schema':1,'kind':'ogen-campaign-report','device':value['device'],
            'unit_sha256':value['unit_sha256'],'campaign':value['id'],'goal':value['goal'],
            'generated_at':now(),'inventory':inventory,'board':board,
            'next_actions':actions(value,board,inventory),
            'summary':{'domains':len(inventory['domains']),
                       'collected_fields':len({p for d in inventory['domains'] for p in d['collected_probes']}),
                       'missing_fields':len({p for d in inventory['domains'] for p in d['missing_probes']}),
                       'historical_passes':sum(m['status']=='observed-pass' for m in measured),
                       'historical_failures':sum(m['status']=='observed-failure' for m in measured),
                       'next_session_measurements':len(candidate['measurements']) if candidate else 0},
            'execution_policy':{'no_blind_register_scan':True,'no_automatic_reboot':True,
                                'no_retry_after_uncertain_native_action':True,'admission_at_execution':True},
            'device_mutations':False,'deployment_authorized':False,'goal_complete':False}


def _refresh(path,value,root):
    revision=value['revision']+1
    # A crash between publishing the immutable report and updating its pointer
    # may leave an orphan. Preserve it and select a new bounded revision.
    while revision<MAX_REPORTS and (path.parent/'reports'/f'{revision:04d}.json').exists():
        revision+=1
    if revision>=MAX_REPORTS:raise ValueError('Campaign report budget exhausted')
    report=analyze(value,root)
    output=path.parent/'reports'/f'{revision:04d}.json'
    repo.save(root,output,report)
    retained=report['board'].get('retained_attempts',[])
    if not isinstance(retained,list) or len(retained)>MAX_ATTEMPTS:
        raise ValueError('Board attempt archive exceeds the campaign budget')
    value['attempts']=retained
    value.update(revision=revision,latest_report=repo.reference(root,output))
    save_campaign(root,path,value)
    return report


def refresh(path,*,root=ROOT):
    path,value=open_campaign(path,root)
    with repo.locked(root,path.parent/'.campaign.lock'):
        path,value=open_campaign(path,root)
        return _refresh(path,value,root)


def attach(path,*,root=ROOT,survey=None,plan=None,reference=None):
    path,value=open_campaign(path,root)
    with repo.locked(root,path.parent/'.campaign.lock'):
        path,value=open_campaign(path,root)
        if unfinished(value):
            raise ValueError('Reconcile the unfinished operation before changing inputs')
        if plan:value['plan']=repo.reference(root,plan)
        if reference:value['reference_observation']=repo.reference(root,reference)
        if survey:
            folder=repo.local(root,survey);bundle.load(folder)
            ref=repo.reference(root,folder/'manifest.json',65536)
            if not any(s['manifest']['sha256']==ref['sha256'] for s in value['surveys']):
                if len(value['surveys'])>=MAX_CAPTURES:raise ValueError('Campaign capture budget exhausted')
                value['surveys'].append({'manifest':ref,'unit_association':'operator-selected-existing-capture'})
        # Do not persist a foreign plan or unreadable attachment.
        analyze(value,root)
        save_campaign(root,path,value)
        return _refresh(path,value,root)


def latest_report(device,unit,*,root=ROOT):
    if not device or not unit:return None
    base=Path(root)/'state/devices'/identifier(device)/'units'/repo.checksum(unit)/'campaigns'
    paths=repo.bounded_entries(root,base,'*/campaign.json',64)
    for path in reversed(paths):
        _,value=open_campaign(path,root)
        if value.get('latest_report'):
            report=read_report(root,value)
            if unfinished(value):
                report['next_actions']=[{'id':'reconcile','mode':'offline','automatic':True,
                                         'reason':'Unfinished operation in the durable campaign journal.'}]
            return {**report,'campaign_path':str(path.relative_to(Path(root).resolve()))}
    return None


def read_report(root,value):
    report=repo.object_at(root,repo.verify_reference(root,value['latest_report']))
    if (report.get('schema')!=1 or report.get('kind')!='ogen-campaign-report'
            or report.get('device')!=value['device'] or report.get('unit_sha256')!=value['unit_sha256']
            or report.get('campaign')!=value['id']):
        raise ValueError('Campaign report belongs to another dossier')
    return report


def projection(report):
    """Small read-only workbench view. No raw captures, serials or executions."""
    if report is None:return None
    board=report['board'];candidate=board.get('candidate');inventory=report['inventory']
    return {'generated_at':report['generated_at'],'goal':report['goal'],'summary':report['summary'],
            'domains':[{'id':d['id'],'title':d['title'],'collection_status':d['collection_status'],
                        'missing_probes':d['missing_probes'],
                        'native_tests':len(d['native_tests']),
                        'unimplemented_tests':sum(t['implementation']=='adapter-required' for t in d['native_tests'])}
                       for d in inventory['domains']],
            'measurements':[{'id':m['id'],'title':m['title'],'status':m['status']} for m in board['measurements']],
            'next_actions':report['next_actions'],'issues':board['issues']+inventory['identity_conflicts'],
            'remaining_driver_work':board['remaining_driver_work'],
            'candidate':{'kind':candidate['kind'],'checks_status':candidate['checks_status'],
                         'measurements':candidate['measurements'],'duration_seconds':candidate['duration_seconds'],
                         'image_sha256':candidate['image']['sha256']} if candidate else None,
            'deployment_authorized':False,'goal_complete':report['goal_complete']}


def execute(path,step,*,serial=None,root=ROOT):
    if step not in ('collect','prepare','native'):raise ValueError('Unknown typed campaign action')
    path,value=open_campaign(path,root)
    with repo.locked(root,path.parent/'.campaign.lock'):
        path,value=open_campaign(path,root)
        if unfinished(value):
            raise ValueError('Unfinished action: reconcile first; never retry a native write implicitly')
        if step in ('collect','native') and repo.unit_selector(serial)!=value['unit_sha256']:
            raise ValueError('The selected device differs from this campaign')
        if step=='collect' and len(value['surveys'])>=MAX_CAPTURES:
            raise ValueError('Campaign capture budget exhausted')
        report=analyze(value,root);board=report['board'];candidate=board.get('candidate')
        if step!='collect' and not candidate:raise ValueError('Attach a registered candidate first')
        if step=='native' and (board['restoration_pending'] or board['maintenance_pending']
                or report['inventory']['identity_conflicts'] or candidate['checks_status']!='current'):
            raise ValueError('Resolve recovery, identity and exact candidate validation before execution')
        run_id=secrets.token_hex(16);folder=path.parent/'operations'/run_id
        repo.directory(root,folder)
        operation={'id':run_id,'step':step,'state':'running','started_at':now(),
                   'candidate':value.get('plan'),'device_mutations_possible':step=='native',
                   'previous_attempts':board.get('observed_attempts',[])}
        value['operation']=operation;save_campaign(root,path,value)
        native_started=False
        try:
            if step=='collect':
                from . import lab
                args=Namespace(device=value['device'] if value['device'] in ADAPTERS else None,
                               serial=serial,transport='auto',bundle=None,usb_path=None,output=folder/'inventory')
                lab.run(args)
                value['surveys'].append({'manifest':repo.reference(root,folder/'inventory/capture/manifest.json'),
                                         'unit_association':'selected-usb-transaction'})
            elif step=='prepare':
                from . import lab_checks, lab_images
                args=Namespace(device=value['device'],**{k:Path(v) for k,v in candidate['verification'].items()},
                               output=folder/'checks',reuse=True)
                if not lab_checks.run(args):raise ValueError('Candidate checks failed; no physical action performed')
                original=repo.verify_reference(root,value['plan'])
                prepared=repo.object_at(root,original,65536)
                prepared['checks']=str((folder/'checks/checks.json').resolve())
                output=folder/'plan.json';repo.save(root,output,prepared)
                value['plan']=repo.reference(root,output)
                refreshed=board_state(value,root)['candidate']
                library=lab_images.register(root,refreshed['library_source'])
                operation['image_manifest']=repo.reference(root,library)
                if refreshed.get('library_rollback'):
                    rollback=lab_images.register(root,refreshed['library_rollback'])
                    operation['rollback_manifest']=repo.reference(root,rollback)
            else:
                from . import lab_owned_probe, lab_qualification, lab_safety, lab_maintenance
                adapter=ADAPTERS.get(value['device'])
                if not adapter or 'owned-probe' not in adapter.qualification_flows:
                    raise ValueError('No reviewed native campaign runner for this board')
                ref=value.get('reference_observation')
                reference=repo.verify_reference(root,ref) if ref else None
                args=Namespace(device=value['device'],serial=serial,journal=Path(candidate['journal']),
                               plan=repo.verify_reference(root,value['plan']),reference_observation=reference,
                               kind=candidate['kind'],step='run')
                if getattr(adapter,'refresh_identity_before_native',False) is True:
                    # A source update can invalidate an old identity binding.
                    # Re-observe through the registered read-only action; never
                    # edit its timestamp/binding or skip the remaining gates.
                    operation['identity_preflight_started_at']=now()
                    save_campaign(root,path,value)
                    lab_maintenance.run(Namespace(device=value['device'],serial=serial,
                        journal=args.journal,maintenance_action='identify'))
                    operation['identity_preflight_finished_at']=now()
                    save_campaign(root,path,value)
                # Existing collectors and runner re-evaluate exact bytes, unit,
                # recovery and current power. The campaign grants no admission.
                lab_qualification.run(args)
                # Collecting local facts does not mean admission passed. Reject
                # before dispatch; the runner still repeats this gate under its
                # device lock immediately before any physical operation.
                lab_safety.require(value['device'],serial,'write-trial',
                    Path(candidate['verification']['image']),
                    rollback=Path(candidate['rollback_image']),root=root)
                operation['journal_before_dispatch']=repo.reference(root,candidate['journal'],512*1024)
                operation['native_call_started_at']=now()
                save_campaign(root,path,value)
                native_started=True
                lab_owned_probe.run(args)
                # A successful process exit is insufficient after a native call.
                # Require a new captured attempt AND the existing rollback journal.
                require_native_outcome(operation,board_state(value,root))
            operation.update(state='completed',finished_at=now())
        except BaseException as error:
            operation.update(state='needs-reconciliation' if native_started else 'failed',
                             finished_at=now(),error=type(error).__name__)
            repo.save(root,folder/'outcome.json',operation)
            value['operation']=operation;save_campaign(root,path,value)
            raise
        repo.save(root,folder/'outcome.json',operation)
        value['operation']=operation;save_campaign(root,path,value)
        return _refresh(path,value,root)


def require_native_outcome(operation,board):
    candidate=board.get('candidate')
    if (board.get('restoration_pending') or not candidate
            or not board.get('native_return_restored')):
        raise ValueError('Native outcome remains uncertain; use the existing unit recovery journal')
    old=set(operation.get('previous_attempts',[]))
    if not any(m.get('session')==candidate['session']
               and m.get('image_sha256')==candidate['image']['sha256']
               and m.get('attempt')==board.get('current_attempt')
               and m.get('attempt') not in old for m in board['measurements']
               if m.get('attempt')):
        raise ValueError('No new exact captured native attempt; do not repeat the write')


def reconcile(path,*,serial=None,reference=None,root=ROOT):
    path,value=open_campaign(path,root)
    with repo.locked(root,path.parent/'.campaign.lock'):
        path,value=open_campaign(path,root);operation=value.get('operation')
        if operation and operation['state'] in ('running','needs-reconciliation'):
            recovery=repo.reference(root,reference) if reference is not None else None
            board=board_state(value,root,recovery_reference=recovery)
            if operation['step']=='native' and operation.get('native_call_started_at'):
                rejected=board.get('rejected_before_dispatch')
                if rejected is not None:
                    # A typed board verifier must prove that the durable write
                    # intent was never reached. Also exclude a still-live runner
                    # and require the completed child outcome, not a lost call.
                    from .operation import usb_lease
                    if repo.unit_selector(serial)!=value['unit_sha256']:
                        raise ValueError('Selected unit required to reconcile a pre-dispatch rejection')
                    with usb_lease(serial,root,purpose='installation'):
                        outcome=repo.object_at(root,path.parent/'operations'/operation['id']/'outcome.json')
                        if outcome!=operation or board_state(value,root).get('rejected_before_dispatch')!=rejected:
                            raise ValueError('Pre-dispatch rejection evidence changed')
                        operation['reconciliation']='rejected-before-device-write'
                        operation['rejection_evidence']=rejected
                elif board.get('restored_without_report') is not None:
                    # Resolve the ended attempt, never call it a successful test.
                    # A BSP must re-read independent exact rollback evidence.
                    from .operation import usb_lease
                    if repo.unit_selector(serial)!=value['unit_sha256']:
                        raise ValueError('Selected unit required to reconcile a restored attempt')
                    proof=board['restored_without_report']
                    with usb_lease(serial,root,purpose='installation'):
                        outcome=repo.object_at(root,path.parent/'operations'/operation['id']/'outcome.json')
                        if (outcome!=operation or recovery is None
                                or board_state(value,root,recovery_reference=recovery).get('restored_without_report')!=proof):
                            raise ValueError('Restoration or completed child evidence changed')
                        operation['reconciliation']='restored-without-native-report'
                        operation['restoration_evidence']=proof
                        value['reference_observation']=recovery
                else:
                    # A clear journal alone cannot prove whether a lost call ran.
                    require_native_outcome(operation,board)
            operation.update(state='reconciled',reconciled_at=now())
            save_campaign(root,path,value)
        return _refresh(path,value,root)


def arguments(parser):
    parser.add_argument('campaign_action',choices=('create','attach','status','refresh','run','reconcile'))
    parser.add_argument('--campaign',type=Path)
    parser.add_argument('--device');parser.add_argument('--serial');parser.add_argument('--unit')
    parser.add_argument('--goal',choices=GOALS,default='full-port')
    parser.add_argument('--bundle',type=Path);parser.add_argument('--plan',type=Path)
    parser.add_argument('--journal',type=Path);parser.add_argument('--reference-observation',type=Path)
    parser.add_argument('--step',choices=('collect','prepare','native'))
    parser.add_argument('--summary',action='store_true',help='concise snapshot, without raw evidence paths')


def run(args):
    if args.campaign_action=='create':
        unit=repo.unit_selector(args.serial) if args.serial else repo.checksum(args.unit)
        result={'campaign':str(create(args.device,unit,goal=args.goal,plan=args.plan,journal=args.journal,
                                     survey=args.bundle,reference=args.reference_observation))}
    elif not args.campaign:raise ValueError('An explicit campaign is required')
    elif args.campaign_action=='status':
        path,value=open_campaign(args.campaign)
        result=read_report(ROOT,value)
    elif args.campaign_action=='refresh':result=refresh(args.campaign)
    elif args.campaign_action=='attach':
        result=attach(args.campaign,survey=args.bundle,plan=args.plan,reference=args.reference_observation)
    elif args.campaign_action=='reconcile':
        result=reconcile(args.campaign,serial=args.serial,reference=args.reference_observation)
    else:result=execute(args.campaign,args.step,serial=args.serial)
    output=projection(result) if getattr(args,'summary',False) and result.get('kind')=='ogen-campaign-report' else result
    print(json.dumps(output,indent=2,ensure_ascii=False))
    return result
