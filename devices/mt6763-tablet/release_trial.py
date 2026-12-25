"""Complete owned-volume release qualification, using one frozen executable.

Offline preparation only. Physical runs reuse owned_probe's one durable BOOT
transaction, admission, scoped USB lease and exact OGEN restoration.
"""
import hashlib
import json
import os
from pathlib import Path

import installation_check
import installation_image
import core_preview
import port
from device_support import supervised_image as supervised
from device_support.boot_image import parse_header
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.probe_image import assemble, decode_kernel
from storage_fixture import save

MODES = {'system-soak':'qualification', 'system-boot-fault':'boot-fault', 'system-closure':'closure'}


def payload(image):
    data=read(Path(image),32*1024**2)
    component=parse_header(data[:1660],len(data))['components']['kernel']
    raw,dtb=decode_kernel(data[component['offset']:component['offset']+component['bytes']],core_preview.contract())
    return data,raw,dtb


def checked_policy(image, mode):
    image=Path(image)
    _,raw,_=payload(image)
    meta=json.loads(read(image.with_suffix('.json'),16384))
    offset=supervised.elf_policy(image.with_suffix('.elf'),raw,core_preview.contract().load_address)
    if (meta.get('release_policy_offset')!=offset or meta.get('release_policy_mode')!=mode
            or raw[offset:offset+64]!=supervised.policy(mode)):
        raise ValueError('Release launch data or ELF binding changed')
    detail={'mode':mode,'launch_policy_offset':offset,'policy_bytes':64,
            'elf_sha256':hashlib.sha256(read(image.with_suffix('.elf'),32*1024**2)).hexdigest(),
            'boot_limit_seconds':supervised.LIMITS[mode],
            'hardware_tested':False,'installation_admitted':False}
    if mode!='permanent':
        target=image.parent/'ogen.img'
        _,permanent,_=payload(target)
        detail['pair']=supervised.pair(permanent,raw,offset,mode)
        permanent_meta=json.loads(read(target.with_suffix('.json'),16384))
        if (hashlib.sha256(read(target,32*1024**2)).hexdigest()!=meta.get('release_target_sha256')
                or permanent_meta.get('release_policy_mode')!='permanent'
                or any(meta.get(k)!=permanent_meta.get(k) for k in
                       ('native_source_binding','ownership','ownership_descriptor_sha256',
                        'release_elf_sha256','diagnostic_session','input_calibration_unit_sha256'))):
            raise ValueError('Qualification and permanent identity differ')
    return detail


def prepare(serial,journal,calibration,output=None):
    import native_update
    permanent_plan=native_update.prepare(serial,journal,calibration,output,graphics='native')
    return derive(serial,journal,permanent_plan)


def derive(serial,journal,permanent_plan):
    """Derive boot policies from one fully checked frozen executable, no rebuild."""
    import owned_probe
    original=json.loads(read(permanent_plan,65536))
    source=Path(original['image'])
    j,rollback=owned_probe.current(serial,journal,preparation=True)
    installation_check.require_receipt(Path(original['checks']),source,Path(j.data['plan']['snapshot']),Path(j.data['plan']['bootloader']))
    meta=installation_image.validate(load('mt6763-tablet'),source)[2]
    data,raw,dtb=payload(source)
    plans=[]
    for kind,mode in MODES.items():
        target=source.parent/(mode+'.img')
        modified=supervised.switch(raw,meta['release_policy_offset'],'permanent',mode)
        supervised.pair(raw,modified,meta['release_policy_offset'],mode)
        binary=assemble(modified,dtb,data[:2048],core_preview.contract())
        with target.open('xb') as stream:stream.write(binary)
        os.link(source.with_suffix('.elf'),target.with_suffix('.elf'))
        value={**meta,'sha256':hashlib.sha256(binary).hexdigest(),'bytes':len(binary),
               'native_payload_sha256':hashlib.sha256(modified).hexdigest(),
               'persistent_installation':False,'auto_reset_seconds':supervised.LIMITS[mode],
               'release_policy_mode':mode,'release_target_sha256':original['sha256']}
        save(target.with_suffix('.json'),value)
        checks=target.with_suffix('.checks.json')
        installation_check.run(target,Path(j.data['plan']['snapshot']),Path(j.data['plan']['bootloader']),checks,launch_mode=mode)
        plan={'schema':1,'kind':owned_probe.KIND,'device':'mt6763-tablet','probe':kind,
              'unit_selector_sha256':j.data['unit_selector_sha256'],'installation_journal':str(j.path),
              'rollback':rollback,'image':str(target),'checks':str(checks),'sha256':value['sha256'],
              'diagnostic_session':meta['diagnostic_session'],'auto_reset_seconds':value['auto_reset_seconds'],
              'block_device_available':True,'system_volume_owned':True,'lab_usb_report':True,
              'lab_usb_short':False,'release_target_image':str(source),
              'release_target_sha256':original['sha256'],
              'passive_recovery_only':mode=='boot-fault',
              **{flag:owned_probe.capabilities(kind)[key] for key,flag in owned_probe.ACCESS_FLAGS.items()}}
        path=target.with_suffix('.plan.json');save(path,plan);plans.append(path)
    return plans[0]


def validate_scope(plan,meta,returned,unit):
    from update_qualification import exact_fields
    mode=MODES.get(plan.get('probe'))
    if mode is None:raise ValueError('Reviewed complete-release trial required')
    exact_fields(plan,{'schema':1,'kind':'ogen-owned-system-probe','device':'mt6763-tablet',
        'unit_selector_sha256':unit,'block_device_available':True,'system_volume_owned':True,
        'lab_usb_report':True,'lab_usb_short':False,'passive_recovery_only':mode=='boot-fault',
        'auto_reset_seconds':supervised.LIMITS[mode]},'Complete-release plan scope changed')
    exact_fields(meta,{'release_qualification_capable':True,'release_policy_mode':mode,
        'installation_mode':'standalone','system_volume_owned':True,'persistent_installation':False,
        'native_graphics_enabled':True,'resident_charge_enabled':True,'recovery_guard_enabled':True,
        'input_calibration_unit_sha256':unit,'auto_reset_seconds':plan['auto_reset_seconds'],
        'lab_usb_report':False,'runtime_trial_probe':False,'recovery_trial_probe':False,
        'release_target_sha256':plan['release_target_sha256'],'sha256':plan['sha256'],
        'diagnostic_session':plan['diagnostic_session']},'Complete release metadata changed')
    for name in ('ownership','ownership_descriptor_sha256'):
        if not meta.get(name) or meta.get(name)!=returned.get(name):
            raise ValueError('Complete-release trial changed existing volume ownership')
    if Path(plan['release_target_image'])!=Path(plan['image']).parent/'ogen.img':
        raise ValueError('Frozen permanent counterpart must share the trial directory')


def candidate(serial,journal,path,kind):
    import owned_probe
    j,rollback=owned_probe.current(serial,journal)
    plan=json.loads(read(Path(path),65536))
    if (kind not in MODES or plan.get('probe')!=kind or plan.get('rollback')!=rollback
            or plan.get('installation_journal')!=str(j.path)):
        raise ValueError('Complete-release plan or rollback differs')
    image=Path(plan['image'])
    _,_,meta=installation_image.validate(load('mt6763-tablet'),image,launch_mode=MODES[kind])
    returned=json.loads(read(Path(rollback['image']).with_suffix('.json'),16384))
    validate_scope(plan,meta,returned,j.data['unit_selector_sha256'])
    if any(plan.get(flag,False)is not owned_probe.capabilities(kind)[key]
           for key,flag in owned_probe.ACCESS_FLAGS.items()):
        raise ValueError('Complete-release capability declaration changed')
    installation_check.require_receipt(Path(plan['checks']),image,Path(j.data['plan']['snapshot']),Path(j.data['plan']['bootloader']))
    checked_policy(image,MODES[kind])
    return j,plan
