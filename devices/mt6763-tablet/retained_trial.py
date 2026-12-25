#!/usr/bin/env python3
"""One T40 recovery trial with retained-SRAM observation and mandatory rollback."""
import argparse
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

import port
sys.path.insert(0, str(port.ROOT / "scripts"))
from observations import summarize
from device_support.bringup import validate_probe
from device_support.catalog import load
from device_support.fastboot import Fastboot, checked_reply
from device_support.inspection import connect, checked_shell
from device_support.operation import exclusive_usb
from device_support.probe_profile import require_trace_layout
from device_support.recovery_trial import (
    Journal, enter_bootloader, original_recovery, remote_hash, require_battery,
    require_recovery_board, restore, reversible_trial, root_normal, trace_records, wait_normal, wait_transport, write_recovery,
)
from ram_trial import require_no_pending_restore, require_originals


def decode_progress(text):
    match = re.match(r"ram console header, hw_status: ([0-9]+), fiq step ([0-9]+)\.", text)
    if match is None or any(int(n) > 0xffffffff for n in match.groups()):
        raise ValueError("Missing or invalid retained-SRAM header")
    status, word = map(int, match.groups())
    ours = word & 0xfffff000 == 0x4f470000 and word & 15 in (1, 2)
    return {"hardware_status": status, "progress_word": word, "ogen_marker": ours,
            "stage": (word >> 4) & 255 if ours else None, "el": word & 15 if ours else None}


def collect(adb):
    return decode_progress(checked_shell(adb, "head -c 256 /proc/last_kmsg"))


def request_recovery(transport, profile, journal, *, return_to_fastboot=False):
    reply = checked_reply(transport.run(list(profile.recovery_command)))
    if "OKAY" not in reply:
        raise RuntimeError("Recovery reboot not acknowledged")
    # Time-critical physical guidance precedes the post-command disk sync.
    # The durable write_intent already protects rollback before any USB write.
    # A slow host filesystem must not consume the entire observation window.
    print("UNPLUG_USB_NOW — reconnect when FASTBOOT appears" if return_to_fastboot else
          "UNPLUG_USB_NOW — reconnect after the normal system returns", flush=True)
    journal.event("recovery_requested", reboot_reply=reply,
                  operator_action="unplug-fastboot" if return_to_fastboot else "unplug-stock")


def await_native_departure(transport,seconds):
    """A lingering initial LK endpoint is not a return from native execution."""
    began=time.monotonic();deadline=began+10
    while transport.present():
        if time.monotonic()>=deadline:raise RuntimeError('Initial bootloader did not depart after the recovery request')
        time.sleep(0.2)
    # The accepted native image has a fixed 45-second reset contract. Replugging
    # too early must not turn inherited USB descriptors into an observed return.
    while True:
        remaining=seconds-(time.monotonic()-began)
        if remaining<=0:break
        time.sleep(min(0.3,remaining))


@exclusive_usb(root=lambda: port.ROOT)
def run(image, snapshot, serial, *, core_preview=False, return_timeout=600, storage_reference=None, write_fixture=None, volume_fixture=None):
    if not 60<=return_timeout<=1800:
        raise ValueError('USB return timeout must be between 60 and 1800 seconds')
    port.require_isolated_profile()
    require_no_pending_restore()
    device = load("mt6763-tablet")
    if core_preview:
        import core_preview as adapter
        profile, image, metadata = adapter.validate(device, image)
        if metadata.get('boot_path')!='recovery':raise ValueError('Recovery trial cannot accept a normal-boot artifact')
        adapter.require_handoff_check(metadata, snapshot)
        observer = adapter.summarize
    else:
        profile, image, metadata = validate_probe(device, image, recovery=True)
        observer = summarize
    if metadata["diagnostic_mode"] not in ("trace", "visual"):
        raise ValueError("Unknown native diagnostic mode")
    if metadata.get('storage_layout_probe'):
        from storage_reference import validate as validate_reference
        validate_reference(storage_reference,hashlib.sha256(serial.encode()).hexdigest())
    calibrated_unit=metadata.get('input_calibration_unit_sha256')
    if calibrated_unit is not None and calibrated_unit!=hashlib.sha256(serial.encode()).hexdigest():
        raise ValueError('Input calibration profile belongs to another selected device')
    original = original_recovery(profile, snapshot)
    from device_support.lab_safety import require
    require(device.id, serial, 'write-trial', image, rollback=original, root=port.ROOT)
    tool = shutil.which("fastboot")
    if not tool:
        raise RuntimeError("fastboot absent")
    adb = root_normal(device, serial, connect(device, serial))
    require_trace_layout(adb, profile)
    require_originals(adb, profile)
    require_battery(adb)
    fixture=None
    if metadata.get('storage_write_probe'):
        import json,storage_fixture
        from device_support.discovery.bundle import read
        from device_support import lab_fixture
        if write_fixture is None:raise ValueError('A private disposable file fixture is required by this image')
        fixture=json.loads(read(write_fixture,65536));storage_fixture.validate(fixture,serial)
        if (fixture['payload_sha256']!=metadata.get('storage_fixture_sha256')
            or lab_fixture.decode_plan(storage_fixture.encode(fixture))!=metadata.get('storage_write_scope')):
            raise ValueError('Image write scope differs from the selected disposable file')
        proof=storage_fixture.verify(adb,fixture)
        if not all(proof[k] for k in ('extent_unchanged','file_matches_expected','raw_matches_expected','file_matches_raw','guard_bytes_verified')):
            raise ValueError('Disposable file mapping or preimage changed before bootloader entry')
    volume=None
    if metadata.get('storage_volume_probe'):
        import json,storage_volume_fixture
        from device_support.discovery.bundle import read
        from device_support import lab_volume
        if volume_fixture is None:raise ValueError('A private checked factory volume is required by this image')
        volume=json.loads(read(volume_fixture,65536))
        storage_volume_fixture.validate_unit(volume,hashlib.sha256(serial.encode()).hexdigest())
        if (volume['payload_sha256']!=metadata.get('storage_volume_sha256')
            or lab_volume.decode_plan(lab_volume.encode(volume))!=metadata.get('storage_volume_scope')):
            raise ValueError('Factory volume differs from the exact image scope')
        storage_volume_fixture.verify(adb,volume)
    baseline = collect(adb)
    console_before = trace_records(adb)
    if metadata.get("diagnostic_session") and observer([], console_before, metadata["diagnostic_session"])["diagnostic_session_matched"]:
        raise RuntimeError("This diagnostic session already exists; prepare a fresh image before another trial")
    if baseline["ogen_marker"]:
        raise RuntimeError("An existing OGEN SRAM marker must not be mistaken for a new execution")
    journal = Journal(device.id, "recovery-native-diagnostic", serial)
    journal.event("preflight_verified", image_sha256=metadata["sha256"],
                  original_sha256=profile.stock_recovery_sha256, snapshot=str(original.parent),
                  retained_sram_before=baseline, observation="T40 retained SRAM progress word",
                  trace_records_before=console_before,
                  diagnostic_session=metadata.get("diagnostic_session"),
                  artifact_kind=metadata["kind"],
                  return_to_fastboot=metadata.get('return_to_fastboot',False),
                  storage_reference=storage_reference,
                  storage_write_fixture=fixture,
                  storage_volume_fixture=volume,
                  storage_volume_fixture_path=str(Path(volume_fixture).resolve()) if volume else None,
                  storage_write_fixture_path=str(Path(write_fixture).resolve()) if fixture else None,
                  unit_selector_sha256=hashlib.sha256(serial.encode()).hexdigest(),
                  return_timeout_seconds=return_timeout,
                  diagnostic_mode=metadata["diagnostic_mode"])
    transport = Fastboot(tool, serial)
    try:
        enter_bootloader(adb, transport)
        require_recovery_board(transport, profile)
    except BaseException:
        if transport.present():
            transport.reboot()
        raise

    def observe():
        returning=metadata.get('return_to_fastboot',False)
        request_recovery(transport, profile, journal,return_to_fastboot=returning)
        if returning:
            await_native_departure(transport,45)
            arrived=wait_transport(device,serial,seconds=return_timeout,bootloader=transport)
            if arrived is None:
                require_recovery_board(transport,profile)
                journal.event('fastboot_return_observed',native_fastboot_return_observed=True)
                return
        else:arrived=wait_normal(device,serial,seconds=return_timeout)
        current = root_normal(device, serial, arrived)
        observed = collect(current)
        console_after = trace_records(current)
        console = observer(console_before, console_after, metadata.get("diagnostic_session"))
        journal.event("retained_sram_collected", retained_sram_after=observed,
                      trace_records_after=console_after, console_observation=console,
                      installed_kernel_boot_reason=checked_shell(current, "getprop ro.boot.bootreason"))
        result = subprocess.run(current.prefix + ["shell", "-T", "head", "-c", str(metadata["bytes"]),
                                                 "/dev/block/by-name/recovery"], capture_output=True, timeout=15)
        if result.returncode or hashlib.sha256(result.stdout).hexdigest() != metadata["sha256"]:
            raise RuntimeError("Diagnostic partition readback differs from the prepared image")
        journal.event("diagnostic_readback_verified", diagnostic_readback_sha256=metadata["sha256"],
                      native_execution_observed=observed["ogen_marker"] or console["native_execution_observed"])

    reversible_trial(journal,
                     lambda: write_recovery(transport, profile, image, metadata["sha256"]), observe,
                     lambda: restore(device, profile, original, serial, transport, journal))
    if journal.data.get('native_fastboot_return_observed') is True:
        # The prototype returns directly to LK. Capture retained boot evidence
        # only AFTER verified original restoration and its single normal boot.
        # Never invent a readback of the experimental image after it is gone.
        current=root_normal(device,serial,connect(device,serial))
        console_after=trace_records(current);observed=collect(current)
        console=observer(console_before,console_after,metadata.get('diagnostic_session'))
        journal.event('restored_and_verified',retained_sram_after=observed,
                      trace_records_after=console_after,console_observation=console,
                      native_execution_observed=observed['ogen_marker'] or console['native_execution_observed'],
                      diagnostic_image_readback_after_native_return=False)
    return journal.path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--snapshot", type=Path, required=True)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--core-preview", action="store_true", help="run only an explicitly packaged shared-core development preview")
    from device_support.lab_trial import return_timeout
    parser.add_argument('--return-timeout',type=return_timeout,default=600)
    args = parser.parse_args()
    try:
        print(run(args.image, args.snapshot, args.serial, core_preview=args.core_preview,return_timeout=args.return_timeout))
    except (ValueError, KeyError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(2, str(error).replace(args.serial, "[selected-device]") + "\n")


if __name__ == "__main__":
    main()
