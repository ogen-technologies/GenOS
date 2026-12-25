"""Local interpretation of a completed reference collector, never a USB action.

Only two facts are supported: short reference charging and an exercised BOOT
restoration followed by exact readback. Neither admits a native charger, rescue
path or GPU. The human-transcribed display is evidence, not device attestation.
"""
from datetime import datetime, timezone
import hashlib
from pathlib import Path

import qualification as q
import probe_power
import reference_probe
import reference_result
import reference_charger
from device_support.discovery.bundle import read

MAX_SESSIONS = 128
FACTS = ('power.baseline', 'restore.rehearsed')


def timestamp(value):
    if not isinstance(value, str) or len(value) > 40:
        raise ValueError('Explicit bounded UTC observation time required')
    stamp = datetime.fromisoformat(value)
    if stamp.tzinfo is None or stamp.utcoffset() != timezone.utc.utcoffset(stamp):
        raise ValueError('Reference time must be UTC')
    return int(stamp.timestamp())


def charging(samples):
    """Conservative short-trial envelope, not battery ratings or charger setup.

    This initial envelope does not establish cell ratings or fault protections.
    In this firmware health=Good is assigned by software. Full is not by itself
    proof of hardware termination. Keep admission and interpretation separate.
    """
    return not charging_issues(samples)


def charging_issues(samples, *, controller_state=None):
    """Bounded reasons, not an electrical-fault or battery-health diagnosis."""
    if not isinstance(samples, list) or len(samples) != 3:
        return ('reference-power-incomplete-samples',)
    fields=('voltage_uv','current_ua','temperature_deci_c','status','usb_online','health')
    if any(not isinstance(s,dict) or any(type(s.get(k)) is not int for k in fields) for s in samples):
        return ('reference-power-missing-or-invalid-sensor',)
    issues=[]
    terminated=controller_state=='terminated-reference-charge'
    # Full-state support comes from controller state + current + stability,
    # not the accuracy of an uncalibrated ADC. Retain the existing single-cell
    # transport plausibility bound; it must NEVER be called a safe cell limit.
    voltage=(reference_charger.FULL_MIN_UV if terminated else probe_power.MIN_PROBE_MV*1000,
             probe_power.SENSOR_PLAUSIBLE_MAX_MV*1000 if controller_state else 4_200_000)
    current=(-reference_charger.FULL_MAX_ABS_CURRENT_UA,reference_charger.FULL_MAX_ABS_CURRENT_UA) if terminated else (50_000,2_000_000)
    for key,low,high,reason in (
            ('voltage_uv',*voltage,'voltage-reserve-or-plausibility' if controller_state else 'voltage-outside-qualified-trial-envelope'),
            ('current_ua',*current,'terminated-charge-current-inconsistent' if terminated else 'active-charge-current-not-established'),
            ('temperature_deci_c',100,400,'temperature-outside-trial-envelope'),
            ('usb_online',1,1,'usb-source-not-present'),
            ('health',1,1,'unexpected-firmware-health-label')):
        if any(not low<=s[key]<=high for s in samples):issues.append('reference-power-'+reason)
    # The retained battery_callback sets the UI label from a separate event
    # and SOC (reference_power_check.producer_contract), not REG08. Require a
    # stable label across all three samples, but allow Charging at termination
    # only with the three fresh exact controller snapshots and near-zero
    # current above. No label alone establishes termination or native power.
    statuses=tuple(s['status'] for s in samples)
    allowed_statuses=((1,1,1),(2,2,2)) if terminated else ((1,1,1),)
    if statuses not in allowed_statuses:
        issues.append('reference-power-full-state-not-qualified' if all(s['status']==2 for s in samples)
                      else 'reference-power-active-charge-state-not-established')
    for key,limit in (('voltage_uv',reference_charger.MAX_VOLTAGE_CHANGE_UV),('current_ua',300_000),('temperature_deci_c',20)):
        if max(s[key] for s in samples)-min(s[key] for s in samples)>limit:
            issues.append('reference-power-'+key+'-unstable')
    return tuple(issues)


def power_review(parsed, *, short_usb_trial=False, resident_runtime_trial=False,
                 reference_baseline_only=False, resident_release_trial=False):
    """Review raw observations for the exact candidate, never a copied pass bit.

    Controller state supports either a 20 s public diagnostic, or the explicit
    45 s resident-service qualification with native metrology and shutdown.
    A permanent dossier can retain the reference-system baseline as a unit
    fact. That mode grants no trial envelope, fresh-voltage widening or native
    charging/protection fact. It is selected by the checked update validator.
    The caller obtains the scope from checked image metadata, never a user flag.
    """
    admitted_scope = short_usb_trial is True or resident_runtime_trial is True or resident_release_trial is True
    controller_state=reference_charger.reported_state(parsed)
    issues=charging_issues(parsed['samples'],controller_state=controller_state)
    if 'charger_log_source' in parsed and controller_state is None:
        issues+=('reference-power-controller-state-not-established',)
    advisories=()
    voltage_reference=None
    if controller_state:
        advisories=('reference-adc-accuracy-unqualified','reference-charger-log-may-contain-cached-values')
        samples=parsed['samples']
        if (controller_state=='terminated-reference-charge' and not issues
                and all(s['status']==1 for s in samples)):
            advisories+=('reference-firmware-charging-label-with-controller-termination',)
        if (isinstance(samples,list) and len(samples)==3
                and all(isinstance(s,dict) and type(s.get('voltage_uv')) is int for s in samples)):
            low,high=min(s['voltage_uv'] for s in samples),max(s['voltage_uv'] for s in samples)
            if high>reference_charger.REGULATION_SPEC_MAX_UV:
                advisories+=('reference-adc-above-charger-regulation-band',)
            if not issues and admitted_scope:
                voltage_reference=(low,high)
        if not admitted_scope and reference_baseline_only is not True:
            issues+=('reference-power-controller-state-requires-short-usb-trial',)
        if reference_baseline_only is True:
            advisories+=('reference-baseline-does-not-qualify-native-power',)
    return {'mode':controller_state or 'active-reference-charge',
            'issues':issues,'advisories':advisories,
            # Follow-up must agree with the actual reference measurement.
            # This pair is neither a calibrated value nor a hardware rating.
            'fresh_voltage_reference_uv':voltage_reference}


def latest_execution(root, unit, execution_path, selected):
    """A later failed/unfinished attempt revokes an older positive reading."""
    base = root/'state/devices'/q.DEVICE/'reference-probes'
    count = 0
    for directory in base.iterdir():
        count += 1
        if count > MAX_SESSIONS:
            raise ValueError('Reference session history exceeds its review bound')
        q.local_path(root,str(directory),base)
        if not directory.is_dir():
            continue
        path = directory/'execution.json'
        if not path.exists() and not path.is_symlink():
            continue  # Preparation alone has no physical outcome.
        q.local_path(root,str(path),base)
        other = q.object_at(path)
        if other.get('kind') != 'ogen-reference-observation-execution':
            raise ValueError('Unrecognized reference execution')
        if other.get('unit_sha256') != unit:
            continue
        if path != execution_path and timestamp(other.get('recorded_at')) >= selected:
            raise ValueError('A newer or ambiguous reference execution must be resolved')


def installed_write(journal,observed_at):
    """An actual observed BOOT update can be read back without rewriting it.

    This is only the existing-image restoration rehearsal, never qualification
    of its interactive rendering or of the next candidate. A pending, later,
    unobserved or different write cannot be promoted by this readback.
    """
    current=journal.get('current_ogen_boot')
    updates=journal.get('ogen_updates',[])
    if (journal.get('phase')!='installation_observed' or not current or not updates
            or journal.get('installation_complete') is not True
            or journal.get('permanent_ui_observed') is not True
            or journal.get('boot_write_pending') is not False
            or journal.get('usb_boot_policy',{}).get('pending') is True
            or journal.get('pending_ogen_update')!=current
            or updates[-1].get('candidate')!=current or updates[-1].get('ui_observed') is not True):
        return False
    events=journal.get('events',[])
    mutations=[e for e in events if ('boot_write' in e.get('phase','')
        or e.get('phase','').endswith('_written')
        or e.get('phase') in ('owned_probe_restore_pending','owned_probe_restored',
                              'original_boot_written_remain_fastboot'))]
    if (len(mutations)<2 or [e['phase'] for e in mutations[-2:]]!=
            ['update_boot_write_pending','update_boot_written']):return False
    pending,written=(timestamp(e.get('at')) for e in mutations[-2:])
    # Other owners journal read-only observations under the CURRENT phase.
    # Those later events do not date a new UI confirmation or a BOOT write.
    confirmations=[timestamp(e.get('at')) for e in events if e.get('phase')=='installation_observed'
                   and timestamp(e.get('at'))>=written]
    return (bool(confirmations) and pending<=written<=min(confirmations)<=observed_at
            and isinstance(journal.get('boot_reply'),str)
            and "Writing 'boot'" in journal['boot_reply'] and 'OKAY' in journal['boot_reply'])


def validate(root, path, bound, journal, *, short_usb_trial=False, resident_runtime_trial=False,
             reference_baseline_only=False, resident_release_trial=False):
    """Reparse raw fields and their immutable inputs; ignore claimed pass bits.

    Full native/model validation is done at collection. Evaluation only reads
    local bounded files and hashes; it never compiles, spawns or contacts USB.
    """
    root = Path(root)
    base = root/'state/devices'/q.DEVICE/'reference-probes'
    path = q.local_path(root,str(path),base)
    record = q.object_at(path)
    directory = path.parent
    captures = 0
    for sibling in directory.iterdir():
        captures += 1
        if captures > 32:
            raise ValueError('Reference capture directory exceeds its bound')
        if sibling.name.endswith('.result.json') and sibling != path:
            raise ValueError('Multiple interpretations require a new unambiguous observation')
    plan_path,execution_path = directory/'plan.json',directory/'execution.json'
    plan = q.object_at(q.local_path(root,str(plan_path),base))
    execution = q.object_at(q.local_path(root,str(execution_path),base))
    if (record.get('schema') != 1 or record.get('kind') != 'ogen-t40-reference-observation'
            or record.get('unit_sha256') != bound.unit_sha256
            or record.get('plan_sha256') != q.digest(plan_path,65536)
            or record.get('execution_sha256') != q.digest(execution_path,65536)
            or record.get('transport_state') != execution.get('state')):
        raise ValueError('Complete unchanged reference result required')
    expected = {'kind':reference_probe.KIND,'device':q.DEVICE,'unit_sha256':bound.unit_sha256,
                'source_sha256':reference_probe.sources(),'boot_sha256':bound.rollback_sha256,
                'rollback':journal['current_ogen_boot'],'journal':str(journal['journal_path']),
                'reference_recovery_sha256':reference_probe.reference_package.RECOVERY_SHA}
    if (type(plan.get('schema')) is not int or plan['schema'] != 1
            or any(plan.get(k) != v for k,v in expected.items())
            or plan.get('collector_storage_write_allowed') is not False
            or plan.get('native_ogen_driver') is not False
            or plan.get('automatic_reboot_allowed') is not False
            or type(plan.get('boot_bytes')) is not int
            or type(plan.get('process_deadline_seconds')) is not int
            or plan['process_deadline_seconds'] != (75 if plan.get('profile')=='charger-log' else 45)
            or plan.get('profile')=='charger-log' and plan.get('charger_log_schema')not in (2,3)):
        raise ValueError('Reference collector/return binding changed')
    package = q.local_path(root,plan['package'],directory)
    if package != directory/'reference-observation.zip' or q.digest(package,1024**2) != plan['package_sha256']:
        raise ValueError('Executed reference package changed')
    rollback = q.local_path(root,plan['rollback']['image'])
    if rollback.stat().st_size != plan['boot_bytes'] or q.digest(rollback,32*1024**2) != plan['boot_sha256']:
        raise ValueError('Restored image or exact readback extent changed')
    acknowledged = (execution.get('state') == 'awaiting-public-observation'
                    and execution.get('transport_status') == 'ok'
                    and type(execution.get('returncode')) is int and execution['returncode'] == 0)
    # ADB may lose its final reply after Recovery has executed the package.
    # Keep that failure immutable. Only the complete, nonce-bound display
    # reparsed below can close this attempt; a percentage, ACK or saved pass
    # flag alone cannot. Interrupted request-pending records remain closed.
    uncertain = execution.get('state') == 'transport-uncertain'
    if (execution.get('schema') != 1 or execution.get('kind') != 'ogen-reference-observation-execution'
            or not (acknowledged or uncertain)
            or execution.get('unit_sha256') != bound.unit_sha256
            or execution.get('session') != plan['session']
            or execution.get('package_sha256') != plan['package_sha256']
            or execution.get('firmware_partition_replacement_requested') is not False):
        raise ValueError('Selected reference execution and final observation required')
    observed_at = timestamp(execution.get('recorded_at'))
    if timestamp(record.get('recorded_at')) < observed_at:
        raise ValueError('Reference observation predates its execution')
    latest_execution(root,bound.unit_sha256,execution_path,observed_at)
    observation = q.local_path(root,record['observation'],directory)
    raw = read(observation,4096)
    if hashlib.sha256(raw).hexdigest() != record['observation_sha256']:
        raise ValueError('Raw display observation changed')
    parsed = reference_result.parse(raw,plan)
    if record.get('result') != parsed:
        raise ValueError('Stored interpretation differs from the raw display')
    # A new restore after this readback must be read back again, even if the
    # image/attempt id is the same. Never date evidence from transcription time.
    restored = [timestamp(e.get('at')) for e in journal.get('events',[])
                if e.get('phase') == 'owned_probe_restored']
    exercised = (journal.get('phase') == 'owned_probe_restored_fastboot' and bool(restored)
                 and max(restored) <= observed_at)
    probe = journal.get('owned_probe',{})
    acknowledged = any(e.get('attempt_id') == probe.get('attempt_id')
                       and e.get('diagnostic_session') == probe.get('diagnostic_session')
                       and e.get('rollback') == plan['rollback']
                       and e.get('bootloader_restore_acknowledged') is True
                       for e in journal.get('owned_probe_history',[]))
    power=power_review(parsed,short_usb_trial=short_usb_trial,resident_runtime_trial=resident_runtime_trial,
                       reference_baseline_only=reference_baseline_only,resident_release_trial=resident_release_trial)
    return {'observed_at':observed_at,'session':plan['session'],
            'power.baseline':not power['issues'],
            'power_issues':power['issues'],'power_mode':power['mode'],
            'power_advisories':power['advisories'] + (('reference.transport-confirmed-by-display',) if uncertain else ()),
            'fresh_voltage_reference_uv':power['fresh_voltage_reference_uv'],
            'restore.rehearsed':((exercised and acknowledged) or installed_write(journal,observed_at))
                                and parsed['boot_readback_matches']}
