"""Maintenance of an already-owned T40; no firmware download or partition write.

Typed transitions reach the unchanged reference Recovery or refresh Fastboot
through inspected handlers. They never boot the legacy system over the OGEN volume.
Each intent is durable before USB; an uncertain command is never retried here.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import time
from dataclasses import asdict

import native_install as install
import maintenance_check
import battery_check
import owned_probe
import probe_power
import usb_boot_policy
from device_support.discovery.bundle import read
from device_support.fastboot import checked_reply
from device_support.operation import exclusive_usb
from device_support import lab_usb
from device_support.recovery_trial import original_recovery

COMMAND = ('oem', 'reboot-recovery')
REFRESH_COMMAND = ('reboot-bootloader',)
STATES = ('request-pending', 'command-uncertain', 'awaiting-reference-observation')


def reservation(serial, journal):
    j = install.InstallJournal.open(journal, serial)
    install.require_reservation(serial, j)
    phase=j.data.get('phase')
    if (phase not in (owned_probe.HELD,'installation_observed') or j.data.get('boot_write_pending') is not False
            or j.data.get('usb_boot_policy', {}).get('pending') is True):
        raise ValueError('Complete the reserved OGEN restoration and USB policy before reference maintenance')
    if phase=='installation_observed' and (j.data.get('installation_complete') is not True
            or j.data.get('permanent_ui_observed') is not True):
        raise ValueError('Observe the installed OGEN before reference maintenance')
    # A held diagnostic requires its matching acknowledged restoration. An
    # observed installation already owns its exact current BOOT: do not rewrite
    # it just to inspect firmware, enter Recovery or read it back. Neither path
    # grants an admission to a new image.
    checked, rollback = owned_probe.current(serial, journal)
    return checked, rollback


def inspect_connected(serial, journal):
    j, rollback = reservation(serial, journal)
    t = install.transport(serial)
    if not t.present():
        raise RuntimeError('The selected physical Fastboot is required')
    geometry = install.require_geometry(t, install.core_preview.contract())
    return j, t, {'schema': 1, 'kind': 'ogen-reference-maintenance', 'device': 'mt6763-tablet',
        'unit_selector_sha256': j.data['unit_selector_sha256'], 'rollback_sha256': rollback['sha256'],
        'recorded_at': datetime.now(timezone.utc).isoformat(), 'geometry': geometry,
        'power': probe_power.observe(t), 'off_mode_charge': usb_boot_policy.value(t),
        'partition_write_requested': False, 'legacy_system_boot_requested': False,
        'recovery_observed': False, 'charging_qualified': False}


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def inspect(serial, journal):
    return inspect_connected(serial, journal)[2]


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def identify(serial, journal):
    """Capture unit/firmware identity; no reboot, download or write to the unit."""
    import qualification
    from device_support.safety import Binding
    j, rollback = reservation(serial, journal)
    root = install.port.ROOT
    pending = root / 'state/devices/mt6763-tablet/maintenance' / j.data['unit_selector_sha256'] / 'pending.json'
    if pending.exists() or pending.is_symlink():
        raise ValueError('Finish pending maintenance before capturing unit identity')
    _, _, firmware, source = qualification.contract()
    bound = Binding('mt6763-tablet', j.data['unit_selector_sha256'], firmware, source,
                    rollback['sha256'], rollback['sha256'])
    path = qualification.identity_path(root, bound.unit_sha256)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    qualification.local_path(root, str(path))
    record = {'schema': 1, 'kind': 'ogen-t40-fastboot-identity', 'binding': asdict(bound),
              'observed_at': int(time.time()), 'session': secrets.token_hex(16),
              'completed': False, 'hardware_authenticated': False}
    # Failed/new observations supersede old passes instead of hiding them.
    install.save(path, record)
    t = install.transport(serial)
    if not t.present():
        raise RuntimeError('Selected Fastboot required for unit identification')
    port = lab_usb.selected_port(serial)
    timeline = lab_usb.PortTimeline(port)
    started = time.monotonic()
    timeline.sample(0)
    initial = timeline.result()['events'][-1]
    if (initial.get('state'), initial.get('idVendor'), initial.get('idProduct')) != ('attached', '0e8d', '201c'):
        raise RuntimeError('Exact Fastboot USB identity required')
    raw = {key: t.getvar(key) for key in ('version-bootloader', 'unlocked',
          'partition-size:boot', 'partition-size:recovery', 'max-download-size')}
    if lab_usb.selected_port(serial) != port:
        raise RuntimeError('Selected physical port changed during identification')
    timeline.sample(int((time.monotonic() - started) * 1000))
    if initial != timeline.result()['events'][-1]:
        raise RuntimeError('USB enumeration changed during identification')
    record.update(completed=True, getvars=raw, usb_port=port,
                  usb_ids=[initial['idVendor'], initial['idProduct']])
    install.save(path, record)
    qualification.validate_identity(record, bound)
    return path


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def reference_recovery(serial, journal):
    # Local checks precede any transport. No new probe/image admission is
    # granted: this is an existing recovery path, not an installation trial.
    j, _ = reservation(serial, journal)
    profile = install.core_preview.contract()
    original = original_recovery(profile, Path(j.data['plan']['snapshot']))
    lk = read(Path(j.data['plan']['bootloader']), 4 * 1024 * 1024)
    contract = maintenance_check.run(lk)
    directory = (install.port.ROOT / 'state/devices/mt6763-tablet/maintenance'
                 / j.data['unit_selector_sha256'])
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    pending = directory / 'pending.json'
    if pending.exists():
        raise ValueError('A maintenance request already exists; observe its actual outcome before another transition')
    j, t, record = inspect_connected(serial, journal)
    record.update(command=list(COMMAND), state='request-pending',
        session=secrets.token_hex(16),
        original_recovery_sha256=hashlib.sha256(read(original, profile.recovery_partition_bytes)).hexdigest(),
        contract=contract, installation_journal=str(j.path))
    install.save(pending, record)
    try:
        reply = checked_reply(t.run(list(COMMAND), timeout=15))
        if not re.search(r'\bOKAY\b', reply) or re.search(r'not support|unknown (?:argument|command)', reply, re.I):
            raise RuntimeError('Recovery request lacks an explicit bootloader acknowledgement')
    except BaseException as error:
        install.save(pending, {**record, 'state': 'command-uncertain',
                              'error': owned_probe.failure('reference-recovery', error)})
        raise
    # A bootloader OKAY is NOT proof that the requested recovery has started.
    record.update(state='awaiting-reference-observation', reply=reply)
    install.save(pending, record)
    print('KEEP_USB_CONNECTED — reference Recovery requested; arrival and charging remain unverified', flush=True)
    return pending


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def refresh_fastboot(serial, journal):
    """One reference-firmware restart, no new image, no retry after uncertainty.

    Freshness requires the observed USB departure AND a new enumeration of the
    same selected unit. This establishes neither charging nor battery health.
    """
    j, _ = reservation(serial, journal)
    profile = install.core_preview.contract()
    original_recovery(profile, Path(j.data['plan']['snapshot']))
    lk = read(Path(j.data['plan']['bootloader']), 4*1024**2)
    contract = maintenance_check.run(lk, 'fastboot')
    measurement_contract = battery_check.run(lk)
    directory = (install.port.ROOT / 'state/devices/mt6763-tablet/maintenance'
                 / j.data['unit_selector_sha256'])
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    pending = directory / 'pending.json'
    if pending.exists():
        raise ValueError('Resolve the existing maintenance request before a refresh')
    j, t, record = inspect_connected(serial, journal)
    physical = lab_usb.selected_port(serial)
    timeline = lab_usb.PortTimeline(physical)
    timeline.sample(0)
    if (timeline.last or {}).get('idVendor') != '0e8d' or timeline.last.get('idProduct') != '201c':
        raise ValueError('Selected Fastboot USB identity changed')
    record.update(command=list(REFRESH_COMMAND), maintenance_action='refresh-fastboot',
        state='request-pending', session=secrets.token_hex(16), contract=contract,
        measurement_contract=measurement_contract, installation_journal=str(j.path),
        usb_timeline=timeline.result())
    import qualification
    from device_support.safety import Binding
    _,_,firmware,source=qualification.contract()
    record['binding']=asdict(Binding('mt6763-tablet',j.data['unit_selector_sha256'],firmware,source,
                                    record['rollback_sha256'],record['rollback_sha256']))
    install.save(pending, record)
    start = time.monotonic()
    try:
        reply = checked_reply(t.run(list(REFRESH_COMMAND), timeout=10))
        if not re.search(r'\bOKAY\b', reply) or re.search(r'unknown|not support', reply, re.I):
            raise RuntimeError('Bootloader refresh lacks an explicit acknowledgement')
        record.update(state='awaiting-reference-observation', reply=reply)
        install.save(pending, record)
        print('KEEP_USB_CONNECTED — observing one reference Fastboot restart; no image transfer', flush=True)
        while time.monotonic() - start < 45:
            if timeline.sample(int((time.monotonic() - start)*1000)):
                record['usb_timeline'] = timeline.result()
                install.save(pending, record)
            if timeline.reenumerated('0e8d', '201c'):
                arrived = dict(timeline.last)
                if lab_usb.selected_port(serial) != physical:
                    raise ValueError('Selected unit returned on a different USB port')
                _, _, observation = inspect_connected(serial, journal)
                timeline.sample(int((time.monotonic() - start)*1000))
                if timeline.last != arrived or time.monotonic() - start >= 60:
                    raise ValueError('Fastboot changed during voltage observation')
                observation['power'] = {**observation['power'],
                    'fresh_measurement_confirmed': type(observation['power'].get('voltage_mv')) is int,
                    'freshness_basis': 'reference-restart-and-selected-usb-reenumeration',
                    'maximum_sample_age_seconds': 60}
                observation['usb_timeline'] = timeline.result()
                return archive(pending, read(pending, 65536), record, observation)
            time.sleep(0.05)
        raise RuntimeError('No verified Fastboot departure and return within 45 seconds; no retry')
    except BaseException as error:
        install.save(pending, {**record, 'state': 'command-uncertain',
                              'usb_timeline': timeline.result(),
                              'error': owned_probe.failure('refresh-fastboot', error)})
        raise


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def finish(serial, journal):
    """Close only after the exact Fastboot returns; keep both power samples.

    A voltage change is not a current measurement or a charging qualification.
    No reboot or automatic second recovery attempt is performed.
    """
    j, _ = reservation(serial, journal)
    directory = (install.port.ROOT / 'state/devices/mt6763-tablet/maintenance'
                 / j.data['unit_selector_sha256'])
    pending = directory / 'pending.json'
    raw = read(pending, 65536)
    record = json.loads(raw)
    digest = hashlib.sha256(raw).hexdigest()
    # The first in-session v1 request predates the random session field.
    # Bind its archive to the original immutable bytes, without rewriting or
    # inventing an identifier that supposedly came from the physical device.
    session = record.get('session', digest[:32])
    if (record.get('kind') != 'ogen-reference-maintenance' or record.get('schema') != 1
            or record.get('device') != 'mt6763-tablet'
            or record.get('unit_selector_sha256') != j.data['unit_selector_sha256']
            or record.get('installation_journal') != str(j.path)
            or record.get('command') not in (list(COMMAND), list(REFRESH_COMMAND)) or record.get('state') not in STATES
            or not isinstance(session, str) or not re.fullmatch('[a-f0-9]{32}', session)):
        raise ValueError('Exact unit-bound maintenance request required')
    _, _, observation = inspect_connected(serial, journal)
    return archive(pending, raw, record, observation)


def archive(pending, raw, record, observation):
    """Durable outcome before removal of the intent, shared by both paths."""
    digest = hashlib.sha256(raw).hexdigest()
    session = record.get('session', digest[:32])
    if observation['rollback_sha256'] != record.get('rollback_sha256'):
        raise ValueError('The reserved OGEN changed during reference maintenance')
    archive = pending.parent / (session + '.json')
    if read(pending, 65536) != raw:
        raise ValueError('Maintenance request changed while its return was being inspected')
    if archive.exists():
        previous = json.loads(read(archive, 65536))
        if previous.get('request_sha256') != digest or previous.get('state') != 'fastboot-return-observed':
            raise ValueError('Existing maintenance result differs; retain the pending request')
    else:
        result = {**record, 'state': 'fastboot-return-observed', 'request_sha256': digest,
                  'session': session, 'session_origin': 'host-random' if 'session' in record else 'request-digest',
                  'return_observation': observation, 'charging_qualified': False}
        install.save(archive, result)
    pending.unlink()
    fd = os.open(pending.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    return archive


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('inspect', 'identify', 'reference-recovery', 'refresh-fastboot', 'watch-rescue', 'confirm-rescue', 'finish'))
    parser.add_argument('--serial', required=True)
    parser.add_argument('--journal', type=Path, required=True)
    parser.add_argument('--reference-observation',type=Path)
    parser.add_argument('--screen',choices=('fastboot-before-reconnect','not-fastboot','uncertain'))
    args = parser.parse_args()
    if ((args.reference_observation is not None) != (args.action=='watch-rescue')
            or (args.screen is not None) != (args.action=='confirm-rescue')):
        parser.error('Rescue observation inputs must match the action')
    if args.action in ('watch-rescue','confirm-rescue'):
        import rescue_observation
        result=(rescue_observation.watch(args.serial,args.journal,args.reference_observation)
                if args.action=='watch-rescue' else rescue_observation.confirm(args.serial,args.journal,args.screen))
    else:
        result = {'inspect': inspect, 'identify': identify, 'reference-recovery': reference_recovery,
                  'refresh-fastboot': refresh_fastboot, 'finish': finish}[args.action](args.serial, args.journal)
    print(json.dumps(result, indent=2) if isinstance(result, dict) else result)
