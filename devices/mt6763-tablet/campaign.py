"""T40 dossier adapter: replay public measurements and describe exact candidates.

Offline only. The normal owned-probe runner remains the sole trial authority.
Historical image results are never promoted to current-image qualification.
"""
from argparse import Namespace
from datetime import datetime, timezone
from pathlib import Path
import re
import sys

BOARD=Path(__file__).resolve().parent
for module_root in (BOARD,BOARD.parents[1]/'scripts'):
    if str(module_root) not in sys.path:sys.path.insert(0,str(module_root))

from device_support import lab_checks, lab_repository as repo, lab_usb
from device_support.catalog import load
import core_preview
import gpu_result
from observations import session_stages
import owned_probe
import native_scene_result
import charger_read_result
import power_read_result
import charge_trial_result
import runtime_trial_result

DEVICE='mt6763-tablet'
MEASUREMENTS=(
    ('gpu-identity','Identité matérielle GPU',(), 'identity_complete'),
    ('gpu-reset','Reset et capacités',('control_probe',),'closed_control_cycle'),
    ('gpu-control-irqs','Interruptions du contrôleur',('interrupt_probe',),'control_irq_delivery_and_restore_verified'),
    ('gpu-memory','Espace mémoire isolé et retrait',('memory_probe',),'empty_address_space_and_revocation_verified'),
    ('gpu-dma','Écritures GPU et cohérence mémoire',('dma_probe',),'dma_verified'),
    ('gpu-clear','Effacement et limites des surfaces',('tile_clear_probe',),'raster_boundaries_verified'),
    ('gpu-job-irqs','Interruptions des commandes',('job_interrupt_probe',),'cpu_delivery_and_route_verified'),
    ('gpu-mmu-faults','Défauts MMU et récupération',('mmu_fault_probe',),'recovery_after_faults_verified'),
    ('gpu-shaders','Exécution de shaders',('shader_probe',),'shader_execution_verified'),
    ('gpu-textures','Échantillonnage de textures',('shader_probe',),'texture_sampling_verified'),
    ('gpu-effects','Composition et flou',('shader_probe',),'compositor_effects_verified'),
    ('gpu-materials','Dégradés et réfraction',('shader_probe',),'glass_refraction_verified'),
    ('gpu-vertices','Sommets instanciés',('shader_probe',),'instanced_vertex_execution_verified'),
    ('gpu-raster','Sommets, tiler et pixels',('shader_probe',),'tiler_verified'),
    ('display-registers','Configuration héritée de l’écran (lecture seule)',('display_observation',),'complete'),
    ('display-irqs','Fins de trame et restitution OVL0',('display_interrupts',),'observed_frame_end_irqs_verified'),
    ('display-path','Adressage et synchronisation hérités (lecture seule)',('display_path',),'complete'),
    ('display-update','Sélection bornée du tampon et restauration',('display_update',),'buffer_switch_verified'),
    ('gpu-scanout','Pixels GPU et affichage public direct',('gpu_scanout',),'gpu_to_display_mapping_verified'),
    ('display-stream','Rotation continue et arrêt des tampons publics',('display_stream',),'public_stream_verified'),
    ('native-ogen-scenes','Scènes OGEN, révocations et restitution électrique',('native_scene',),'scene_campaign_verified'),
    ('native-charger-registers','Lecture native du chargeur et restitution du contrôleur',('charger_read',),'register_reads_verified'),
    ('native-runtime','Interface GPU, veille, recharge et fermeture intégrées',('runtime_trial',),'runtime_verified'),
    ('native-charge-control','Commande native de recharge surveillée',('charge_trial',),'control_verified'),
    ('native-power-sensors','Mesures natives ADC et jauge de courant',('power_read',),'measurements_verified'),
)
SHADER_KIND={1:'gpu-shaders',2:'gpu-textures',3:'gpu-effects',4:'gpu-materials',5:'gpu-vertices',6:'gpu-raster',7:'gpu-raster'}
ATTEMPT_FIELDS=('device','unit_selector_sha256','attempt_id','image','sha256',
                'diagnostic_session','usb_report')


def board_path(root,value):
    path=repo.local(root,value)
    if not path.is_relative_to(Path(root).resolve()/'state/devices'/DEVICE):
        raise ValueError('T40 evidence must remain in its device dossier')
    return path


def candidate(root,path,unit=None):
    path=board_path(root,path);plan=repo.object_at(root,path,65536)
    unit=repo.checksum(unit or plan.get('unit_selector_sha256'))
    kind=plan.get('probe')
    if (plan.get('schema')!=1 or plan.get('kind')!=owned_probe.KIND
            or plan.get('device')!=DEVICE or kind not in owned_probe.KINDS
            or plan.get('unit_selector_sha256')!=unit or plan.get('block_device_available')is not False
            or any(not isinstance(plan.get(key),str) for key in
                   ('image','checks','sha256','installation_journal','diagnostic_session'))
            or not isinstance(plan.get('rollback'),dict)):
        raise ValueError('A unit-bound registered T40 diagnostic plan is required')
    image=board_path(root,plan['image']);metadata_path=image.with_suffix('.json')
    _,_,meta=core_preview.validate(load(DEVICE),image)
    scope=owned_probe.capabilities(kind)
    if (meta.get('sha256')!=plan.get('sha256') or meta.get('diagnostic_session')!=plan.get('diagnostic_session')
            or meta.get('input_calibration_unit_sha256')!=unit
            or meta.get('auto_reset_seconds')!=plan.get('auto_reset_seconds')
            or meta.get('lab_usb_report')is not plan.get('lab_usb_report')
            or meta.get('lab_usb_short',False)is not plan.get('lab_usb_short',False)
            or any(plan.get(flag,False)is not scope[key] for key,flag in owned_probe.ACCESS_FLAGS.items())
            or any(meta.get(key+'_probe',False)is not scope[key] for key in owned_probe.ACCESS_FLAGS)):
        raise ValueError('Candidate scope or bytes differ from their native metadata')
    jpath=board_path(root,plan['installation_journal']);journal=journal_at(root,jpath,unit)
    if plan.get('rollback')!=journal.get('current_ogen_boot'):
        raise ValueError('Candidate does not retain the current reserved OGEN')
    rollback=board_path(root,plan['rollback']['image'])
    if repo.digest(rollback,repo.IMAGE_LIMIT)!=plan['rollback']['sha256']:
        raise ValueError('Candidate rollback bytes changed')
    args=Namespace(device=DEVICE,image=image,snapshot=board_path(root,journal['plan']['snapshot']),
                   bootloader_image=board_path(root,journal['plan']['bootloader']))
    checks=board_path(root,plan['checks'])
    try:
        lab_checks.require_checks(checks,args)
        check_status='current';reason=None
    except (ValueError,OSError) as error:
        check_status='requires-validation';reason=str(error)[:512]
    labels={'gpu_checkpoint':'dependency-snapshot','gpu_identity':'gpu-identity','gpu_reset':'gpu-reset',
            'gpu_irq':'gpu-control-irqs','gpu_memory':'gpu-memory','gpu_dma':'gpu-dma',
            'gpu_shader':'gpu-shaders','gpu_raster':'gpu-raster','gpu_vertex':'gpu-vertices',
            'gpu_sampled':'gpu-textures','gpu_effects':'gpu-effects','gpu_materials':'gpu-materials',
            'display_irq':'display-irqs','display_path':'display-path','display_update':'display-update','gpu_scanout':'gpu-scanout','display_stream':'display-stream','gpu_clear':'gpu-clear','gpu_fault':'gpu-mmu-faults','gpu_job_irq':'gpu-job-irqs',
            'native_scene':'native-ogen-scenes','charger_read':'native-charger-registers','power_read':'native-power-sensors','charge_trial':'native-charge-control','runtime_trial':'native-runtime'}
    return {'plan':repo.reference(root,path),'image':repo.reference(root,image,repo.IMAGE_LIMIT),
            'kind':kind,'unit':unit,'session':plan['diagnostic_session'],
            'duration_seconds':plan['auto_reset_seconds'],'checks_status':check_status,'checks_reason':reason,
            'measurements':[labels[k] for k,v in scope.items() if v]+(['display-registers'] if meta.get('scanout_observation')is True else []),
            'automatic_report':plan.get('lab_usb_report')is True,
            'verification':{'image':str(image),'snapshot':str(args.snapshot),
                            'bootloader_image':str(args.bootloader_image)},
            'journal':str(jpath),'rollback_image':str(rollback),
            'library_source':{'device':DEVICE,'variant':kind,'purpose':'diagnostic','unit_sha256':unit,
                              'image':repo.reference(root,image,repo.IMAGE_LIMIT),'metadata':meta,
                              'source':repo.reference(root,path),'os_version':None},
            'library_rollback':{'device':DEVICE,'variant':'reserved-rollback','purpose':'reserved-rollback',
                                'unit_sha256':unit,'image':repo.reference(root,rollback,repo.IMAGE_LIMIT),
                                'metadata':{'sha256':plan['rollback']['sha256'],
                                            'provenance':'owned-journal-reserved-return'},
                                'source':repo.reference(root,path),'os_version':None},
            'deployment_authorized':False}


def journal_at(root,path,unit):
    journal=repo.object_at(root,board_path(root,path))
    if (journal.get('schema')!=1 or journal.get('kind')!='ogen-native-installation'
            or journal.get('device')!=DEVICE or journal.get('unit_selector_sha256')!=unit
            or not isinstance(journal.get('owned_probe_history',[]),list)
            or len(journal.get('owned_probe_history',[]))>16):
        raise ValueError('Exact unit installation journal required')
    return journal


def replay_attempt(root,entry,unit):
    if entry.get('unit_selector_sha256')!=unit or entry.get('device')!=DEVICE:
        raise ValueError('Historical probe belongs to another unit')
    path=board_path(root,entry['usb_report']);report=repo.object_at(root,path,65536)
    if entry.get('report_ref') and repo.verify_reference(root,entry['report_ref'],65536)!=path:
        raise ValueError('Retained report path changed')
    if (report.get('attempt_id')!=entry.get('attempt_id') or not isinstance(entry.get('attempt_id'),str)
            or re.fullmatch('[a-f0-9]{32}',entry['attempt_id'])is None
            or report.get('image_sha256')!=entry.get('sha256')):
        raise ValueError('Historical report differs from the attempted image')
    image=board_path(root,entry['image'])
    if repo.digest(image,repo.IMAGE_LIMIT)!=entry['sha256']:
        raise ValueError('Historical executable is missing or changed')
    metadata=repo.object_at(root,image.with_suffix('.json'),65536)
    if (metadata.get('input_calibration_unit_sha256')!=unit
            or metadata.get('diagnostic_session')!=entry.get('diagnostic_session')
            or metadata.get('sha256')!=entry['sha256']):
        raise ValueError('Historical native image binding differs')
    captured=lab_usb.replay(report,entry['diagnostic_session'])
    _,stages,matched=session_stages([],captured['records'],entry['diagnostic_session'])
    # A real-scene image has its own capability and lifecycle envelope.
    # Its cold dependency snapshot is not an isolated legacy identity test.
    runtime_scope=metadata.get('runtime_trial_probe',False)
    scene_scope=metadata.get('native_scene_probe',False)
    charger_scope=metadata.get('charger_read_probe',False)
    charge_scope=metadata.get('charge_trial_probe',False)
    power_scope=metadata.get('power_read_probe',False)
    if type(charge_scope)is not bool or charge_scope and (not charger_scope or power_scope):
        raise ValueError('Charge control requires its separate checked scope')
    if type(power_scope)is not bool or power_scope and not charger_scope:
        raise ValueError('Power metrology requires its checked charger scope')
    if (type(scene_scope)is not bool or type(charger_scope)is not bool or scene_scope and charger_scope):
        raise ValueError('Historical report has ambiguous isolated scopes')
    if type(runtime_scope)is not bool or runtime_scope and (scene_scope or charger_scope):
        raise ValueError('Runtime trial cannot borrow other scopes')
    runtime=runtime_trial_result.summarize(stages,matched,captured['records']) if runtime_scope else None
    if runtime_scope and runtime is None:raise ValueError('Runtime report is incomplete')
    gpu=None if scene_scope or charger_scope or runtime_scope else gpu_result.summarize(stages,matched)
    native=None
    charger=None
    if scene_scope:
        native=native_scene_result.summarize(stages,matched)
        if native is None:raise ValueError('Native scene report is incomplete')
    if charger_scope:
        charger=charger_read_result.summarize(stages,matched)
        if charger is None:raise ValueError('Native charger report is incomplete')
    if gpu is None and native is None and charger is None and runtime is None:raise ValueError('No native measurements in this capture')
    gpu=gpu or {}
    power=power_read_result.summarize(stages,matched)if power_scope else None
    if power_scope and power is None:raise ValueError('Native metrology report is incomplete')
    charge=charge_trial_result.summarize(stages,matched)if charge_scope else None
    if charge_scope and charge is None:raise ValueError('Native charge-control report is incomplete')
    combined={'runtime_trial':runtime,'charge_trial':charge,**gpu,'native_scene':native,'charger_read':charger,'power_read':power}
    rows=[]
    shader=gpu.get('shader_probe') or {}
    shader_kind=SHADER_KIND.get(shader.get('result_version'))
    for name,title,keys,field in MEASUREMENTS:
        if not keys and not gpu:continue
        section=combined
        for key in keys:section=(section or {}).get(key)
        if section is None:continue
        if keys==('shader_probe',) and name not in ('gpu-shaders',shader_kind):continue
        if keys==('runtime_trial',):
            closed=runtime.get('retirement_verified')is True
        elif keys==('native_scene',):
            closed=native.get('recovery_verified')is True and native.get('power_and_rail_restored')is True
        elif keys==('charger_read',):
            closed=charger.get('controller_restored')is True and charger.get('clocks_unchanged')is True
        elif keys==('charge_trial',):
            closed=charge.get('disabled_preimages_restored')is True and charge.get('controller_restored')is True
        elif keys==('power_read',):
            closed=power.get('measurements_verified')is True
        else:
            closed=gpu.get('power_close_confirmed')is True and gpu.get('rail_restored_confirmed')is True
        passed=section.get(field)is True and closed
        rows.append({'id':name,'title':title,'status':'observed-pass' if passed else 'observed-failure',
                     'image_sha256':entry['sha256'],'session':entry['diagnostic_session'],
                     'attempt':entry['attempt_id'],'source':repo.reference(root,path),
                     'scope':'historical-public-diagnostic','current_image_qualified':False})
    return rows


def inspect(context,root):
    unit=context.get('unit');prepared=None;journal=None;issues=[];latest={}
    if context.get('plan'):
        prepared=candidate(root,context['plan'],unit);unit=prepared['unit']
    if unit is not None:repo.checksum(unit)
    path=context.get('journal') or (prepared or {}).get('journal')
    pending=False;maintenance=None;attempts=[];returned=False;retained=[]
    if path:
        journal=journal_at(root,path,unit)
        entries=list(journal.get('owned_probe_history',[]))
        current=journal.get('owned_probe',{})
        if current.get('attempt_id') and not any(e.get('attempt_id')==current['attempt_id'] for e in entries):
            entries.append(current)
        archive=context.get('attempts',[])
        if not isinstance(archive,list) or len(archive)>128:
            raise ValueError('Invalid retained attempt archive')
        merged={}
        for entry in [*archive,*entries]:
            if (not isinstance(entry,dict) or entry.get('device')!=DEVICE
                    or entry.get('unit_selector_sha256')!=unit
                    or not isinstance(entry.get('attempt_id'),str)
                    or re.fullmatch('[a-f0-9]{32}',entry['attempt_id'])is None):
                raise ValueError('Retained attempts must belong to the selected unit')
            item={key:entry.get(key) for key in ATTEMPT_FIELDS}
            old=merged.get(entry['attempt_id'])
            if old:
                immutable=[key for key in ATTEMPT_FIELDS if key!='usb_report']
                if (any(old[key]!=item[key] for key in immutable)
                        or old.get('usb_report') and old['usb_report']!=item['usb_report']):
                    raise ValueError('An existing hardware attempt cannot be reassigned')
            ref=(old or entry).get('report_ref')
            if ref:item['report_ref']=ref
            elif item.get('usb_report'):
                try:item['report_ref']=repo.reference(root,board_path(root,item['usb_report']),65536)
                except (ValueError,OSError):pass  # Replay below reports the exact missing/corrupt input.
            merged[item['attempt_id']]=item
        if len(merged)>128:raise ValueError('Retained attempt budget exhausted; keep existing campaign intact')
        retained=list(merged.values())
        for entry in retained:
            if entry.get('attempt_id'):attempts.append(entry['attempt_id'])
            if not entry.get('usb_report'):
                if entry.get('attempt_id'):issues.append({'code':'attempt-without-report','attempt':entry['attempt_id']})
                for row in latest.values():
                    row['status']='unresolved-newer-attempt'
                    row['superseded_by']=entry.get('attempt_id')
                continue
            try:
                for row in replay_attempt(root,entry,unit):latest[row['id']]=row
            except (ValueError,OSError,KeyError,TypeError) as error:
                issues.append({'code':'capture-replay-rejected','attempt':entry.get('attempt_id'),'reason':str(error)[:256]})
                # A malformed/newer capture never allows older successes to hide it.
                for row in latest.values():
                    row['status']='unresolved-newer-attempt'
                    row['superseded_by']=entry.get('attempt_id')
        pending=journal.get('boot_write_pending')is True or journal.get('usb_boot_policy',{}).get('pending')is True
        returned=(not pending and journal.get('phase')==owned_probe.HELD
                  and any(e.get('attempt_id')==current.get('attempt_id')
                          and e.get('bootloader_restore_acknowledged')is True
                          for e in entries))
        m=Path(root)/'state/devices'/DEVICE/'maintenance'/unit/'pending.json'
        if m.exists():maintenance=repo.reference(root,m)
    rows=[]
    for name,title,_,_ in MEASUREMENTS:
        rows.append(latest.get(name,{'id':name,'title':title,'status':'not-observed',
                                    'current_image_qualified':False}))
    scenes_passed=latest.get('native-ogen-scenes',{}).get('status')=='observed-pass'
    remaining=([
        {'id':'graphics.system-lifecycle','title':'Système complet : tactile, verrouillage, panne et arrêt GPU'}
    ]if scenes_passed else [
        {'id':'display.scanout','title':'Présentation synchronisée et retrait des surfaces'},
        {'id':'graphics.runtime','title':'Pilote persistant RenderDevice / Presenter et scènes OGEN'},
        {'id':'graphics.private-epochs','title':'Verrouillage, révocation et effacement des surfaces'}])
    remaining.extend([
        {'id':'power.native-charge','title':'Recharge native et protections avant installation permanente'},
        {'id':'boot.independent-rescue','title':'Maintenance et repli indépendant du système candidat'},
        {'id':'native.soak','title':'Qualification prolongée du système exact'}])
    return {'device':DEVICE,'unit':unit,'candidate':prepared,'measurements':rows,
            'issues':issues,'restoration_pending':pending,'maintenance_pending':maintenance,
            'observed_attempts':list(dict.fromkeys(attempts)),
            'retained_attempts':retained,
            'native_return_restored':returned,
            'rejected_before_dispatch':pre_dispatch_rejection(root,context.get('operation'),path,journal,prepared,attempts)
                if journal and prepared and returned and not pending and not maintenance else None,
            'restored_without_report':restored_without_report(root,context,path,journal,prepared,attempts)
                if journal and prepared and returned and not pending and context.get('recovery_reference') else None,
            'current_attempt':journal.get('owned_probe',{}).get('attempt_id') if journal else None,
            'journal_phase':journal.get('phase') if journal else None,
            'remaining_driver_work':remaining,
            'accelerated_ready':False,'deployment_authorized':False}


def restored_without_report(root,context,path,journal,prepared,attempts):
    """Ended failed call + new attempt + subsequent exact readback, no GPU grant.

    Lack of a report is unresolved measurement, never success. Reconciliation
    removes only the orchestration hold; new trials still need full admission.
    The caller checks the immutable child outcome while holding the unit lock.
    """
    import reference_evidence
    operation=context.get('operation')
    probe=journal.get('owned_probe',{})
    observation=probe.get('usb_observation',{})
    if (not isinstance(operation,dict) or operation.get('step')!='native'
            or operation.get('state')!='needs-reconciliation'
            or operation.get('error')!='CalledProcessError'
            or operation.get('candidate')!=prepared.get('plan')
            or journal.get('phase')!=owned_probe.HELD
            or journal.get('boot_write_pending')is not False
            or journal.get('usb_boot_policy',{}).get('pending')is True
            or probe.get('usb_report') or probe.get('diagnostic_session')!=prepared.get('session')
            or probe.get('sha256')!=prepared.get('image',{}).get('sha256')
            or observation.get('returned')is not True or observation.get('report_received')is not False
            or probe.get('rollback')!=journal.get('current_ogen_boot')):
        return None
    try:
        old=operation['previous_attempts'];attempt=probe['attempt_id']
        if (not isinstance(old,list) or len(old)!=len(set(old)) or attempt in old
                or set(attempts)-set(old)!={attempt} or not set(old)<=set(attempts)):
            return None
        parse=lambda value:datetime.fromisoformat(value.replace('Z','+00:00'))
        start,dispatch,end=(parse(operation[key]) for key in
                            ('started_at','native_call_started_at','finished_at'))
        restored=max(parse(e['at']) for e in journal.get('events',[]) if e.get('phase')=='owned_probe_restored')
        if not start<=dispatch<=restored<=end<=datetime.now(timezone.utc):return None
        reference=repo.reference(root,board_path(root,context['recovery_reference']))
        jref=repo.reference(root,board_path(root,str(path)),512*1024)
        bound=Namespace(unit_sha256=context['unit'],rollback_sha256=probe['rollback']['sha256'])
        checked=reference_evidence.validate(root,repo.verify_reference(root,reference),bound,
                    {**journal,'journal_path':str(board_path(root,str(path)))},short_usb_trial=True)
        if (checked['restore.rehearsed']is not True
                or repo.reference(root,str(path),512*1024)!=jref):return None
        return {'kind':'t40-failed-attempt-restored-readback','attempt':attempt,
                'journal':jref,'readback':reference,'session':prepared['session'],
                'image_sha256':probe['sha256'],'native_result_verified':False}
    except (ValueError,KeyError,TypeError,AttributeError,OSError):
        return None


def pre_dispatch_rejection(root,operation,path,journal,prepared,attempts):
    """Prove a terminated call never reached this BSP's durable write intent.

    start_impl fsyncs the device journal before a policy change or BOOT write;
    neither a missing report nor a restored phase alone supplies this proof.
    Older campaign calls lack the before-hash: accept only a journal whose last
    event AND filesystem modification predate the call, with identical attempts.
    No interrupted/live call, changed journal or partial policy is recoverable
    through this path. The caller additionally holds the USB lease and verifies
    the persisted child failure. This never grants admission or retries a call.
    """
    if (not isinstance(operation,dict) or operation.get('step')!='native'
            or operation.get('state')!='needs-reconciliation'
            or operation.get('error')!='CalledProcessError'
            or journal.get('boot_write_pending') is not False
            or journal.get('usb_boot_policy',{}).get('pending') is True
            or journal.get('phase')!=owned_probe.HELD):return None
    try:
        parse=lambda value:datetime.fromisoformat(value.replace('Z','+00:00'))
        start,dispatch,end=(parse(operation[key]) for key in
                            ('started_at','native_call_started_at','finished_at'))
        if not start<=dispatch<=end<=datetime.now(timezone.utc):return None
        old=operation['previous_attempts']
        if (not isinstance(old,list) or len(old)!=len(set(old)) or set(attempts)!=set(old)
                or journal.get('owned_probe',{}).get('attempt_id') not in old
                or journal.get('owned_probe',{}).get('diagnostic_session')==prepared['session']):return None
        journal_path=board_path(root,str(path));reference=repo.reference(root,journal_path,512*1024)
        before=operation.get('journal_before_dispatch')
        if before is not None:
            if before!=reference:return None
        else:
            events=journal.get('events')
            if not isinstance(events,list) or not events:return None
            dates=[parse(event['at']) for event in events]
            modified=datetime.fromtimestamp(journal_path.stat().st_mtime_ns/1_000_000_000,timezone.utc)
            if (any(date.tzinfo is None for date in dates) or dates!=sorted(dates)
                    or dates[-1]>modified or not modified<start):return None
        if repo.reference(root,journal_path,512*1024)!=reference:return None
        return {'kind':'t40-write-ahead-journal-not-reached','journal':reference,
                'attempts_unchanged':True,'candidate_session':prepared['session']}
    except (ValueError,KeyError,TypeError,AttributeError,OSError):
        return None
