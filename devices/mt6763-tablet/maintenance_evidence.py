"""Read-only qualification of observed rescue paths and fresh LK reserve."""
import re
import hashlib
from dataclasses import replace
from pathlib import Path

import qualification as q
import probe_power
import reference_evidence as ref
import reference_probe
import reference_charger
import rescue_observation
from device_support.safety import Binding, Evidence

# Original read-only confirmation contract, inspected before normalizing its
# evidence into unit-local qualification receipts. No historical record or
# physical timestamp is rewritten; only this exact reviewed revision replays.
REFERENCE_CONFIRMATION_CONTRACT = '3a608fb4148541dd355fc0505ebca678575daccfe30deeed350b58344fe23de0'
# Exact reviewed host revision before the installed-write timestamp fix. Its
# USB observer/confirmation code, firmware and electrical policy are unchanged.
# Replay only its raw physical observation; retain timestamps, failures and
# artifact digests. This cannot replay a fresh-power or native-image fact.
READBACK_PHASE_REPLAY_CONTRACT = '0d063f71a21bc63a11a1b84b5bc6da3d0d91678bf26d50c00a7e18bfca1a0f04'
# Reviewed revision before the public pixel-result V2 decoder and two added
# offline scene checks. Replay needs every other host source to remain exact;
# it cannot silently survive a later observer, policy or transport change.
PIXEL_REPORT_REPLAY_CONTRACT = '378d4a07f4ff25c2efe903f703b6e2e394dde1feb0a85d29f8fe29f9c3b80d09'
PIXEL_REPORT_COLLECTORS_SHA = '3a5c7ba8a9d437f4a8aa490a0b4ec6c83f29b6be94ea65e5af4de2d09304577e'
# This revision only separates a later transcription from the already executed
# Recovery observation. Reuse its physical report only while every collector,
# transport, restore implementation and board descriptor remains byte-exact.
TRANSCRIPTION_REPLAY_CONTRACT = '1981c6d500c6c95fced9c0d522a2031c0a5f7e7f9e4340b7790f8f106f55550d'
TRANSCRIPTION_COLLECTORS_SHA = '8a0ab2d41e3958c427102d55427fec9b7e569c8cfecc2bb21f449b1aacb5fca0'
MAX_DIRECTORY_ENTRIES = 256
# Evaluation needs the newest observation and its runner-up (to reject a tie),
# not a resident copy of the entire audit history. Every journal is still read
# and validated within the unchanged directory and 64 KiB file bounds.
SELECTORS = (
    ('operation.clear',lambda r:r.get('maintenance_action')=='refresh-fastboot'),
    ('rescue.physical',lambda r:r.get('maintenance_action')=='physical-rescue'),
    ('rescue.independent',lambda r:r.get('command')==['oem','reboot-recovery']),
)
MAX_RETAINED_JOURNALS = 2*len(SELECTORS)


def confirmation_matches(original,current):
    return (original.matches(current,'rollback') or
            (original.contract_sha256 in (REFERENCE_CONFIRMATION_CONTRACT,READBACK_PHASE_REPLAY_CONTRACT)
             or original.contract_sha256==PIXEL_REPORT_REPLAY_CONTRACT and pixel_report_collectors_unchanged()
             or original.contract_sha256==TRANSCRIPTION_REPLAY_CONTRACT and transcription_collectors_unchanged()) and
            replace(original,contract_sha256=current.contract_sha256).matches(current,'rollback'))


def transcription_collectors_unchanged():
    paths=sorted({*q.BOARD.glob('*.py'),*(q.ROOT/'devices/support').rglob('*.py'),
                  q.BOARD/'probe.json',q.BOARD/'device.json'}-{q.BOARD/'maintenance_evidence.py'})
    checksum=hashlib.sha256()
    for path in paths:
        checksum.update(str(path.relative_to(q.ROOT)).encode()+b'\0'
                        +q.digest(path,2*1024**2).encode()+b'\0')
    return checksum.hexdigest()==TRANSCRIPTION_COLLECTORS_SHA


def pixel_report_collectors_unchanged():
    excluded={q.BOARD/name for name in ('maintenance_evidence.py','native_scene_result.py',
                                       'native_scene_check.py','scanout_stream_check.py')}
    paths=sorted({*q.BOARD.glob('*.py'),*(q.ROOT/'devices/support').rglob('*.py'),
                  q.BOARD/'probe.json',q.BOARD/'device.json'}-excluded)
    checksum=hashlib.sha256()
    for path in paths:
        checksum.update(str(path.relative_to(q.ROOT)).encode()+b'\0'
                        +q.digest(path,2*1024**2).encode()+b'\0')
    return checksum.hexdigest()==PIXEL_REPORT_COLLECTORS_SHA


def records(root,unit):
    base=Path(root)/'state/devices'/q.DEVICE/'maintenance'/unit
    if not base.exists():return []
    q.local_path(root,str(base))
    retained={name:[] for name,_ in SELECTORS};count=0
    for path in base.iterdir():
        count+=1
        if count>MAX_DIRECTORY_ENTRIES:raise ValueError('Maintenance directory exceeds its entry bound')
        q.local_path(root,str(path),base)
        # The directory also holds named USB attachments. Only random-session
        # journals participate in chronological maintenance decisions.
        if not re.fullmatch('[0-9a-f]{32}\\.json',path.name):continue
        value=q.object_at(path)
        if (value.get('kind')!='ogen-reference-maintenance' or value.get('schema')!=1
                or value.get('unit_selector_sha256')!=unit):
            raise ValueError('Foreign maintenance record in selected unit history')
        item=(path,value,ref.timestamp(value.get('recorded_at')))
        for name,predicate in SELECTORS:
            if predicate(value):
                bucket=retained[name]
                bucket.append(item)
                bucket.sort(key=lambda entry:entry[2],reverse=True)
                del bucket[2:]
    # Retaining two per selector preserves latest()'s ambiguous-newest check.
    # In particular a newer uncertain/failed observation cannot reveal an old
    # success. Unselected and old journals above are validated, never deleted.
    return list({item[0]:item for bucket in retained.values() for item in bucket}.values())


def latest(records,predicate):
    found=[item for item in records if predicate(item[1])]
    if not found:return None
    found.sort(key=lambda item:item[2])
    if len(found)>1 and found[-2][2]==found[-1][2]:raise ValueError('Ambiguous maintenance order')
    return found[-1]


def returned(record,bound,journal):
    observed=record.get('return_observation',{})
    return (record.get('state')=='fastboot-return-observed'
            and record.get('unit_selector_sha256')==bound.unit_sha256
            and record.get('rollback_sha256')==bound.rollback_sha256
            and record.get('installation_journal')==str(journal)
            and record.get('partition_write_requested') is False
            and record.get('legacy_system_boot_requested') is False
            and observed.get('unit_selector_sha256')==bound.unit_sha256
            and observed.get('rollback_sha256')==bound.rollback_sha256
            and observed.get('partition_write_requested') is False
            and observed.get('legacy_system_boot_requested') is False
            and ref.timestamp(observed.get('recorded_at'))>=ref.timestamp(record.get('recorded_at')))


def voltage_consistent(voltage_mv,reference_uv=None):
    """Fresh reserve and reference stability are separate measured conditions.

    Recovery's three samples share a charging mode; their 100mV drift limit
    still applies. The later LK startup sample has another load/charge mode
    and the baseline may be up to 24h old. Its distance from that historical
    baseline is not a stability measurement. Require the unchanged 3.7V
    reserve and the resident driver's 4.25V ceiling instead. No permission to
    charge, claim of ADC calibration or renewal of a stale sample is granted.
    """
    if type(voltage_mv) is not int or not probe_power.MIN_PROBE_MV<=voltage_mv<=probe_power.SENSOR_PLAUSIBLE_MAX_MV:
        return False
    if reference_uv is None:
        return voltage_mv<=4200
    if (not isinstance(reference_uv,tuple) or len(reference_uv)!=2
            or any(type(v)is not int for v in reference_uv)):
        return False
    low,high=reference_uv
    drift=reference_charger.MAX_VOLTAGE_CHANGE_UV
    return (probe_power.MIN_PROBE_MV*1000<=low<=high<=probe_power.SENSOR_PLAUSIBLE_MAX_MV*1000
            and high-low<=drift and voltage_mv<=probe_power.MAX_RESIDENT_MV)


def fresh(record,bound,journal,voltage_reference_uv=None):
    if (not returned(record,bound,journal) or record.get('command')!=['reboot-bootloader']
            or not Binding(**record['binding']).matches(bound,'unit')):return False
    observed=record['return_observation'];power=observed.get('power',{})
    timeline=observed.get('usb_timeline')
    return (ref.timestamp(observed['recorded_at'])-ref.timestamp(record['recorded_at'])<=60
            and rescue_observation.timeline_valid(timeline,60_000)
            and record.get('usb_timeline')==timeline
            and power.get('freshness_basis')=='reference-restart-and-selected-usb-reenumeration'
            and power.get('fresh_measurement_confirmed') is True
            and power.get('maximum_sample_age_seconds')==60
            and power.get('source')=='fastboot-getvar'
            and power.get('voltage_semantics')=='cached-at-fastboot-initialization'
            and voltage_consistent(power.get('voltage_mv'),voltage_reference_uv)
            and power.get('reported_soc_ok') is True)


def physical(root,record,bound,journal):
    original=Binding(**record['binding'])
    confirmation=Binding(**record.get('confirmation_binding',record['binding']))
    if (not returned(record,bound,journal) or record.get('command')!=[]
            or record.get('procedure')!=rescue_observation.PROCEDURE
            or not confirmation_matches(confirmation,bound)
            or not rescue_observation.compatible_observer(original,confirmation)
            or not rescue_observation.timeline_valid(record.get('usb_timeline'),180_000)):
        return False
    if 'confirmation_binding' in record:
        captured=q.local_path(root,record['original_observation'])
        raw=q.object_at(captured)
        if (q.digest(captured,65536)!=record['original_observation_sha256']
                or any(raw.get(k)!=record.get(k) for k in ('session','binding','usb_timeline','procedure',
                        'reference_observation','reference_observation_sha256','unit_selector_sha256'))):
            return False
        topology=record.get('confirmation_topology',{})
        expected={k:v for k,v in record['usb_timeline']['events'][-1].items() if k!='elapsed_ms'}
        if (topology.get('physical_usb_port')!=record['usb_timeline']['physical_usb_port']
                or topology.get('events')!=[{'elapsed_ms':0,**expected}]):return False
    observed=record.get('physical_report',{})
    reference=q.local_path(root,record['reference_observation'])
    return (q.digest(reference,65536)==record['reference_observation_sha256']
            and observed.get('screen')=='fastboot-before-reconnect'
            and observed.get('source')=='operator-report'
            and observed.get('hardware_authenticated') is False
            and ref.timestamp(observed.get('recorded_at'))>=ref.timestamp(record['recorded_at']))


def independent(record,bound,journal,reference):
    if not returned(record,bound,journal):return False
    result=q.object_at(reference);started=ref.timestamp(q.object_at(reference.parent/'execution.json')['recorded_at'])
    return (record.get('command')==['oem','reboot-recovery']
            and record.get('original_recovery_sha256')==reference_probe.reference_package.RECOVERY_SHA
            and (record.get('contract') or {}).get('lk_sha256')==q.LK_SHA256
            # reference_evidence.validate() has already required the resolved
            # execution, nonce-bound full display, unit, package and BOOT hash.
            # Its physical observation is dated from execution, not from the
            # later manual transcription. Keep the execution inside this exact
            # completed roundtrip without re-dating either physical endpoint.
            and ref.timestamp(record['recorded_at'])<=started
            <=ref.timestamp(record['return_observation']['recorded_at'])
            and started<=ref.timestamp(result['recorded_at']))


def evaluate(root,bound,journal,reference=None,*,fresh_voltage_reference_uv=None):
    history=records(root,bound.unit_sha256)
    facts=[]
    verifiers=(lambda r:fresh(r,bound,journal,fresh_voltage_reference_uv),
               lambda r:physical(root,r,bound,journal),
               lambda r:reference is not None and independent(r,bound,journal,reference))
    for (name,predicate),verify in zip(SELECTORS,verifiers):
        item=latest(history,predicate)
        if item is None:continue
        path,record,observed_at=item
        # Old records may be retained without the new binding. They cannot be
        # promoted by copying the current revision into historical data.
        if name!='rescue.independent' and 'binding' not in record:continue
        session=record.get('session')
        if not isinstance(session,str) or not re.fullmatch('[0-9a-f]{32}',session):
            raise ValueError('Bounded maintenance session required')
        before=q.digest(path,65536);passed=verify(record)
        if before!=q.digest(path,65536):raise ValueError('Maintenance changed during evaluation')
        facts.append(Evidence(name,bound,passed,'hardware',observed_at,session,str(path),before))
    return tuple(facts)
