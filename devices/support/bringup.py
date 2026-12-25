"""Observed-board bring-up sessions, never promoted to release deployment."""
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import time

from .catalog import ROOT
from .fastboot import Fastboot
from .inspection import connect, checked_shell
from .probe_profile import ProbeProfile, require_trace_layout
from .probe_image import decode_kernel, verify_probe_bytes
from .boot_image import parse_header
from .probe_session import extract as diagnostic_session
from .operation import exclusive_usb


def validate_probe(device, image, *, recovery=False):
    profile = ProbeProfile.load(device)
    image = Path(image).resolve()
    if image.with_suffix(".json").stat().st_size > 16384:
        raise ValueError("Diagnostic metadata exceeds its size limit")
    metadata = json.loads(image.with_suffix(".json").read_text())
    if (metadata["schema"] != 1 or metadata["device"] != device.id
            or metadata["kind"] != "native-diagnostic-probe" or metadata["persistent_installation"] is not False
            or metadata["stock_template_sha256"] != profile.stock_boot_sha256
            or metadata["board_dtb_sha256"] != profile.board_dtb_sha256
            or metadata.get("firmware_command_line") != profile.firmware_command_line
            or metadata.get("boot_path") != ("recovery" if recovery else "temporary")
            or metadata.get("diagnostic_mode") not in ("visual", "trace")
            or metadata["load_address"] != profile.load_address):
        raise ValueError("Diagnostic image and selected BSP differ")
    if not 2048 <= image.stat().st_size == metadata["bytes"] <= profile.maximum_transfer_bytes:
        raise ValueError("Invalid diagnostic image size")
    with image.open("rb") as stream:
        encoded = stream.read(profile.maximum_transfer_bytes + 1)
    if len(encoded) != metadata["bytes"] or hashlib.sha256(encoded).hexdigest() != metadata["sha256"]:
        raise ValueError("Diagnostic image checksum mismatch")
    if verify_probe_bytes(encoded, profile, recovery=recovery) != metadata["native_payload_sha256"]:
        raise ValueError("Native payload checksum mismatch")
    kernel = parse_header(encoded[:1660], len(encoded))["components"]["kernel"]
    native, _ = decode_kernel(encoded[kernel["offset"]:kernel["offset"] + kernel["bytes"]], profile)
    if metadata.get("diagnostic_session") != diagnostic_session(native):
        raise ValueError("Diagnostic session metadata differs from the executable")
    return profile, image, metadata


@exclusive_usb(root=lambda: ROOT)
def run_probe(device, image, serial):
    profile, image, metadata = validate_probe(device, image)
    from .lab_safety import require
    require(device.id, serial, 'ram-trial', image, root=ROOT)
    adb = connect(device, serial)
    require_trace_layout(adb, profile)
    # Resolve the same physical USB serial *after* binding ADB's transport.
    result = subprocess.run(adb.prefix + ["get-serialno"], capture_output=True, text=True, timeout=5)
    selected = result.stdout.strip()
    if result.returncode or selected != serial:
        raise RuntimeError("USB serial changed before handoff")
    capacity = checked_shell(adb, "cat /sys/class/power_supply/battery/capacity")
    if not capacity.isascii() or not capacity.isdigit() or not 50 <= int(capacity) <= 100:
        raise RuntimeError("Battery does not meet this board's test threshold")
    tool = shutil.which("fastboot")
    if not tool:
        raise RuntimeError("fastboot absent")
    report = {"schema": 1, "device": device.id, "kind": "native-diagnostic-probe",
              "diagnostic_mode": metadata["diagnostic_mode"],
              "image_sha256": metadata["sha256"], "started_at": datetime.now(timezone.utc).isoformat(),
              "partition_writes": False, "native_execution_observed": False, "exchanges": []}

    class Recorded(Fastboot):
        def run(self, args, timeout=8):
            result = super().run(args, timeout)
            output = (result.stdout + result.stderr).replace(selected, "[selected-device]")
            report["exchanges"].append({"command": args, "returncode": result.returncode, "output": output})
            print(output, end="", flush=True)
            return result

    bootloader = Recorded(tool, selected)
    present = False
    acknowledged = False
    try:
        subprocess.run(adb.prefix + ["reboot", "bootloader"], timeout=15, check=True)
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            if bootloader.present():
                present = True
                break
            time.sleep(1)
        if not present:
            raise RuntimeError("Selected USB bootloader did not appear")
        bootloader.require_board(profile.bootloader_version, profile.boot_partition_bytes)
        report["boot_reply"] = bootloader.boot(image)
        acknowledged = True
        report["boot_acknowledged_at"] = datetime.now(timezone.utc).isoformat()
        print("Diagnostic envoyé ; exécution native à confirmer sur l'appareil.", flush=True)
    except (RuntimeError, OSError, subprocess.SubprocessError) as error:
        report["error"] = str(error).replace(selected, "[selected-device]")
        raise
    finally:
        if present and not acknowledged:
            try:
                report["fallback_reboot"] = bootloader.reboot()
            except (RuntimeError, OSError, subprocess.SubprocessError) as error:
                report["reboot_error"] = str(error).replace(selected, "[selected-device]")
        report["boot_command_acknowledged"] = acknowledged
        path = ROOT / "artifacts" / "devices" / device.id / f"probe-{image.stem}.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(report, indent=2) + "\n")
        print(f"Session : {path}", flush=True)
    return report
