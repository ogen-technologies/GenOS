"""Observe a physical boot-menu rescue without sending a reboot or firmware.

The host records departure/return of the selected USB port. The operator must
separately report FASTBOOT before reconnecting the cable. Topology alone cannot
establish that fact; an operator checkbox alone cannot establish unit identity.
"""
from dataclasses import asdict, replace
from datetime import datetime, timezone
import re
import hashlib
import secrets
import time
from pathlib import Path

import maintenance
import qualification as q
import reference_evidence
from device_support import lab_usb
from device_support.discovery.bundle import read
from device_support.operation import exclusive_usb
from device_support.safety import Binding

PROCEDURE = 't40-reference-menu-physical-fastboot-without-usb-v1'
SCREENS = ('fastboot-before-reconnect','not-fastboot','uncertain')
# Reviewed v1 observer before resumable read-only identity verification. Only
# this exact older host contract may be replayed, never an arbitrary revision.
# Its original binding stays intact; confirmation has a separate current one.
V1_OBSERVER_CONTRACT = 'ca4cb32d7194badcda5ff26e66010e1816299f8fd45375ea634f69cc40e162c3'


def compatible_observer(original,current):
    return (original.matches(current,'rollback') or
            original.contract_sha256 == V1_OBSERVER_CONTRACT and
            replace(original,contract_sha256=current.contract_sha256).matches(current,'rollback'))


def timeline_valid(value, maximum_ms):
    if (not isinstance(value,dict) or value.get('schema') != 1
            or type(value.get('dropped_events')) is not int or value['dropped_events'] != 0
            or value.get('provenance') != 'host-usb-topology'
            or not isinstance(value.get('events'),list) or not 3 <= len(value['events']) <= 32):
        return False
    timeline = lab_usb.PortTimeline(value['physical_usb_port'])
    previous = -1
    for event in value['events']:
        if not isinstance(event,dict):return False
        elapsed = event.get('elapsed_ms')
        if type(elapsed) is not int or not previous <= elapsed <= maximum_ms:return False
        previous = elapsed
        if event.get('state') not in ('attached','absent','incomplete','unreadable'):return False
        if event['state'] == 'attached' and any(not isinstance(event.get(k),str) or not re.fullmatch(pattern,event[k])
                for k,pattern in (('idVendor','[0-9a-f]{4}'),('idProduct','[0-9a-f]{4}'),('devnum','[0-9]{1,3}'))):
            return False
    if value['events'][0]['elapsed_ms'] != 0:return False
    timeline.events=value['events']
    return timeline.reenumerated('0e8d','201c')


def context(serial,journal):
    j,rollback=maintenance.reservation(serial,journal)
    _,_,firmware,source=q.contract()
    bound=Binding(q.DEVICE,j.data['unit_selector_sha256'],firmware,source,rollback['sha256'],rollback['sha256'])
    directory=maintenance.install.port.ROOT/'state/devices'/q.DEVICE/'maintenance'/bound.unit_sha256
    directory.mkdir(mode=0o700,parents=True,exist_ok=True)
    return j,bound,directory/'pending.json'


@exclusive_usb(root=lambda:maintenance.install.port.ROOT,purpose='installation')
def watch(serial,journal,reference):
    j,bound,pending=context(serial,journal)
    if pending.exists() or pending.is_symlink():raise ValueError('Resolve pending maintenance first')
    root=maintenance.install.port.ROOT
    reference=q.local_path(root,str(Path(reference).absolute()))
    facts=reference_evidence.validate(root,reference,bound,{**j.data,'journal_path':str(j.path)},
                                      reference_baseline_only=True)
    if (not facts['power.baseline'] or not facts['restore.rehearsed']
            or not 0 <= time.time()-facts['observed_at'] <= 86400):
        raise ValueError('Measured reference charge and restored OGEN required before physical rescue rehearsal')
    j,transport,record=maintenance.inspect_connected(serial,journal)
    if record['power'].get('probe_admitted') is not True:
        raise ValueError('Insufficient reported reserve for a physical restart rehearsal')
    port=lab_usb.selected_port(serial);timeline=lab_usb.PortTimeline(port);timeline.sample(0)
    if (timeline.last or {}).get('idVendor') != '0e8d' or timeline.last.get('idProduct') != '201c':
        raise ValueError('Selected Fastboot must be present before observation')
    record.update(command=[],maintenance_action='physical-rescue',procedure=PROCEDURE,
                  state='observing-physical-rescue',session=secrets.token_hex(16),binding=asdict(bound),
                  installation_journal=str(j.path),reference_observation=str(reference),
                  reference_observation_sha256=q.digest(reference,65536),usb_timeline=timeline.result())
    maintenance.install.save(pending,record)
    started=time.monotonic()
    print('PHYSICAL_RESCUE_OBSERVER_READY — no host reboot or write; observing selected USB port',flush=True)
    try:
        while time.monotonic()-started < 180:
            if timeline.sample(int((time.monotonic()-started)*1000)):
                record['usb_timeline']=timeline.result();maintenance.install.save(pending,record)
            if timeline.reenumerated('0e8d','201c'):
                if lab_usb.selected_port(serial) != port:raise ValueError('Selected unit changed ports')
                arrived=dict(timeline.last)
                _,_,observed=maintenance.inspect_connected(serial,journal)
                timeline.sample(int((time.monotonic()-started)*1000))
                if timeline.last != arrived:raise ValueError('USB changed during selected-unit verification')
                record.update(state='awaiting-physical-report',usb_timeline=timeline.result(),
                              return_observation=observed)
                maintenance.install.save(pending,record)
                return pending
            time.sleep(0.1)
        raise RuntimeError('Physical return not observed in 180 seconds; no automatic retry')
    except BaseException as error:
        record.update(state='physical-observation-uncertain',usb_timeline=timeline.result(),
                      error=maintenance.owned_probe.failure('physical-rescue-observation',error))
        maintenance.install.save(pending,record)
        raise


@exclusive_usb(root=lambda:maintenance.install.port.ROOT,purpose='installation')
def confirm(serial,journal,screen):
    if screen not in SCREENS:raise ValueError('Explicit physical-screen observation required')
    j,bound,pending=context(serial,journal)
    original_raw=read(pending,65536)
    record=q.object_at(pending)
    if (record.get('maintenance_action') != 'physical-rescue' or record.get('command') != []
            or record.get('procedure') != PROCEDURE or record.get('installation_journal') != str(j.path)
            or record.get('unit_selector_sha256') != bound.unit_sha256
            or not compatible_observer(Binding(**record['binding']),bound)
            or record.get('state') not in ('awaiting-physical-report','physical-observation-uncertain')):
        raise ValueError('Matching pending physical observation required')
    if screen == 'fastboot-before-reconnect':
        if not timeline_valid(record.get('usb_timeline'),180_000):
            raise ValueError('Physical report cannot replace missing host return evidence')
        if record['state']=='physical-observation-uncertain' and (
                record.get('error',{}).get('type')!='FastbootError'
                or record['error'].get('operation')!='physical-rescue-observation'):
            raise ValueError('Only interrupted read-only Fastboot identification may resume')
    port=record['usb_timeline']['physical_usb_port']
    current=lab_usb.PortTimeline(port);current.sample(0)
    # Never attach a delayed read to a different enumeration of the same unit.
    if screen=='fastboot-before-reconnect':
        previous={k:v for k,v in record['usb_timeline']['events'][-1].items() if k!='elapsed_ms'}
        if current.last != previous:raise ValueError('Observed Fastboot enumeration changed before confirmation')
    _,_,observed=maintenance.inspect_connected(serial,journal)
    current.sample(1)
    if lab_usb.selected_port(serial) != port or len(current.events)!=1:
        raise ValueError('Selected Fastboot moved from the observed port')
    raw_directory=pending.parent/'raw';raw_directory.mkdir(mode=0o700,exist_ok=True)
    raw_path=raw_directory/(record['session']+'.json')
    if raw_path.exists():
        if read(raw_path,65536)!=original_raw:raise ValueError('Earlier physical observer differs')
    else:
        # Durable unmodified observation before the later confirmation. It
        # retains the old source binding and any failed identity-read reply.
        maintenance.install.save(raw_path,record)
    if q.digest(raw_path,65536)!=hashlib.sha256(original_raw).hexdigest():
        raise ValueError('Original observer bytes were not preserved exactly')
    if read(pending,65536)!=original_raw:raise ValueError('Physical observation changed during confirmation')
    record.update(confirmation_binding=asdict(bound),confirmation_topology=current.result(),
                  original_observation=str(raw_path),original_observation_sha256=q.digest(raw_path,65536))
    record['physical_report']={'screen':screen,'recorded_at':datetime.now(timezone.utc).isoformat(),
                               'source':'operator-report','hardware_authenticated':False}
    maintenance.install.save(pending,record)
    return maintenance.archive(pending,read(pending,65536),record,observed)
