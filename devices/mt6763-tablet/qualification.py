"""Local T40 trial and update qualification. No USB or reusable flash permit.

The collector reuses the existing probe or update validator. Evaluation reopens the exact
inputs and accepted offline checks; neither a success flag nor a write ACK is
evidence of charging, physical rescue, restored readback or a working GPU.
"""
from argparse import Namespace
from dataclasses import asdict
from dataclasses import replace
import hashlib
import json
from pathlib import Path
import re
import secrets
import sys
import time

BOARD = Path(__file__).resolve().parent
ROOT = BOARD.parents[1]
if str(BOARD) not in sys.path:
    # The registered evaluator is loaded by file path, outside the board CLI.
    # Resolve its reviewed sibling modules from this fixed directory only.
    sys.path.insert(0,str(BOARD))
if str(ROOT / 'scripts') not in sys.path:
    sys.path.insert(0, str(ROOT / 'scripts'))
from device_support import lab_checks
from device_support.discovery.bundle import read
from device_support.lab_safety import digest
from device_support.safety import Binding, Evidence, Qualification
from device_support.fastboot import FastbootError, hexadecimal

DEVICE = 'mt6763-tablet'
KIND = 'ogen-t40-local-qualification'
LK_SHA256 = 'bd3fef353f8114362427b82586079ccaabf1b2abe286dfa08f48bf8330c8415e'
RUNTIME_DTB_SHA256 = 'af4edd0a7c70d964deb74035a4cbcefb1ca4d2603b68af5436d8feddedb81d1a'
FACTS = ('originals.readable', 'probe.contained', 'rollback.compatible',
         'storage.boundaries', 'host.interruption')
UPDATE_KIND = 'ogen-native-boot-update-plan'
UPDATE_FACTS = ('originals.readable', 'rollback.compatible',
                'storage.boundaries', 'host.interruption', 'storage.power-loss')


def contract():
    profile = json.loads(read(BOARD / 'probe.json', 16384))
    firmware = {'boot': profile['stock_boot_sha256'],
                'recovery': profile['recovery_trial']['stock_sha256'],
                'lk': LK_SHA256, 'runtime.dtb': RUNTIME_DTB_SHA256}
    # Include collectors, policy and recovery code. Image checks independently
    # bind native sources/ELF. A UI-only edit need not change unit-level facts.
    sources = sorted({*BOARD.glob('*.py'), *(ROOT / 'devices/support').rglob('*.py'),
                      BOARD / 'probe.json', BOARD / 'device.json'})
    value = hashlib.sha256()
    for path in sources:
        value.update(str(path.relative_to(ROOT)).encode() + b'\0'
                     + digest(path, 2*1024**2).encode() + b'\0')
    firmware_sha = hashlib.sha256(json.dumps(firmware, sort_keys=True).encode()).hexdigest()
    return profile, firmware, firmware_sha, value.hexdigest()


def binding(request):
    _, _, firmware, source = contract()
    return Binding(DEVICE, request.unit_sha256, firmware, source,
                   digest(request.image, 128*1024**2),
                   digest(request.rollback, 128*1024**2) if request.rollback else None)


def local_path(root, value, base=None):
    if not isinstance(value, str):
        raise ValueError('Local evidence path required')
    path = Path(value)
    if not path.is_absolute():
        path = root / path
    allowed = base or root / 'state/devices' / DEVICE
    if not path.is_relative_to(allowed) or path.resolve() != path:
        raise ValueError('Canonical board-local evidence path required')
    return path


def receipt_path(root, bound):
    return (root / 'state/devices' / DEVICE / 'qualification' / bound.unit_sha256
            / (bound.image_sha256 + '-' + (bound.rollback_sha256 or 'none') + '.json'))


def identity_path(root, unit):
    return root / 'state/devices' / DEVICE / 'qualification' / unit / 'identity.json'


def validate_identity(record, bound):
    profile, _, _, _ = contract()
    if (record.get('schema') != 1 or record.get('kind') != 'ogen-t40-fastboot-identity'
            or not Binding(**record['binding']).matches(bound, 'unit')
            or record.get('completed') is not True
            or record.get('hardware_authenticated') is not False
            or not isinstance(record.get('usb_port'), str)
            or not re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}', record['usb_port'])
            or record.get('usb_ids') != ['0e8d', '201c']):
        raise ValueError('Complete selected-unit USB identity required')
    raw = record['getvars']
    if (not isinstance(raw, dict) or set(raw) != {'version-bootloader', 'unlocked',
                'partition-size:boot', 'partition-size:recovery', 'max-download-size'}
            or any(not isinstance(v, str) or len(v) > 160 for v in raw.values())
            or raw['version-bootloader'] != profile['bootloader_version']
            or raw['unlocked'] not in ('yes', 'true')
            or hexadecimal(raw['partition-size:boot']) != profile['boot_partition_bytes']
            or hexadecimal(raw['partition-size:recovery']) != profile['recovery_trial']['partition_bytes']
            or hexadecimal(raw['max-download-size']) != profile['maximum_transfer_bytes']):
        raise ValueError('Observed bootloader or partition identity differs')


def object_at(path, maximum=65536):
    value = json.loads(read(path, maximum))
    if not isinstance(value, dict):
        raise ValueError('Evidence object required')
    return value


def trial_scope(plan, meta, record, bound):
    for key, value in {'sha256': bound.image_sha256, 'persistent_installation': False,
                       'system_volume_owned': False, 'storage_info_probe': False,
                       'storage_layout_probe': False, 'storage_write_probe': False,
                       'storage_volume_probe': False, 'normal_boot_probe': True,
                       'return_to_fastboot': plan.get('probe') != 'runtime-recovery', 'gpu_dependency_probe': plan.get('probe') not in ('native-scene','charger-read','power-read','charge-trial','runtime-trial','runtime-recovery'),
                       'input_calibration_unit_sha256': bound.unit_sha256,
                       'diagnostic_session': record['session']}.items():
        if type(meta.get(key)) is not type(value) or meta[key] != value:
            raise ValueError('Diagnostic storage or lifetime scope changed')
    charger = plan.get('probe') in ('charger-read','power-read','charge-trial')
    charge = plan.get('probe') == 'charge-trial'
    if meta.get('charge_trial_probe',False)is not charge or plan.get('charge_trial_access',False)is not charge:
        raise ValueError('Charge control write qualification scope differs')
    power = plan.get('probe') == 'power-read'
    if meta.get('power_read_probe',False)is not power or plan.get('power_read_access',False)is not power:
        raise ValueError('Power metrology qualification scope differs')
    if (meta.get('charger_read_probe',False)is not charger
            or plan.get('charger_read_access',False)is not charger
            or charger and (meta.get('lab_usb_report')is not True or meta.get('lab_usb_short')is not True)):
        raise ValueError('Charger read qualification scope differs')
    runtime = plan.get('probe') in ('runtime-trial','runtime-recovery')
    recovery = plan.get('probe') == 'runtime-recovery'
    if (meta.get('recovery_trial_probe',False) is not recovery
            or plan.get('recovery_trial_access',False) is not recovery):
        raise ValueError('Watchdog fault injection scope differs')
    if (meta.get('runtime_trial_probe',False) is not runtime
            or plan.get('runtime_trial_access',False) is not runtime
            or runtime and (meta.get('auto_reset_seconds') != (65 if recovery else 45) or meta.get('lab_usb_report') is not True
                            or meta.get('resident_charge_enabled') is not True)):
        raise ValueError('Runtime qualification scope differs')
    scene = plan.get('probe') == 'native-scene'
    if (meta.get('native_scene_probe', False) is not scene
            or plan.get('native_scene_access', False) is not scene
            or (scene and meta.get('lab_usb_report') is not True)):
        raise ValueError('Native scene qualification scope differs')
    if (type(meta.get('auto_reset_seconds')) is not int or meta['auto_reset_seconds'] not in ((65,) if recovery else (20, 45))
            or plan.get('auto_reset_seconds') != meta['auto_reset_seconds']):
        raise ValueError('Bounded diagnostic lifetime required')
    # The reference controller-state policy is scoped to the checked native
    # image. A receipt flag or CLI argument cannot expand its lifetime/access.
    scope = {'short_usb_trial': (meta['auto_reset_seconds']==20
            and all(meta.get(k)is True and plan.get(k)is True
                    for k in ('lab_usb_report','lab_usb_short')))}
    if runtime:
        scope['resident_runtime_trial'] = True
    return scope


def validate_context(root, record, bound):
    """Recompute supported facts from inputs. No imported list of passes."""
    if (record.get('schema') != 1 or record.get('kind') != KIND
            or Binding(**record['binding']) != bound):
        raise ValueError('Local qualification binding changed')
    profile, firmware, _, _ = contract()
    plan_path = local_path(root, record['plan'])
    journal_path = local_path(root, record['journal'])
    # The journal is deliberately live, not frozen by a historical receipt.
    journal_hash = digest(journal_path, 512*1024)
    journal = object_at(journal_path, 512*1024)
    if (journal.get('schema') != 1 or journal.get('kind') != 'ogen-native-installation'
            or journal.get('device') != DEVICE or journal.get('unit_selector_sha256') != bound.unit_sha256
            or journal.get('original_boot_sha256') != firmware['boot']
            or journal.get('data_conversion_may_have_started') is not True
            or journal.get('phase') not in ('installation_observed', 'owned_probe_restored_fastboot')
            or journal.get('boot_write_pending') is not False
            or journal.get('usb_boot_policy', {}).get('pending') is True):
        raise ValueError('Unresolved or foreign installation journal')
    maintenance = root / 'state/devices' / DEVICE / 'maintenance' / bound.unit_sha256 / 'pending.json'
    if maintenance.exists() or maintenance.is_symlink():
        raise ValueError('Reference maintenance unresolved')
    reservation = root / 'state/device-installations' / (bound.unit_sha256 + '.json')
    reservation = local_path(root, str(reservation), root / 'state/device-installations')
    owner = object_at(reservation, 16384)
    if (owner.get('schema') != 1 or owner.get('device') != DEVICE
            or owner.get('exclusive_native_volume') is not True or owner.get('journal') != str(journal_path)):
        raise ValueError('Installation reservation changed')
    if digest(plan_path, 65536) != record['plan_sha256']:
        raise ValueError('Diagnostic plan changed')
    plan = object_at(plan_path)
    rollback = journal['current_ogen_boot']
    updating = plan.get('kind') == UPDATE_KIND
    expected = {'schema': 1, 'kind': UPDATE_KIND if updating else 'ogen-owned-system-probe', 'device': DEVICE,
                'unit_selector_sha256': bound.unit_sha256, 'installation_journal': str(journal_path),
                'previous' if updating else 'rollback': rollback, 'sha256': bound.image_sha256}
    release = plan.get('probe') in ('system-soak','system-boot-fault','system-closure')
    if not updating:
        expected['block_device_available'] = release
    if any(type(plan.get(k)) is not type(v) or plan[k] != v for k, v in expected.items()):
        raise ValueError('Foreign candidate or rollback')
    if journal['phase'] == 'owned_probe_restored_fastboot':
        restored = journal.get('owned_probe', {})
        if (not restored.get('diagnostic_session') or restored.get('rollback') != rollback
                or not any(item.get('diagnostic_session') == restored['diagnostic_session']
                           and item.get('attempt_id') == restored.get('attempt_id')
                           and item.get('bootloader_restore_acknowledged') is True
                           for item in journal.get('owned_probe_history', []))):
            raise ValueError('Restoration acknowledgement does not belong to the current attempt')
    image = local_path(root, plan['image'])
    returned = local_path(root, rollback['image'])
    if (digest(image, profile['boot_partition_bytes']) != bound.image_sha256
            or digest(returned, profile['boot_partition_bytes']) != bound.rollback_sha256
            or rollback['sha256'] != bound.rollback_sha256):
        raise ValueError('Exact candidate and OGEN return required')
    meta = object_at(image.with_suffix('.json'))
    return_meta = object_at(returned.with_suffix('.json'))
    if digest(returned.with_suffix('.json'), 65536) != record['rollback_metadata_sha256']:
        raise ValueError('Return metadata changed')
    if (return_meta.get('sha256') != bound.rollback_sha256
            or return_meta.get('installation_mode') != 'standalone'
            or return_meta.get('system_volume_owned') is not True
            or return_meta.get('persistent_installation') is not True
            or return_meta.get('return_to_fastboot') is not False
            or return_meta.get('input_calibration_unit_sha256') != bound.unit_sha256):
        raise ValueError('Owned-volume-compatible return required')
    snapshot = local_path(root, journal['plan']['snapshot'])
    manifest = object_at(snapshot / 'manifest.json')
    if manifest.get('schema') != 1 or manifest.get('device') != DEVICE:
        raise ValueError('Original backup manifest changed')
    for name, size in (('boot', profile['boot_partition_bytes']),
                       ('recovery', profile['recovery_trial']['partition_bytes'])):
        path = local_path(root, str(snapshot / (name + '.img')))
        if (manifest['partitions'][name] != {'file': path.name, 'bytes': size, 'sha256': firmware[name]}
                or path.stat().st_size != size or digest(path, size) != firmware[name]):
            raise ValueError('Original backup unavailable or changed')
    bootloader = local_path(root, journal['plan']['bootloader'])
    if (digest(bootloader, 4*1024**2) != firmware['lk']
            or digest(local_path(root, str(snapshot / 'runtime.dtb')), 0x80000) != firmware['runtime.dtb']):
        raise ValueError('Inspected firmware changed')
    checks = local_path(root, plan['checks'])
    # Rehash image, metadata, originals, compiler/check sources and environment.
    if updating or release:
        import installation_check
        installation_check.require_receipt(checks, image, snapshot, bootloader)
    else:
        lab_checks.require_checks(checks, Namespace(device=DEVICE, image=image,
                                                    snapshot=snapshot, bootloader_image=bootloader))
    if journal_hash != digest(journal_path, 512*1024):
        raise ValueError('Installation changed during qualification')
    return plan, meta, return_meta


def validate(root, record, bound):
    plan, meta, returned = validate_context(root, record, bound)
    if plan['kind'] == UPDATE_KIND:
        import update_qualification
        update_qualification.validate(plan, meta, returned, bound)
        # A permanent image is neither a timed probe nor an electrical fact.
        # In particular its source similarity to a trial cannot admit it.
        return {'reference_baseline_only': True}, UPDATE_FACTS
    if plan.get('probe') in ('system-soak','system-boot-fault','system-closure'):
        import release_trial
        release_trial.validate_scope(plan,meta,returned,bound.unit_sha256)
        return {'resident_release_trial':True}, FACTS+('storage.power-loss',)
    return trial_scope(plan, meta, record, bound), FACTS


def evaluate(request, root):
    root = Path(root).resolve()
    bound = binding(request)
    path = receipt_path(root, bound)
    if not path.exists() and not path.is_symlink():
        return Qualification(bound, (), ('local-qualification-not-collected',))
    try:
        local_path(root, str(path))
        before = digest(path, 1024**2)
        record = object_at(path, 1024**2)
        power_scope, facts=validate(root, record, bound)
        if before != digest(path, 1024**2):
            raise ValueError('Local receipt changed during evaluation')
        evidence = tuple(Evidence(name, Binding(**record['binding']), True, 'host',
                                  record['observed_at'], record['session'], str(path), before)
                         for name in facts)
        identity = identity_path(root, bound.unit_sha256)
        if identity.exists() or identity.is_symlink():
            local_path(root, str(identity))
            identity_hash = digest(identity, 16384)
            unit = object_at(identity, 16384)
            validate_identity(unit, bound)
            if identity_hash != digest(identity, 16384):
                raise ValueError('Identity observation changed during evaluation')
            evidence += (Evidence('identity.bound', Binding(**unit['binding']), True, 'host',
                                  unit['observed_at'], unit['session'], str(identity), identity_hash),)
        reference = None
        blockers = ()
        advisories = ()
        fresh_voltage_reference_uv = None
        if 'reference_observation' in record:
            import reference_evidence
            reference = local_path(root,record['reference_observation'])
            reference_hash = digest(reference,65536)
            if reference_hash != record.get('reference_observation_sha256'):
                raise ValueError('Reference observation changed since collection')
            journal_path = local_path(root,record['journal'])
            journal = {**object_at(journal_path,512*1024),'journal_path':str(journal_path)}
            measured = reference_evidence.validate(root,reference,bound,journal,**power_scope)
            blockers = measured['power_issues']
            advisories = measured['power_advisories']
            fresh_voltage_reference_uv = measured['fresh_voltage_reference_uv']
            if reference_hash != digest(reference,65536):
                raise ValueError('Reference observation changed during evaluation')
            evidence += tuple(Evidence(name,Binding(**record['binding']),measured[name],'hardware',
                                       measured['observed_at'],measured['session'],str(path),before)
                              for name in reference_evidence.FACTS)
        import maintenance_evidence
        # The generic boundary accepts receipts only inside the unit's
        # qualification directory. Raw evidence stays in its original folder
        # and is replayed above/below on every evaluation; it is never copied
        # into a generic success flag or exempted from the path boundary.
        evidence += tuple(replace(e,artifact=str(path),artifact_sha256=before)
                          for e in maintenance_evidence.evaluate(root,bound,local_path(root,record['journal']),reference,
                                                                fresh_voltage_reference_uv=fresh_voltage_reference_uv))
        if object_at(local_path(root,record['plan'])).get('kind') == UPDATE_KIND:
            import release_evidence
            evidence += tuple(replace(e,artifact=str(path),artifact_sha256=before)
                              for e in release_evidence.evaluate(root,bound,record))
        if before != digest(path,1024**2):
            raise ValueError('Qualification receipt changed during measurement replay')
        return Qualification(bound, evidence, blockers, advisories)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, FastbootError):
        return Qualification(bound, (), ('local-qualification-invalid',))


def collect(serial, journal, plan, reference_observation=None):
    # Board entry point only; imports do not run any USB operations.
    import owned_probe
    from device_support.lab_safety import Request
    from storage_fixture import save
    plan = Path(plan).absolute()
    declared = object_at(plan)
    if declared.get('kind') == UPDATE_KIND:
        import native_update
        checked, prepared, rollback = native_update.candidate(
            serial, journal, local_path(ROOT, declared['image']), local_path(ROOT, declared['checks']))
        session = secrets.token_hex(16)
    else:
        checked, prepared = owned_probe.candidate(serial, journal, plan, declared['probe'])
        rollback = prepared['rollback']
        session = prepared['diagnostic_session']
    request = Request(DEVICE, hashlib.sha256(serial.encode('ascii')).hexdigest(),
                      Path(prepared['image']), Path(rollback['image']))
    bound = binding(request)
    record = {'schema': 1, 'kind': KIND, 'binding': asdict(bound),
              'observed_at': int(time.time()), 'session': session,
              'journal': str(checked.path), 'plan': str(plan),
              'plan_sha256': digest(plan, 65536),
              'rollback_metadata_sha256': digest(request.rollback.with_suffix('.json'), 65536)}
    power_scope, _=validate(ROOT, record, bound)
    if reference_observation is not None:
        import reference_probe
        import reference_evidence
        reference = local_path(ROOT,str(Path(reference_observation).absolute()))
        reference_hash = digest(reference,65536)
        # Replay the exact native collector and vendor preflight once here.
        # Subsequent admission evaluation remains local, bounded and read-only.
        reference_probe.validate(serial,journal,reference.parent/'plan.json')
        reference_evidence.validate(ROOT,reference,bound,
                                    {**checked.data,'journal_path':str(checked.path)},**power_scope)
        if reference_hash != digest(reference,65536):
            raise ValueError('Reference observation changed during collection')
        record.update(reference_observation=str(reference),reference_observation_sha256=reference_hash)
    path = receipt_path(ROOT, bound)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    local_path(ROOT, str(path))
    save(path, record)
    return path


if __name__ == '__main__':
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--serial', required=True)
    parser.add_argument('--journal', required=True, type=Path)
    parser.add_argument('--plan', required=True, type=Path)
    parser.add_argument('--reference-observation', type=Path)
    args = parser.parse_args()
    try:
        print(collect(args.serial, args.journal, args.plan, args.reference_observation))
    except (OSError, ValueError, KeyError, RuntimeError) as error:
        parser.exit(2, str(error).replace(args.serial, '[selected-device]') + '\n')
