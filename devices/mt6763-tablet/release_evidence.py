"""Replay measured release episodes; never promote a merely similar binary."""
from datetime import datetime, timezone
from pathlib import Path
import secrets

import qualification as q
import release_trial
import recovery_trial_result
import runtime_trial_result
from observations import session_stages
from reference_evidence import timestamp
from device_support import lab_repository as repository, lab_usb
from device_support.safety import Evidence

SOAK_FACTS=('power.native-charge','power.protection','power.lifecycle',
            'rescue.from-ogen','native.soak')


def replay(root,probe,unit,port):
    mode=release_trial.MODES.get(probe.get('probe'))
    if mode is None or probe.get('unit_selector_sha256')!=unit or probe.get('bootloader_launch_acknowledged')is not True:
        raise ValueError('Exact acknowledged complete-release launch required')
    image=q.local_path(root,probe['image'])
    if q.digest(image,32*1024**2)!=probe['sha256']:
        raise ValueError('Measured release bytes changed')
    meta=q.object_at(image.with_suffix('.json'))
    target=image.parent/'ogen.img'
    if (q.digest(target,32*1024**2)!=probe['release_target_sha256']
            or meta.get('input_calibration_unit_sha256')!=unit):
        raise ValueError('Measured release counterpart or unit changed')
    release_trial.checked_policy(image,mode)
    attempt=probe['attempt_id'];session=probe['diagnostic_session']
    fields={'attempt_id':attempt,'diagnostic_session':session,
            'image_sha256':probe['sha256'],'physical_usb_port':port}
    refs={'return':probe.get('usb_observation',{}).get('recovery_return')}
    returned_path=repository.verify_reference(root,refs['return'],65536)
    if returned_path!=image.parent/(attempt+'-recovery-return.json'):
        raise ValueError('Passive return reassigned to another attempt')
    returned=q.object_at(returned_path)
    if (any(returned.get(k)!=v for k,v in fields.items())
            or returned.get('host_reset_commands_after_launch')is not False
            or returned.get('usb_run_observation',{}).get('returned')is not False
            or not recovery_trial_result.recovery_interface(returned.get('return_connection'),unit,port)):
        raise ValueError('Selected passive Recovery return not verified')
    elapsed=returned.get('elapsed_ms')
    runtime=None
    if mode=='qualification':
        refs['capture']=probe.get('usb_capture_ref')
        path=repository.verify_reference(root,refs['capture'],32768)
        if path!=image.parent/(attempt+'-usb-capture.json'):
            raise ValueError('Public report reassigned to another attempt')
        capture=q.object_at(path,32768)
        if any(capture.get(k)!=v for k,v in fields.items()):
            raise ValueError('Measured public report identity changed')
        raw=lab_usb.decode_capture(capture,session)
        _,stages,matched=session_stages([],raw['records'],session)
        runtime=runtime_trial_result.summarize(stages,matched,raw['records'])
        observed=recovery_trial_result.result(stages,matched,runtime,returned['return_connection'],
            unit,port,elapsed,extended=True)
        expected=meta['ownership']
        if (observed['original_serial_adb_return_observed']is not True or not runtime.get('extended')
                or stages.get(0x1a1)!=(expected['data_first'],expected['data_sectors'])):
            raise ValueError('Complete release, owned storage and prolonged episode did not verify')
    elif type(elapsed)is not int or not 0<elapsed<=180_000:
        raise ValueError('Early boot Recovery return lies outside its observation bound')
    return {'fields':fields,'evidence':refs,'observed_at':timestamp(returned['recorded_at']),
            'runtime':runtime,'mode':mode,'target_sha256':probe['release_target_sha256']}


def confirm(serial,journal,session,observation,*,visual=None):
    import hashlib
    import owned_probe
    # Use the established repository root rather than a caller-provided path.
    root=owned_probe.install.port.ROOT
    probe=journal.data.get('owned_probe',{})
    if (probe.get('probe')=='system-soak' and visual not in ('stable','flicker','unobserved')
            or probe.get('probe')=='system-boot-fault' and visual is not None):
        raise ValueError('Explicit complete-release display observation required')
    if (journal.data.get('phase')not in owned_probe.PENDING|{owned_probe.HELD}
            or session!=probe.get('diagnostic_session') or observation not in recovery_trial_result.OBSERVATIONS):
        raise ValueError('Explicit observation of the current release return required')
    result=replay(root,probe,hashlib.sha256(serial.encode()).hexdigest(),journal.data.get('probe_usb_port'))
    record={'schema':1,'kind':'ogen-complete-release-recovery-confirmation',
        **result['fields'],'evidence':result['evidence'],'mode':result['mode'],
        'release_target_sha256':result['target_sha256'],'observation':observation,
        'visual_observation':visual,
        'confirmed_at':datetime.now(timezone.utc).isoformat(),'observed_at':result['observed_at'],
        'hardware_authenticated':False,'installation_admitted':False,
        'scope':'frozen-release-executable-and-reviewed-immutable-launch-policy'}
    target=Path(probe['image']).parent/(probe['attempt_id']+'-release-confirmation-'+secrets.token_hex(8)+'.json')
    repository.save(root,target,record)
    updated={**probe,'release_confirmation':repository.reference(root,target,65536)}
    history=[updated if p.get('attempt_id')==probe['attempt_id'] else p for p in journal.data.get('owned_probe_history',[])]
    journal.event(journal.data['phase'],owned_probe=updated,owned_probe_history=history)
    return record


def evaluate(root,bound,record):
    plan=q.object_at(q.local_path(root,record['plan']))
    image=q.local_path(root,plan['image'])
    meta=q.object_at(image.with_suffix('.json'))
    if meta.get('release_qualification_capable')is not True:return ()
    release_trial.checked_policy(image,'permanent')
    # Permanent mode has bounded resources and an inactive diagnostic. The
    # execution entry still requires permanent admission; no trial executor
    # accepts this mode as an indefinite write-trial.
    facts=[Evidence('probe.contained',bound,True,'host',record['observed_at'],
                    record['session'],str(image),bound.image_sha256)]
    journal=q.object_at(q.local_path(root,record['journal']),512*1024)
    probes=list(journal.get('owned_probe_history',[]))
    current=journal.get('owned_probe',{})
    if current:
        probes=[p for p in probes if p.get('attempt_id')!=current.get('attempt_id')]+[current]
    selected={}
    for probe in probes:
        if probe.get('probe')in ('system-soak','system-boot-fault') and probe.get('release_target_sha256')==bound.image_sha256:
            selected[probe['probe']]=probe
    verified={}
    for kind,probe in selected.items():
        measured=replay(root,probe,bound.unit_sha256,journal.get('probe_usb_port'))
        reference=probe.get('release_confirmation')
        if not reference:continue
        path=repository.verify_reference(root,reference,65536)
        confirmation=q.object_at(path)
        expected={'schema':1,'kind':'ogen-complete-release-recovery-confirmation',
                  **measured['fields'],'evidence':measured['evidence'],'mode':measured['mode'],
                  'release_target_sha256':bound.image_sha256,'observed_at':measured['observed_at']}
        if any(confirmation.get(k)!=v for k,v in expected.items()):
            raise ValueError('Release observation or measured identity changed')
        if confirmation.get('observation')!='recovery-without-intervention':continue
        measured['visual_observation']=confirmation.get('visual_observation')
        verified[kind]=measured
    soak=verified.get('system-soak')
    if soak:
        for name in SOAK_FACTS:
            facts.append(Evidence(name,bound,name!='native.soak' or soak.get('visual_observation')=='stable','hardware',soak['observed_at'],
                                  selected['system-soak']['diagnostic_session'],str(image),bound.image_sha256))
        facts.append(Evidence('security.recovery',bound,True,'host',soak['observed_at'],
                              selected['system-soak']['diagnostic_session'],str(image),bound.image_sha256))
    fault=verified.get('system-boot-fault')
    if soak and fault:
        facts.append(Evidence('boot.fallback',bound,True,'hardware',fault['observed_at'],
                              selected['system-boot-fault']['diagnostic_session'],str(image),bound.image_sha256))
    return tuple(facts)
