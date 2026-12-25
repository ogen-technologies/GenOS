#!/usr/bin/env python3
"""Bounded diagnostics AFTER OGEN owns userdata. Rollback is always OGEN.

The diagnostic has no block device. Only BOOT is replaced, plus an explicit,
reversible LK charger-policy lease for autonomous USB runs. A durable journal
reserves the exact current OGEN before any device write. Recovery never
depends on rebuilding or accepting the diagnostic again.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import secrets
import sys
import time

import native_install as install
import probe_power
from device_support import lab_checks, lab_repository as repository
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.fastboot import checked_reply
from device_support.operation import exclusive_usb
from installation_check import arguments as check_arguments

KIND = 'ogen-owned-system-probe'
KINDS = ('gpu-dependencies','gpu-identity','gpu-reset','gpu-irqs','gpu-memory','gpu-dma','gpu-clear','gpu-job-irqs','gpu-mmu-faults','gpu-shaders','gpu-textures','gpu-effects','gpu-materials','gpu-vertices','gpu-raster','display-irqs','display-path','display-update','gpu-scanout','display-stream','native-scene','charger-read','power-read','charge-trial','runtime-trial','runtime-recovery','system-soak','system-boot-fault','system-closure')
CAPABILITIES = ('gpu_checkpoint','gpu_identity','gpu_reset','gpu_irq','gpu_memory','gpu_dma','gpu_clear','gpu_job_irq','gpu_fault','gpu_shader','gpu_sampled','gpu_effects','gpu_materials','gpu_vertex','gpu_raster','display_irq','display_path','display_update','gpu_scanout','display_stream','native_scene','charger_read','power_read','charge_trial','runtime_trial','recovery_trial','release_qualification','release_boot_fault','release_closure')
# Dependencies form a branch, not a privilege level: negative MMU tests do not
# include pixels or JOB IRQs. Both branches reuse the qualified DMA foundation.
PARENT = {'gpu_checkpoint':None, 'gpu_identity':'gpu_checkpoint', 'gpu_reset':'gpu_identity',
    'gpu_irq':'gpu_reset', 'gpu_memory':'gpu_irq', 'gpu_dma':'gpu_memory',
    'gpu_clear':'gpu_dma', 'gpu_job_irq':'gpu_clear', 'gpu_fault':'gpu_dma', 'gpu_shader':'gpu_dma', 'gpu_sampled':'gpu_shader', 'gpu_effects':'gpu_shader', 'gpu_materials':'gpu_shader','gpu_vertex':'gpu_shader','gpu_raster':'gpu_shader','display_irq':'gpu_clear','display_path':'display_irq','display_update':'display_path','gpu_scanout':'display_update','display_stream':'gpu_scanout','native_scene':None,'charger_read':None,'power_read':'charger_read','charge_trial':'charger_read','runtime_trial':None,'recovery_trial':'runtime_trial','release_qualification':'recovery_trial','release_boot_fault':'release_qualification','release_closure':'release_qualification'}
ACCESS_FLAGS = {'gpu_identity':'gpu_register_access','gpu_reset':'gpu_reset_access',
    'gpu_irq':'gpu_irq_access','gpu_memory':'gpu_memory_access','gpu_dma':'gpu_dma_access','gpu_clear':'gpu_clear_access','gpu_job_irq':'gpu_job_irq_access','gpu_fault':'gpu_fault_access','gpu_shader':'gpu_shader_access','gpu_sampled':'gpu_sampled_access','gpu_effects':'gpu_effects_access','gpu_materials':'gpu_materials_access','gpu_vertex':'gpu_vertex_access','gpu_raster':'gpu_raster_access','display_irq':'display_irq_access','display_path':'display_path_access','display_update':'display_update_access','gpu_scanout':'gpu_scanout_access','display_stream':'display_stream_access','native_scene':'native_scene_access','charger_read':'charger_read_access','power_read':'power_read_access','charge_trial':'charge_trial_access','runtime_trial':'runtime_trial_access','recovery_trial':'recovery_trial_access','release_qualification':'release_qualification_access','release_boot_fault':'release_boot_fault_access','release_closure':'release_closure_access'}
HELD = 'owned_probe_restored_fastboot'
RESUMING = 'owned_probe_resume_pending'
PENDING = frozenset({'owned_probe_write_pending', 'owned_probe_written',
    'awaiting_owned_probe_return', 'owned_probe_needs_restore',
    'owned_probe_restore_pending', 'owned_probe_restored'})


def failure(operation, error):
    # Public transport diagnostics only, bounded and tied to the current attempt.
    # A previous successful BOOT reply must never stand in for this failure.
    message = ''.join(c if c.isprintable() or c == '\n' else '?' for c in str(error)[:1024])
    return {'operation': operation, 'type': type(error).__name__[:80],
            'message': message, 'power_refused': probe_power.refused(error)}


def capabilities(kind):
    if kind not in KINDS:raise ValueError('Unknown owned GPU diagnostic')
    selected=set()
    current=CAPABILITIES[KINDS.index(kind)]
    while current is not None:
        if current in selected:raise ValueError('Cyclic GPU diagnostic dependency')
        selected.add(current)
        current=PARENT[current]
    return {flag:flag in selected for flag in CAPABILITIES}


def rollback_entry(entry, serial):
    profile = install.core_preview.contract()
    image = Path(entry['image'])
    meta = json.loads(read(image.with_suffix('.json'), 16384))
    if (hashlib.sha256(read(image, profile.boot_partition_bytes)).hexdigest() != entry['sha256']
            or meta.get('sha256') != entry['sha256']
            or meta.get('installation_mode') != 'standalone'
            or meta.get('system_volume_owned') is not True
            or meta.get('persistent_installation') is not True
            or meta.get('return_to_fastboot') is not False
            or meta.get('input_calibration_unit_sha256') != hashlib.sha256(serial.encode()).hexdigest()):
        raise ValueError('Exact observed OGEN rollback image required; legacy images are forbidden')
    return dict(entry)


def current(serial, journal, *, preparation=False, resumption=False):
    j = install.InstallJournal.open(journal, serial)
    install.require_reservation(serial, j)
    # Offline preparation can overlap the user's observation after restoring
    # an exact, previously observed OGEN. Start still requires confirmation.
    restored = j.data.get('owned_probe', {})
    restored_exactly = (bool(restored.get('diagnostic_session'))
        and j.data.get('current_ogen_boot') == restored.get('rollback')
        and any(entry.get('diagnostic_session') == restored.get('diagnostic_session')
                and entry.get('attempt_id') == restored.get('attempt_id')
                and entry.get('bootloader_restore_acknowledged') is True
                for entry in j.data.get('owned_probe_history', [])))
    preparing_after_restore = (preparation
        and j.data.get('phase') == 'awaiting_update_ui_observation'
        and restored_exactly)
    held_after_restore = j.data.get('phase') in ({HELD, RESUMING} if resumption else {HELD}) and restored_exactly
    # Offline compilation can proceed while power prevents a restoration. It
    # cannot change the reserved rollback or authorize a physical start.
    preparing_during_recovery = (preparation and j.data.get('phase') in PENDING
        and bool(restored.get('attempt_id'))
        and restored.get('rollback') == j.data.get('current_ogen_boot'))
    if ((j.data.get('phase') != 'installation_observed' and not preparing_after_restore
            and not held_after_restore and not preparing_during_recovery)
            or (j.data.get('boot_write_pending') is True and not preparing_during_recovery)
            or j.data.get('data_conversion_may_have_started') is not True):
        raise ValueError('An observed owned OGEN is required; resolve its pending operation first')
    return j, rollback_entry(j.data.get('current_ogen_boot', j.data['plan']['standalone']), serial)


def prepare(serial, journal, calibration, output=None, kind='gpu-dependencies', *, usb_results=False, short_usb=False):
    if type(usb_results)is not bool:raise ValueError('Explicit USB report policy required')
    if type(short_usb)is not bool or (short_usb and not usb_results):
        raise ValueError('Short diagnostics require the explicit USB report path')
    if kind in ('system-soak','system-boot-fault','system-closure'):
        if kind not in ('system-soak','system-closure') or not usb_results or short_usb:
            raise ValueError('Prepare the complete frozen release pair through system-soak with USB results')
        import release_trial
        path=release_trial.prepare(serial,journal,calibration,output)
        return path.with_name('closure.plan.json') if kind=='system-closure' else path
    scope=capabilities(kind)
    if scope['charger_read'] and not (usb_results and short_usb):
        raise ValueError('Charger reads require the short automatic public USB report')
    if scope['runtime_trial'] and (not usb_results or short_usb):
        raise ValueError('Runtime qualification requires its 45-second automatic report')
    if scope['native_scene'] and not usb_results:
        raise ValueError('Native scene qualification requires the automatic USB report')
    j, rollback = current(serial, journal, preparation=True)
    stamp = datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    directory = Path(output) if output else install.port.ROOT / 'state/devices/mt6763-tablet' / ('power' if scope['charger_read'] else 'gpu') / stamp
    directory.mkdir(mode=0o700, parents=True, exist_ok=False)
    image = directory / (kind + '.img')
    snapshot, bootloader = Path(j.data['plan']['snapshot']), Path(j.data['plan']['bootloader'])
    install.core_preview.prepare(snapshot, image, calibration_profile=calibration,
        normal_boot=True, return_to_fastboot=not scope['recovery_trial'], lab_usb=usb_results, short_usb=short_usb,
        **{k:v for k,v in scope.items() if k not in ('release_qualification','release_boot_fault','release_closure')})
    args = check_arguments(image, snapshot, bootloader)
    args.output = directory / 'verification'
    if not lab_checks.run(args):raise ValueError('GPU dependency candidate failed offline acceptance')
    _, _, meta = install.core_preview.validate(load('mt6763-tablet'), image)
    if meta.get('input_calibration_unit_sha256') != j.data['unit_selector_sha256']:
        raise ValueError('The measured input profile belongs to a different unit')
    plan = {'schema': 1, 'kind': KIND, 'device': 'mt6763-tablet',
        'probe': kind, 'unit_selector_sha256': j.data['unit_selector_sha256'],
        'installation_journal': str(j.path), 'rollback': rollback,
        'image': str(image.resolve()), 'checks': str((args.output / 'checks.json').resolve()),
        'sha256': meta['sha256'], 'diagnostic_session': meta['diagnostic_session'],
        'auto_reset_seconds': 65 if scope['recovery_trial'] else 20 if short_usb else 45, 'block_device_available': False,
        'lab_usb_report':usb_results, 'lab_usb_short':short_usb,
        **{flag:scope[key] for key,flag in ACCESS_FLAGS.items()}}
    path = directory / 'plan.json'
    install.save(path, plan)
    print('OWNED_PROBE_READY ' + str(path), flush=True)
    return path


def candidate(serial, journal, path, kind='gpu-dependencies'):
    if kind in ('system-soak','system-boot-fault','system-closure'):
        import release_trial
        return release_trial.candidate(serial,journal,path,kind)
    scope=capabilities(kind)
    j, rollback = current(serial, journal)
    plan = json.loads(read(Path(path), 65536))
    short_usb=plan.get('lab_usb_short',False)
    if type(short_usb)is not bool or (short_usb and plan.get('lab_usb_report')is not True):
        raise ValueError('Invalid short USB diagnostic declaration')
    expected = {'schema': 1, 'kind': KIND, 'device': 'mt6763-tablet',
        'probe': kind, 'unit_selector_sha256': j.data['unit_selector_sha256'],
        'installation_journal': str(j.path), 'rollback': rollback,
        'auto_reset_seconds': 65 if scope['recovery_trial'] else 20 if short_usb else 45, 'block_device_available': False}
    if any(plan.get(k) != v for k, v in expected.items()):
        raise ValueError('Prepared owned-system diagnostic or rollback binding changed')
    if any(plan.get(flag,False)is not scope[key] for key,flag in ACCESS_FLAGS.items()):
        raise ValueError('GPU access scope differs from the explicit prepared diagnostic')
    image = Path(plan['image'])
    _, _, meta = install.core_preview.validate(load('mt6763-tablet'), image)
    if type(plan.get('lab_usb_report',False))is not bool or meta.get('lab_usb_report',False)is not plan.get('lab_usb_report',False):
        raise ValueError('Prepared USB report capability differs from its image')
    if meta.get('lab_usb_short',False)is not short_usb:
        raise ValueError('Prepared USB lifetime differs from its image')
    if (meta.get('gpu_dependency_probe') is not scope['gpu_checkpoint'] or meta.get('normal_boot_probe') is not True
            or any(meta.get(key+'_probe',False)is not scope[key] for key in ACCESS_FLAGS)
            or meta.get('return_to_fastboot') is not (not scope['recovery_trial'])
            or meta.get('sha256') != plan['sha256']
            or meta.get('diagnostic_session') != plan['diagnostic_session']
            or meta.get('input_calibration_unit_sha256') != plan['unit_selector_sha256']):
        raise ValueError('Exact calibrated GPU checkpoint required')
    args = check_arguments(image, Path(j.data['plan']['snapshot']), Path(j.data['plan']['bootloader']))
    lab_checks.require_checks(Path(plan['checks']), args)
    install.core_preview.require_handoff_check(meta, args.snapshot)
    return j, plan


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def start(serial, journal, plan, kind='gpu-dependencies'):
    return start_impl(serial,journal,plan,kind)


def start_impl(serial, journal, plan, kind='gpu-dependencies', *, unattended=False):
    j, prepared = candidate(serial, journal, plan, kind)
    install.lab_safety.require('mt6763-tablet',serial,'write-trial',Path(prepared['image']),
                               rollback=Path(prepared['rollback']['image']),root=install.port.ROOT)
    lease=j.data.get('usb_boot_policy',{})
    if prepared.get('lab_usb_report',False)is not unattended:
        raise ValueError('USB diagnostic requires the autonomous runner')
    if lease.get('pending')is True:raise ValueError('Restore pending USB boot policy first')
    transport = install.transport(serial)
    if not transport.present():raise RuntimeError('Physical Fastboot is required for this prepared diagnostic')
    profile = install.core_preview.contract()
    geometry = install.require_geometry(transport, profile)
    power = probe_power.require(j, transport, prepared['diagnostic_session'])
    if unattended:
        # Admission must see a clean journal. Acquire only after that final
        # gate, inside this start transaction, never before entering it.
        import usb_boot_policy
        usb_boot_policy.acquire(j,transport)
        power = probe_power.require(j, transport, prepared['diagnostic_session'])
    # Replaying the same accepted image is a new physical attempt, even when
    # the embedded image/session is unchanged. Never rewrite its earlier result.
    attempt = {**prepared, 'attempt_id': secrets.token_hex(16), 'power_observation': power}
    j.event('owned_probe_write_pending', boot_write_pending=True, owned_probe=attempt,
            geometry_observation=geometry, boot_reply=None, usb_run_observation=None,
            probe_usb_timeline=None, probe_usb_port=None)
    operation = 'write-diagnostic-boot'
    try:
        reply = install.write_boot(transport, profile, Path(prepared['image']), prepared['sha256'])
        j.event('owned_probe_written', boot_write_pending=False, boot_reply=reply)
        operation = 'reboot-diagnostic'
        checked_reply(transport.run(['reboot'], timeout=15))
        j.event('awaiting_owned_probe_return',owned_probe={**j.data['owned_probe'],
                'bootloader_launch_acknowledged':True})
        print(('KEEP_USB_CONNECTED — autonomous public-report collection' if unattended else
               f'UNPLUG_USB_NOW — {kind}; reconnect when FASTBOOT returns'), flush=True)
        operation = 'await-diagnostic-departure'
        install.await_native_departure(transport, 0)
    except BaseException as error:
        j.event('owned_probe_needs_restore', do_not_boot_legacy=True,
                owned_probe={**j.data['owned_probe'], 'start_error': failure(operation, error)})
        raise
    return j.path


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def restore(serial, journal, *, stay_fastboot=False):
    return restore_impl(serial,journal,stay_fastboot=stay_fastboot)


def restore_impl(serial, journal, *, stay_fastboot=False):
    if type(stay_fastboot) is not bool:raise ValueError('Explicit Fastboot continuation policy required')
    j = install.InstallJournal.open(journal, serial)
    install.require_reservation(serial, j)
    import usb_boot_policy
    if j.data.get('phase')in (HELD,'installation_observed') and j.data.get('usb_boot_policy',{}).get('pending')is True:
        transport=install.transport(serial)
        if not transport.present():raise RuntimeError('Selected Fastboot is required to restore the USB boot policy')
        install.require_geometry(transport,install.core_preview.contract())
        usb_boot_policy.restore(j,transport)
        return j.path
    if j.data.get('phase') not in PENDING or not j.data.get('owned_probe'):
        raise ValueError('No owned-system probe is pending restoration')
    rollback = rollback_entry(j.data['owned_probe']['rollback'], serial)
    # Diagnostics never replace the recorded current OGEN. Another workflow
    # cannot silently retarget rollback while this diagnostic owns the journal.
    if rollback != j.data.get('current_ogen_boot', j.data['plan']['standalone']):
        raise ValueError('Current OGEN changed during the diagnostic')
    transport = install.transport(serial)
    if not transport.present():raise RuntimeError('Reconnect this unit in Fastboot to restore OGEN')
    profile = install.core_preview.contract()
    install.require_geometry(transport, profile)
    j.event('owned_probe_restore_pending', boot_write_pending=True, boot_reply=None)
    try:
        try:
            reply = install.write_boot(transport, profile, Path(rollback['image']), rollback['sha256'])
        except BaseException as error:
            j.event('owned_probe_restore_pending', owned_probe={**j.data['owned_probe'],
                'restore_error': failure('restore-ogen-boot', error)})
            raise
        j.event('owned_probe_restored', boot_write_pending=False, boot_reply=reply)
        history = list(j.data.get('owned_probe_history', []))
        history.append({**j.data['owned_probe'], 'bootloader_restore_acknowledged': True,
                        'hardware_gpu_qualified': False})
        j.event(HELD, owned_probe_history=history[-16:],
                installation_complete=False, current_ogen_boot=rollback)
    finally:
        # Independent lease: even a rejected/lost BOOT write must release it.
        # Keep BOOT pending unless its own acknowledgement was received.
        usb_boot_policy.restore(j,transport)
    if stay_fastboot:
        print('KEEP_USB_CONNECTED — known OGEN restored; remaining in FASTBOOT for the next probe', flush=True)
    else:
        boot_restored(j, transport)
    return j.path


def boot_restored(j, transport):
    # Record intent before reboot: a lost host process cannot claim an observed UI.
    j.event(RESUMING, installation_complete=False)
    checked_reply(transport.run(['reboot'], timeout=15))
    j.event('awaiting_update_ui_observation')
    print('UNPLUG_USB_NOW — exact installed OGEN restored; encrypted volume untouched', flush=True)
    install.await_native_departure(transport, 0)


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def resume(serial, journal):
    j, _rollback = current(serial, journal, resumption=True)
    if j.data.get('phase') not in (HELD, RESUMING):raise ValueError('Only a restored Fastboot hold can resume OGEN')
    if j.data.get('usb_boot_policy',{}).get('pending')is True:raise ValueError('Restore pending USB boot policy first')
    transport = install.transport(serial)
    if not transport.present():raise RuntimeError('Reconnect the selected unit in Fastboot')
    install.require_geometry(transport, install.core_preview.contract())
    boot_restored(j, transport)
    return j.path


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def run(serial,journal,plan,kind='gpu-dependencies'):
    """One bounded attempt: receive fresh evidence, restore OGEN, hold Fastboot.

    A timeout never grants a GPU capability and never retries a flash/reboot.
    Both BOOT restoration and the charger policy remain recoverable in journal.
    """
    from device_support import lab_usb
    import usb_boot_policy
    import gpu_result
    from observations import session_stages
    j,prepared=candidate(serial,journal,plan,kind)
    if prepared.get('lab_usb_report')is not True:raise ValueError('Prepare this image with --usb-results')
    install.lab_safety.require('mt6763-tablet',serial,'write-trial',Path(prepared['image']),
                               rollback=Path(prepared['rollback']['image']),root=install.port.ROOT)
    transport=install.transport(serial)
    if not transport.present():raise RuntimeError('Selected Fastboot is absent; no device state changed')
    install.require_geometry(transport,install.core_preview.contract())
    # Reject before opening the reader. start_impl repeats admission and owns
    # the policy lease after that gate; LK retains its own fresh power guard.
    probe_power.require(j,transport,prepared['diagnostic_session'])
    physical=lab_usb.selected_port(serial)
    reader=lab_usb.Reader(physical,prepared['diagnostic_session'])
    timeline=lab_usb.PortTimeline(physical)
    enumeration=lab_usb.EnumerationLog(physical)
    report=None;departed=False;returned=False;errors=[];begun=False;power_refused=False
    recovery_return=None
    recovery_test=prepared.get('recovery_trial_access',False)
    frozen_path=None
    def preserve(frozen):
        nonlocal frozen_path
        attempt=j.data['owned_probe']['attempt_id']
        path=Path(plan).resolve().parent/(attempt+'-usb-capture.json')
        repository.save(install.port.ROOT,path,{**frozen,'attempt_id':attempt,'image_sha256':prepared['sha256'],
            'physical_usb_port':physical,'recorded_at':datetime.now(timezone.utc).isoformat()})
        frozen_path=path
        j.event(j.data['phase'],owned_probe={**j.data['owned_probe'],'usb_capture':str(path),
            'usb_capture_ref':repository.reference(install.port.ROOT,path,32768)})
        print('NATIVE_USB_CAPTURE '+str(path),flush=True)
    try:
        start_impl(serial,journal,plan,kind,unattended=True);begun=True;departed=True
        j=install.InstallJournal.open(journal,serial)
        j.event(j.data['phase'],probe_usb_port=physical)
        start_time=time.monotonic();deadline=start_time+(750 if kind=='system-soak' else 180);next_notice=start_time
        while time.monotonic()<deadline:
            if timeline.sample(int((time.monotonic()-start_time)*1000)):
                j.event(j.data['phase'],probe_usb_timeline=timeline.result())
            present=transport.present()
            departed=departed or not present
            if present and departed:returned=True;break
            if departed and report is None and frozen_path is None and kind!='system-boot-fault':
                try:report=reader.collect(preserve=preserve)
                except (ValueError,OSError)as error:
                    message=str(error)[:240]
                    if message not in errors and len(errors)<16:errors.append(message)
                if report is not None:
                    _,stages,matched=session_stages([],report['records'],prepared['diagnostic_session'])
                    result={**report,'attempt_id':j.data['owned_probe']['attempt_id'],
                        'image_sha256':prepared['sha256'],'physical_usb_port':physical,
                        'gpu':gpu_result.summarize(stages,matched),'accelerated_ready':False}
                    if prepared.get('probe') in ('runtime-trial','runtime-recovery','system-soak','system-closure'):
                        import runtime_trial_result
                        result['runtime_trial']=runtime_trial_result.summarize(stages,matched,report['records'])
                    if prepared.get('probe') == 'native-scene':
                        import native_scene_result
                        result['native_scene'] = native_scene_result.summarize(stages,matched)
                    if prepared.get('probe') in ('charger-read','power-read','charge-trial'):
                        import charger_read_result
                        result['charger_read'] = charger_read_result.summarize(stages,matched)
                    if prepared.get('probe') == 'charge-trial':
                        import charge_trial_result
                        result['charge_trial'] = charge_trial_result.summarize(stages,matched)
                    if prepared.get('probe') == 'power-read':
                        import power_read_result
                        result['power_read'] = power_read_result.summarize(stages,matched)
                    path=Path(plan).resolve().parent/(result['attempt_id']+'-usb-report.json')
                    if path.exists():raise ValueError('Refusing to replace earlier hardware evidence')
                    install.save(path,result)
                    j.event(j.data['phase'],owned_probe={**j.data['owned_probe'],'usb_report':str(path)})
                    print('NATIVE_USB_REPORT '+str(path),flush=True)
            if recovery_test:
                from device_support import lab_connection
                import recovery_trial_result
                connection=lab_connection.inspect(serial,physical)
                if recovery_trial_result.recovery_interface(connection,prepared['unit_selector_sha256'],physical):
                    elapsed=int((time.monotonic()-start_time)*1000)
                    if report is None and kind!='system-boot-fault':
                        # Record the observed negative return immediately. A
                        # missing report cannot arrive after native execution
                        # has ended; waiting out 180/750 s adds no evidence.
                        recovery_return={'schema':1,'kind':'ogen-release-incomplete-return-observation',
                            'return_interface_observed':True,'native_report_received':False,
                            'original_serial_adb_return_observed':False,'elapsed_ms':elapsed,
                            'return_connection':connection,'host_reset_commands_after_launch':False,
                            'installation_admitted':False}
                    elif kind in ('system-boot-fault','system-closure'):
                        observed=0<elapsed<=180_000
                        recovery_return={'schema':1,'kind':('ogen-release-closure-return-observation' if kind=='system-closure' else 'ogen-release-early-recovery-observation'),
                            'original_serial_adb_return_observed':observed,'elapsed_ms':elapsed,
                            'return_connection':connection,'host_reset_commands_after_launch':False,
                            'fault_injection_stage_observed':False,'installation_admitted':False}
                    else:
                        _,stages,matched=session_stages([],report['records'],prepared['diagnostic_session'])
                        import runtime_trial_result
                        runtime=runtime_trial_result.summarize(stages,matched,report['records'])
                        recovery_return=recovery_trial_result.result(stages,matched,runtime,connection,
                            prepared['unit_selector_sha256'],physical,elapsed,extended=kind=='system-soak')
                    break
            if time.monotonic()>=next_notice:
                waiting='watchdog return to Recovery' if recovery_test else 'Fastboot'
                print('USB_PROBE_WAIT — '+(f'report received; awaiting {waiting}' if report else 'awaiting native public report'),flush=True)
                next_notice=time.monotonic()+15
            time.sleep(0.5)
        observation={'departed':departed,'returned':returned,
            'report_received':report is not None,'capture_retained':frozen_path is not None,
            'errors':errors,'hardware_authenticated':False,
            'usb_timeline':timeline.result(),'usb_enumeration':enumeration.collect()}
        if recovery_test:
            outcome={**(recovery_return or {'original_serial_adb_return_observed':False}),
                'attempt_id':j.data['owned_probe']['attempt_id'],
                'diagnostic_session':prepared['diagnostic_session'],'image_sha256':prepared['sha256'],
                'physical_usb_port':physical,'recorded_at':datetime.now(timezone.utc).isoformat(),
                'host_reset_commands_after_launch':False,'usb_run_observation':observation}
            outcome_path=Path(plan).resolve().parent/(outcome['attempt_id']+'-recovery-return.json')
            repository.save(install.port.ROOT,outcome_path,outcome)
            observation['recovery_return']=repository.reference(install.port.ROOT,outcome_path,65536)
            print('RECOVERY_RETURN_OBSERVATION '+str(outcome_path),flush=True)
        j.event(j.data['phase'],usb_run_observation=observation,
            owned_probe={**j.data['owned_probe'],'usb_observation':observation})
    except BaseException as error:
        power_refused = probe_power.refused(error)
        raise
    finally:
        reader.close()
        # Also handles a lost flash/reboot acknowledgement. Re-read the durable
        # journal: the selected device may still be waiting in Fastboot.
        if transport.present():
            pending=install.InstallJournal.open(journal,serial)
            if power_refused:
                # Do not immediately send another image to a bootloader which
                # just rejected power. Restore only the independent setting;
                # leave BOOT intent durable for explicit recovery after charge.
                install.require_geometry(transport,install.core_preview.contract())
                usb_boot_policy.restore(pending,transport)
            elif pending.data.get('phase')in PENDING or pending.data.get('usb_boot_policy',{}).get('pending')is True:
                restore_impl(serial,journal,stay_fastboot=True)
    if recovery_test:
        if not begun or not recovery_return or recovery_return.get('original_serial_adb_return_observed') is not True:
            raise RuntimeError('Autonomous Recovery return unverified; reserved restoration remains pending')
        print('KEEP_RECOVERY — autonomous ADB return observed; confirm Recovery without buttons before returning to Fastboot for reserved restoration',flush=True)
        return j.path
    if not begun or not returned:raise RuntimeError('No verified Fastboot return; restoration remains recorded if pending')
    if report is None:raise RuntimeError('OGEN restored; no native USB report received, GPU result remains unverified')
    return j.path


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def replay_capture(serial, journal):
    """Decode a saved envelope after rollback. Local unit lock, no USB calls.

    The write-ahead journal binds the original bytes, attempt, image and port.
    Parser changes need not rebuild/reflash the original diagnostic. A replay
    never alters the failed live observation or qualifies a permanent image.
    """
    from device_support import lab_usb
    import gpu_result
    from observations import session_stages
    root=install.port.ROOT
    j=install.InstallJournal.open(journal,serial)
    install.require_reservation(serial,j)
    probe=j.data.get('owned_probe',{})
    history=list(j.data.get('owned_probe_history',[]))
    matching=[i for i,e in enumerate(history) if e.get('attempt_id')==probe.get('attempt_id')]
    if (j.data.get('phase')!=HELD or j.data.get('boot_write_pending')is not False
            or j.data.get('usb_boot_policy',{}).get('pending')is True
            or len(matching)!=1 or history[matching[0]].get('bootloader_restore_acknowledged')is not True
            or probe.get('rollback')!=j.data.get('current_ogen_boot')
            or not isinstance(probe.get('attempt_id'),str)
            or re.fullmatch('[a-f0-9]{32}',probe['attempt_id'])is None):
        raise ValueError('Exact restored attempt required before offline report replay')
    path=repository.verify_reference(root,probe.get('usb_capture_ref'),32768)
    base=root/'state/devices/mt6763-tablet'
    if (not path.is_relative_to(base) or path.name!=probe['attempt_id']+'-usb-capture.json'
            or str(path)!=probe.get('usb_capture')):
        raise ValueError('Frozen capture must remain in its original board attempt')
    captured=repository.object_at(root,path,32768)
    fields={'attempt_id':probe['attempt_id'],'image_sha256':probe.get('sha256'),
            'diagnostic_session':probe.get('diagnostic_session'),'physical_usb_port':j.data.get('probe_usb_port')}
    if (any(captured.get(k)!=v for k,v in fields.items())
            or not isinstance(fields['physical_usb_port'],str)
            or re.fullmatch(r'[0-9]+-[0-9]+(?:\.[0-9]+){0,6}',fields['physical_usb_port'])is None
            or repository.digest(repository.local(root,probe['image']),32*1024**2)!=probe['sha256']):
        raise ValueError('Capture/image/port differs from the retained attempt')
    report=lab_usb.decode_capture(captured,probe['diagnostic_session'])
    _,stages,matched=session_stages([],report['records'],probe['diagnostic_session'])
    result={**report,**fields,'gpu':gpu_result.summarize(stages,matched),'accelerated_ready':False}
    if probe.get('probe') in ('runtime-trial','runtime-recovery','system-soak','system-closure'):
        import runtime_trial_result
        result['runtime_trial']=runtime_trial_result.summarize(stages,matched,report['records'])
    if probe.get('probe') == 'native-scene':
        import native_scene_result
        result['native_scene']=native_scene_result.summarize(stages,matched)
    if probe.get('probe') in ('charger-read','power-read','charge-trial'):
        import charger_read_result
        result['charger_read']=charger_read_result.summarize(stages,matched)
    if probe.get('probe') == 'charge-trial':
        import charge_trial_result
        result['charge_trial']=charge_trial_result.summarize(stages,matched)
    if probe.get('probe') == 'power-read':
        import power_read_result
        result['power_read']=power_read_result.summarize(stages,matched)
    original=path.with_name(probe['attempt_id']+'-usb-report.json')
    output=original
    # Idempotent retry after an interruption, never replace different evidence.
    if output.exists():
        if repository.object_at(root,output,65536)!=result:
            # Preserve the live report and its interpretation. A corrected
            # decoder may publish a new derived report from the same immutable
            # bytes, never replace history or demand another physical trial.
            revision=repository.identity(result)
            output=path.with_name(probe['attempt_id']+'-usb-replay-'+revision+'.json')
            if output.exists():
                if repository.object_at(root,output,65536)!=result:
                    raise ValueError('Retained replay content differs')
            else:repository.save(root,output,result)
    else:repository.save(root,output,result)
    repository.verify_reference(root,probe['usb_capture_ref'],32768)
    # The attempt archive keeps its original report identity. Campaigns replay
    # its raw bytes using the current parser; the new interpretation is a
    # separate receipt, not a reassignment of a hardware attempt.
    updated={**probe,'usb_report':str(original)}
    history[matching[0]]={**history[matching[0]],'usb_report':str(original)}
    j.event(j.data['phase'],owned_probe=updated,owned_probe_history=history,
            usb_report_replayed={'capture':probe['usb_capture_ref'],'report':repository.reference(root,output,65536)})
    return result


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def observe(serial, journal, session, receipt):
    """Manual public evidence, bound to the current probe; never attestation."""
    j = install.InstallJournal.open(journal, serial)
    install.require_reservation(serial, j)
    probe = j.data.get('owned_probe')
    if (not probe or j.data.get('phase') not in PENDING | {HELD, RESUMING, 'awaiting_update_ui_observation', 'installation_observed'}
            or not re.fullmatch('[a-fA-F0-9]{8}', session or '')
            or session.lower() != probe['diagnostic_session'][:8]
            or not re.fullmatch('[a-fA-F0-9]{8}', receipt or '')
            or int(receipt, 16) >> 24):
        raise ValueError('Visual session and eight-digit public receipt from the exact current probe required')
    observed = {'provenance': 'user-transcribed-native-screen', 'session_prefix': session.lower(),
        'receipt': receipt.upper(), 'hardware_authenticated': False,
        'gpu_identity_measured': False, 'accelerated_ready': False}
    # A photo may arrive after the restoration has already archived the probe.
    # Preserve the observation there as well before another probe replaces it.
    history = list(j.data.get('owned_probe_history', []))
    for i in range(len(history)-1, -1, -1):
        entry = history[i]
        if (entry.get('diagnostic_session') == probe['diagnostic_session']
                and entry.get('attempt_id') == probe.get('attempt_id')):
            history[i] = {**entry, 'observation': observed}
            break
    j.event(j.data['phase'], owned_probe={**probe, 'observation': observed}, owned_probe_history=history)
    return observed


@exclusive_usb(root=lambda: install.port.ROOT, purpose='installation')
def confirm_recovery(serial, journal, session, observation, *, visual=None):
    """Local replay plus operator observation; never writes or queries USB.

    The original report, passive return and exact image remain immutable. A
    confirmation cannot close the BOOT/policy restoration obligation or grant
    another image's permanent admission.
    """
    from device_support import lab_usb
    from observations import session_stages
    import recovery_trial_result
    import runtime_trial_result
    root=install.port.ROOT
    j=install.InstallJournal.open(journal,serial)
    install.require_reservation(serial,j)
    probe=j.data.get('owned_probe',{})
    if probe.get('probe') in ('system-soak','system-boot-fault'):
        import release_evidence
        return release_evidence.confirm(serial,j,session,observation,visual=visual)
    if visual is not None:raise ValueError('Display observation requires the complete release episode')
    if (j.data.get('phase') not in PENDING | {HELD}
            or probe.get('probe')!='runtime-recovery'
            or probe.get('recovery_trial_access') is not True
            or not isinstance(session,str) or re.fullmatch('[a-f0-9]{32}',session) is None
            or session!=probe.get('diagnostic_session')
            or not isinstance(probe.get('attempt_id'),str)
            or re.fullmatch('[a-f0-9]{32}',probe['attempt_id']) is None):
        raise ValueError('Exact current watchdog-recovery attempt required')
    attempt=probe['attempt_id'];port=j.data.get('probe_usb_port')
    refs={'capture':probe.get('usb_capture_ref'),
          'return':probe.get('usb_observation',{}).get('recovery_return')}
    values={}
    for name,ref in refs.items():
        limit=32768 if name=='capture' else 65536
        path=repository.verify_reference(root,ref,limit)
        suffix='usb-capture' if name=='capture' else 'recovery-return'
        if (not path.is_relative_to(root/'state/devices/mt6763-tablet')
                or path.name!=attempt+'-'+suffix+'.json'):
            raise ValueError('Recovery evidence outside the exact retained attempt')
        value=repository.object_at(root,path,limit)
        fields={'attempt_id':attempt,'diagnostic_session':session,
                'image_sha256':probe.get('sha256'),'physical_usb_port':port}
        if any(value.get(k)!=v for k,v in fields.items()):
            raise ValueError('Recovery evidence image/session/port differs')
        values[name]=value
    if repository.digest(repository.local(root,probe['image']),32*1024**2)!=probe['sha256']:
        raise ValueError('Recovery candidate bytes changed')
    raw=lab_usb.decode_capture(values['capture'],session)
    _,stages,matched=session_stages([],raw['records'],session)
    runtime=runtime_trial_result.summarize(stages,matched,raw['records'])
    observed=values['return']
    replay=recovery_trial_result.result(stages,matched,runtime,observed.get('return_connection'),
        hashlib.sha256(serial.encode()).hexdigest(),port,observed.get('elapsed_ms'))
    if (observed.get('host_reset_commands_after_launch') is not False
            or observed.get('usb_run_observation',{}).get('returned') is not False
            or observed.get('original_serial_adb_return_observed') is not True
            or replay['original_serial_adb_return_observed'] is not True):
        raise ValueError('Captured runtime and passive Recovery return did not verify')
    result={**recovery_trial_result.confirmed(replay,observation),**fields,
            'evidence':refs,'return_observed_at':observed['recorded_at'],
            'confirmed_at':datetime.now(timezone.utc).isoformat(),
            'rollback_sha256':probe['rollback']['sha256']}
    # Append distinct outcomes; a corrected/retracted operator observation is
    # retained rather than overwriting a previous statement.
    target=Path(probe['image']).parent/(attempt+'-recovery-confirmation-'+secrets.token_hex(8)+'.json')
    repository.save(root,target,result)
    for name,ref in refs.items():
        repository.verify_reference(root,ref,32768 if name=='capture' else 65536)
    j.event(j.data['phase'],owned_probe={**probe,'recovery_confirmation':
            repository.reference(root,target,65536)})
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('step', choices=('prepare', 'start', 'run', 'restore', 'resume', 'observe', 'confirm-recovery', 'replay', 'status'))
    parser.add_argument('--stay-fastboot',action='store_true')
    parser.add_argument('--usb-results',action='store_true')
    parser.add_argument('--short-usb',action='store_true')
    parser.add_argument('--serial', required=True)
    parser.add_argument('--journal', required=True, type=Path)
    parser.add_argument('--kind', choices=KINDS,default='gpu-dependencies')
    for flag in ('calibration-profile', 'output', 'plan'):parser.add_argument('--' + flag, type=Path)
    parser.add_argument('--session');parser.add_argument('--receipt')
    from recovery_trial_result import OBSERVATIONS
    parser.add_argument('--recovery-observation', choices=OBSERVATIONS)
    parser.add_argument('--visual-observation',choices=('stable','flicker','unobserved'))
    args = parser.parse_args()
    if args.visual_observation is not None and (args.step!='confirm-recovery' or args.kind!='system-soak'):
        parser.error('Display observation requires the complete release confirmation')
    if ((args.step=='confirm-recovery') != (args.recovery_observation is not None)
            or args.step=='confirm-recovery' and args.kind not in ('runtime-recovery','system-soak','system-boot-fault')):
        parser.error('Recovery observation requires the exact runtime-recovery confirmation step')
    if args.stay_fastboot and args.step != 'restore':parser.error('--stay-fastboot requires restore')
    if args.usb_results and args.step!='prepare':parser.error('--usb-results requires prepare')
    if args.short_usb and (args.step!='prepare' or not args.usb_results):
        parser.error('--short-usb requires prepare --usb-results')
    if args.step == 'prepare':
        if not args.calibration_profile:parser.error('Measured calibration is required')
        result = prepare(args.serial, args.journal, args.calibration_profile, args.output,args.kind,
                         usb_results=args.usb_results,short_usb=args.short_usb)
    elif args.step in ('start','run'):
        if not args.plan:parser.error('Prepared exact diagnostic plan required')
        result = (run if args.step=='run'else start)(args.serial, args.journal, args.plan,args.kind)
    elif args.step == 'restore':result = restore(args.serial, args.journal,stay_fastboot=args.stay_fastboot)
    elif args.step == 'resume':result = resume(args.serial, args.journal)
    elif args.step == 'observe':result = observe(args.serial, args.journal, args.session, args.receipt)
    elif args.step == 'confirm-recovery':result = confirm_recovery(args.serial,args.journal,args.session,args.recovery_observation,visual=args.visual_observation)
    elif args.step == 'replay':result = replay_capture(args.serial, args.journal)
    else:result = install.InstallJournal.open(args.journal, args.serial).data
    print(json.dumps(result, indent=2) if isinstance(result, dict) else result, flush=True)


if __name__ == '__main__':main()
