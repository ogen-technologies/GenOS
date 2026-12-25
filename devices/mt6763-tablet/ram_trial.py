#!/usr/bin/env python3
"""Run one T40 experimental RAM boot. No flash, erase or recovery command.

Requires the exact inspected firmware and original boot/recovery hashes both
before and after the trial. A transport acknowledgement never confirms Rust.
"""
import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

import port
import ram_image
from device_support.catalog import load
from device_support.fastboot import Fastboot
from device_support.inspection import connect, checked_shell
from device_support.operation import exclusive_usb
from device_support.probe_profile import require_trace_layout
from device_support.recovery_trial import (
    Journal, MAX_JOURNAL_BYTES, enter_bootloader, remote_hash, require_battery, root_normal, trace_records, wait_normal,
)


def require_no_pending_restore():
    for path in (port.ROOT / "state" / "devices" / "mt6763-tablet" / "trials").glob("*/session.json"):
        data = json.loads(ram_image.read_bounded(path, MAX_JOURNAL_BYTES))
        if data.get("restore_pending") is not False:
            raise RuntimeError("Resolve the existing recovery trial before another boot: " + str(path))


def require_originals(adb, contract):
    if (remote_hash(adb, "boot") != contract.stock_boot_sha256
            or remote_hash(adb, "recovery") != contract.stock_recovery_sha256):
        raise RuntimeError("Boot/recovery differ from the verified original baseline")
    result = checked_shell(adb, "sha256sum /dev/block/by-name/lk")
    if not re.fullmatch(ram_image.LK_SHA256 + r"\s+/dev/block/by-name/lk", result):
        raise RuntimeError("LK differs from the privately inspected firmware")
    if checked_shell(adb, "getenforce") != "Enforcing":
        raise RuntimeError("Installed-system baseline changed: expected SELinux Enforcing")


@exclusive_usb(root=lambda: port.ROOT)
def run(image, serial):
    port.require_isolated_profile()
    require_no_pending_restore()
    contract, payload, metadata = ram_image.validate_artifact(image)
    from device_support.lab_safety import require
    require(contract.device, serial, 'ram-trial', image, root=port.ROOT)
    device = load(contract.device)
    tool = shutil.which("fastboot")
    if not tool:
        raise RuntimeError("fastboot absent")
    adb = root_normal(device, serial, connect(device, serial))
    if checked_shell(adb, "getprop sys.boot_completed") != "1":
        raise RuntimeError("Normal startup must complete before a RAM trial")
    require_originals(adb, contract)
    require_trace_layout(adb, contract)
    require_battery(adb)
    before = trace_records(adb)
    journal = Journal(contract.device, ram_image.KIND, serial)
    journal.event("baseline_verified", image_sha256=metadata["sha256"], partition_writes=False,
                  diagnostic_mode=metadata["diagnostic_mode"], original_hashes_verified=True,
                  normal_return_verified=False, trace_records_before=before)
    transport = Fastboot(tool, serial)
    # The transfer consumes an immutable private snapshot of verified bytes.
    # A rebuild/rename of the original artifact cannot alter this trial.
    with tempfile.TemporaryDirectory(prefix="ram-handoff-", dir=journal.path.parent) as folder:
        staged = Path(folder) / "probe.img"
        staged.write_bytes(payload)
        staged.chmod(0o400)
        acknowledged = False
        handoff_error = None
        try:
            journal.event("enter_bootloader_intent")
            enter_bootloader(adb, transport)
            transport.require_board(contract.bootloader_version, contract.boot_partition_bytes)
            journal.event("ram_boot_intent")
            reply = transport.boot(staged)
            acknowledged = True
            journal.event("ram_boot_acknowledged", boot_reply=reply)
        except (OSError, RuntimeError, subprocess.SubprocessError) as error:
            journal.event("ram_boot_error", error=str(error))
            handoff_error = error
        finally:
            # No blind retry of a possibly accepted boot command. Reboot only
            # if the bootloader is still reachable after a rejected handoff.
            if not acknowledged:
                try:
                    if transport.present():
                        journal.event("fallback_reboot", reply=transport.reboot())
                except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                    journal.event("fallback_unavailable", fallback_error=str(error))
        try:
            adb = wait_normal(device, serial, seconds=150)
            adb = root_normal(device, serial, adb)
            require_originals(adb, contract)
            after = trace_records(adb)
            journal.event("normal_return_verified", normal_return_verified=True,
                          trace_records_after=after, trace_contents_changed=after != before)
        except (OSError, RuntimeError, subprocess.SubprocessError) as error:
            journal.event("normal_return_unverified", error=str(error))
            raise
        if handoff_error is not None:
            raise handoff_error
    return journal.path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--serial", required=True, help="explicit physical USB device; never choose the first result")
    args = parser.parse_args()
    try:
        print(run(args.image, args.serial))
    except (ValueError, KeyError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(2, str(error).replace(args.serial, "[selected-device]") + "\n")


if __name__ == "__main__":
    main()
