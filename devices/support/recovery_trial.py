"""Explicit, reversible native diagnostic through a board's recovery slot.

This is not the release deployment adapter. Only the recovery partition can be
written, after verifying an exact original and the selected physical board.
An interrupted session keeps a durable restore-pending journal.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

from .bringup import validate_probe
from .catalog import ROOT
from .fastboot import Fastboot, FastbootError, checked_reply, hexadecimal
from .inspection import checked_shell, connect
from .probe_profile import ProbeProfile, digest, require_trace_layout
from .operation import exclusive_usb

MAX_JOURNAL_BYTES = 512 * 1024


def original_recovery(profile, snapshot):
    directory = Path(snapshot).resolve()
    manifest = json.loads((directory / "manifest.json").read_text())
    if manifest.get("schema") != 1 or manifest.get("device") != profile.device:
        raise ValueError("Snapshot belongs to another board")
    record = manifest.get("partitions", {}).get("recovery", {})
    path = directory / "recovery.img"
    if (record.get("file") != path.name or record.get("bytes") != profile.recovery_partition_bytes
            or record.get("sha256") != profile.stock_recovery_sha256 or path.is_symlink()
            or path.stat().st_size != profile.recovery_partition_bytes
            or digest(path) != profile.stock_recovery_sha256):
        raise ValueError("Exact original recovery backup required")
    return path


class Journal:
    def __init__(self, device, kind, serial):
        self.serial = serial
        stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")
        self.path = ROOT / "state" / "devices" / device / "trials" / stamp / "session.json"
        self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=False)
        self.data = {"schema": 1, "device": device, "kind": kind, "restore_pending": False,
                     "unit_selector_sha256": hashlib.sha256(serial.encode()).hexdigest(),
                     "native_execution_observed": False, "events": []}
        self.event("prepared")

    @classmethod
    def pending(cls, path, device, serial):
        return cls.open(path, device, serial, require_pending=True)

    @classmethod
    def open(cls, path, device, serial, *, require_pending=False):
        path = Path(path).resolve()
        allowed = (ROOT / "state" / "devices" / device / "trials").resolve()
        if not path.is_relative_to(allowed) or path.name != "session.json" or path.stat().st_size > MAX_JOURNAL_BYTES:
            raise ValueError("Not a local recovery-trial journal for this board")
        data = json.loads(path.read_text())
        if (data.get("schema") != 1 or data.get("device") != device
                or data.get("kind") not in ("recovery-native-diagnostic", "recovery-original-restore")
                or (serial and 'unit_selector_sha256' in data
                    and data['unit_selector_sha256'] != hashlib.sha256(serial.encode()).hexdigest())
                or (require_pending and data.get("restore_pending") is not True)):
            raise ValueError("Journal is not an interrupted trial for this board")
        journal = cls.__new__(cls)
        journal.path, journal.data, journal.serial = path, data, serial
        return journal

    def event(self, phase, **fields):
        self.data.update(fields)
        self.data["phase"] = phase
        self.data["events"].append({"phase": phase, "at": datetime.now(timezone.utc).isoformat()})
        staged = self.path.with_suffix(".partial")
        text = json.dumps(self.data, indent=2).replace(self.serial, "[selected-device]") + "\n"
        with staged.open("w") as stream:
            os.chmod(staged, 0o600)
            stream.write(text)
            stream.flush()
            os.fsync(stream.fileno())
        staged.replace(self.path)
        descriptor = os.open(self.path.parent, os.O_DIRECTORY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)
        print(f"{phase} — {self.path}", flush=True)
        if os.environ.get('OGEN_LAB_JOB'):
            from .lab_jobs import publish_progress
            try:publish_progress(self.path,phase,root=ROOT)
            except (ValueError,OSError,KeyError,TypeError):
                # This projection never owns or interrupts a hardware restore.
                print('Workbench progress unavailable; owner journal retained',flush=True)


def recovery_anchor(journal):
    """Follow bounded, board-local restore lineage, including older journals."""
    visited = set()
    current = journal
    for _ in range(16):
        if current.path in visited:
            raise ValueError("Cyclic recovery journal lineage")
        visited.add(current.path)
        if current.data["kind"] == "recovery-native-diagnostic" or "resumes" not in current.data:
            checksum = current.data.get("original_sha256")
            if not isinstance(checksum, str) or not re.fullmatch(r"[a-f0-9]{64}", checksum):
                raise ValueError("Recovery trial has no exact original checksum")
            return current.path, checksum
        parent = current.data.get("resumes")
        if not isinstance(parent, str):
            raise ValueError("Recovery restore has no originating trial")
        current = Journal.open(parent, journal.data["device"], journal.serial)
    raise ValueError("Recovery journal lineage exceeds its bound")


def resolve_related_restores(device, profile, verified, previous):
    """Close failed resumes only after a later full physical readback succeeds."""
    if (verified.data.get("device") != device.id or profile.device != device.id or previous.data.get("device") != device.id
            or verified.data.get("phase") != "restored_and_verified" or verified.data.get("restore_pending") is not False
            or verified.data.get("boot_sha256") != profile.stock_boot_sha256
            or verified.data.get("recovery_sha256") != profile.stock_recovery_sha256):
        raise ValueError("A verified physical recovery/boot readback is required")
    root, checksum = recovery_anchor(previous)
    if checksum != profile.stock_recovery_sha256:
        raise ValueError("Restore lineage uses a different original")
    if recovery_anchor(verified) != (root, checksum):
        raise ValueError("Verified readback belongs to another recovery trial")
    resolved = []
    directory = ROOT / "state" / "devices" / device.id / "trials"
    for path in sorted(directory.glob("*/session.json")):
        if path.resolve() == verified.path:
            continue
        try:
            candidate = Journal.pending(path, device.id, verified.serial)
            anchor, expected = recovery_anchor(candidate)
        except (ValueError, OSError):
            continue
        if anchor == root and expected == checksum:
            candidate.event("restored_after_resume", restore_pending=False, resolved_by=str(verified.path))
            resolved.append(candidate.path)
    return resolved


def wait_transport(device, serial, seconds=150, *, bootloader=None):
    """Wait for this tablet only; restoration also accepts a later Fastboot arrival.

    None means the selected bootloader is present. Its identity and geometry
    still have to be verified before any write. An ADB result always belongs to
    the matching board and has completed normal startup.
    """
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if bootloader is not None and bootloader.present():
                return None
            adb = connect(device, serial)
            if checked_shell(adb, "getprop sys.boot_completed") == "1":
                return adb
        except (RuntimeError, OSError, subprocess.SubprocessError):
            pass
        time.sleep(2)
    if bootloader is not None:
        raise RuntimeError("Selected tablet has no usable ADB or Fastboot transport; restoration remains pending")
    raise RuntimeError("Selected tablet did not return to its installed OS; restoration remains pending")


def wait_normal(device, serial, seconds=150):
    return wait_transport(device, serial, seconds)


def root_normal(device, serial, adb):
    if checked_shell(adb, "id").startswith("uid=0("):
        return adb
    subprocess.run(adb.prefix + ["root"], capture_output=True, text=True, timeout=10, check=True)
    adb = wait_normal(device, serial, seconds=20)
    if not checked_shell(adb, "id").startswith("uid=0("):
        raise RuntimeError("Readback requires the tablet's previously authorized root transport")
    return adb


def remote_hash(adb, partition):
    if partition not in ("boot", "recovery"):
        raise ValueError("Not a diagnostic partition")
    path = "/dev/block/by-name/" + partition
    result = checked_shell(adb, "sha256sum " + path)
    match = re.fullmatch(r"([a-f0-9]{64})\s+" + re.escape(path), result)
    if not match:
        raise RuntimeError("Missing exact partition readback hash")
    return match[1]


def require_battery(adb):
    capacity = checked_shell(adb, "cat /sys/class/power_supply/battery/capacity")
    if not capacity.isascii() or not capacity.isdigit() or not 50 <= int(capacity) <= 100:
        raise RuntimeError("Recovery trial requires at least 50% battery")


def trace_records(adb):
    """Return our bounded diagnostic records only, never other console content."""
    records = []
    for name in checked_shell(adb, "ls -1 /sys/fs/pstore").splitlines():
        if not re.fullmatch(r"console-ramoops(?:-[0-9]+)?", name):
            continue
        result = subprocess.run(adb.prefix + ["shell", "-T", "head", "-c", "262144",
                                             "/sys/fs/pstore/" + name], capture_output=True, timeout=15)
        if result.returncode:
            continue
        records.extend(match.group().decode("ascii") for match in re.finditer(
            rb"OGEN_BOOT_V1 id=00050001 stage=[0-9a-f]{8} a=[0-9a-f]{16} b=[0-9a-f]{16}", result.stdout))
    from .probe_session import MAX_TRACE_RECORDS
    if len(records) > MAX_TRACE_RECORDS:
        raise ValueError("Native evidence exceeds the collector envelope; no records were silently truncated")
    return records


def enter_bootloader(adb, transport):
    subprocess.run(adb.prefix + ["reboot", "bootloader"], timeout=15, check=True)
    deadline = time.monotonic() + 40
    while time.monotonic() < deadline:
        if transport.present():
            return
        time.sleep(1)
    raise RuntimeError("Selected bootloader did not appear")


def require_recovery_board(transport, profile):
    transport.require_board(profile.bootloader_version, profile.boot_partition_bytes)
    if hexadecimal(transport.getvar("partition-size:recovery")) != profile.recovery_partition_bytes:
        raise FastbootError("Recovery geometry differs from the saved original")


def write_recovery(transport, profile, image, checksum):
    # Deliberately no partition argument. No erase, boot, factory or user
    # partition can be selected by metadata or a command-line option.
    size = image.stat().st_size
    if (not 2048 <= size <= profile.recovery_partition_bytes
            or size > hexadecimal(transport.getvar("max-download-size"))):
        raise ValueError("Recovery artifact changed or exceeds the device bounds")
    raw = image.read_bytes()
    if len(raw) != size or hashlib.sha256(raw).hexdigest() != checksum:
        raise ValueError("Recovery artifact changed before transfer")
    # Hold exact verified bytes while fastboot opens its file; a parallel build
    # cannot substitute another image between validation and the USB transfer.
    with tempfile.TemporaryDirectory(prefix="ogen-recovery-") as folder:
        staged = Path(folder) / "recovery.img"
        staged.write_bytes(raw)
        staged.chmod(0o400)
        result = checked_reply(transport.run(["flash", "recovery", str(staged)], timeout=60))
    if not re.search(r"Writing\s+'recovery'\s+OKAY", result):
        raise FastbootError("No explicit recovery write acknowledgement: " + result)
    return result


def reboot_original(transport, profile, journal):
    """Reconcile a missing reboot ACK; never retry a flash or infer success.

    The transport may have already disappeared into normal boot. A second
    reboot is allowed once only if fresh reads prove the same board is still
    serving Fastboot. Both paths still require full normal-OS readback.
    """
    try:
        transport.reboot()
    except subprocess.TimeoutExpired as error:
        journal.event('original_reboot_unconfirmed',reboot_error=str(error))
        if transport.present():
            require_recovery_board(transport,profile)
            journal.event('original_reboot_after_observed_fastboot',original_rewrite_required=False)
            try:
                reply=checked_reply(transport.run(['reboot'],timeout=30))
                journal.event('original_reboot_requested',original_reboot_reply=reply)
            except subprocess.TimeoutExpired as retry_error:
                journal.event('original_reboot_unconfirmed',reboot_error=str(retry_error))


def restore(device, profile, original, serial, transport, journal, *, arrival_seconds=150):
    journal.event("restoring", restore_pending=True)
    adb = wait_transport(device, serial, seconds=arrival_seconds, bootloader=transport)
    if adb is not None:
        hashes = None
        try:
            adb = root_normal(device, serial, adb)
            journal.event("pre_restore_observation", trace_records=trace_records(adb))
            hashes = (remote_hash(adb, "boot"), remote_hash(adb, "recovery"))
        except (RuntimeError, OSError, subprocess.SubprocessError) as error:
            # Diagnostics can never prevent restoration of the saved original.
            journal.event("trace_capture_unavailable", capture_error=str(error))
            adb = wait_normal(device, serial)  # root may have replaced the USB transport
        if hashes is not None:
            if hashes[0] != profile.stock_boot_sha256:
                raise RuntimeError("Boot changed outside the recovery trial; restore stopped before any write")
            if hashes[1] == profile.stock_recovery_sha256:
                journal.event("restored_and_verified", restore_pending=False,
                              recovery_sha256=hashes[1], boot_sha256=hashes[0],
                              write_required=False)
                return
        require_battery(adb)
        enter_bootloader(adb, transport)
    require_recovery_board(transport, profile)
    reply = write_recovery(transport, profile, original, profile.stock_recovery_sha256)
    journal.event("original_written", restore_reply=reply)
    reboot_original(transport,profile,journal)
    adb = root_normal(device, serial, wait_normal(device, serial, seconds=max(150, arrival_seconds)))
    if (remote_hash(adb, "recovery") != profile.stock_recovery_sha256
            or remote_hash(adb, "boot") != profile.stock_boot_sha256):
        raise RuntimeError("Restoration readback mismatch")
    journal.event("restored_and_verified", restore_pending=False,
                  recovery_sha256=profile.stock_recovery_sha256, boot_sha256=profile.stock_boot_sha256)


def reversible_trial(journal, write, boot_and_observe, rollback):
    """Write intent is durable before USB: even an uncertain write rolls back."""
    journal.event("write_intent", restore_pending=True)
    try:
        reply = write()
        journal.event("diagnostic_written", write_reply=reply)
        boot_and_observe()
    except BaseException as error:
        journal.event("trial_interrupted", error=str(error))
        raise
    finally:
        try:
            rollback()
        except BaseException as error:
            journal.event("restore_pending", restore_pending=True, restore_error=str(error))
            raise


@exclusive_usb(root=lambda: ROOT)
def run_recovery_trial(device, image, snapshot, serial):
    profile, image, metadata = validate_probe(device, image, recovery=True)
    original = original_recovery(profile, snapshot)
    from .lab_safety import require
    require(device.id, serial, 'write-trial', image, rollback=original, root=ROOT)
    adb = root_normal(device, serial, connect(device, serial))
    require_trace_layout(adb, profile)
    require_battery(adb)
    if (remote_hash(adb, "boot") != profile.stock_boot_sha256
            or remote_hash(adb, "recovery") != profile.stock_recovery_sha256):
        raise RuntimeError("Tablet partitions changed since the saved baseline")
    executable = shutil.which("fastboot")
    if executable is None:
        raise RuntimeError("fastboot absent")
    transport = Fastboot(executable, serial)
    journal = Journal(device.id, "recovery-native-diagnostic", serial)
    journal.event("preflight_verified", image_sha256=metadata["sha256"],
                  original_sha256=profile.stock_recovery_sha256, snapshot=str(original.parent),
                  trace_baseline=trace_records(adb))
    try:
        enter_bootloader(adb, transport)
        require_recovery_board(transport, profile)
    except BaseException:
        if transport.present():
            transport.reboot()
        raise

    def observe():
        reply = checked_reply(transport.run(list(profile.recovery_command)))
        if "OKAY" not in reply:
            raise FastbootError("Recovery reboot was not acknowledged")
        journal.event("recovery_requested", reboot_reply=reply)
        current = root_normal(device, serial, wait_normal(device, serial))
        journal.event("returned_to_installed_os", trace_records=trace_records(current))
        result = subprocess.run(current.prefix + ["shell", "-T", "head", "-c", str(metadata["bytes"]),
                                                 "/dev/block/by-name/recovery"], capture_output=True, timeout=15)
        if result.returncode or hashlib.sha256(result.stdout).hexdigest() != metadata["sha256"]:
            raise RuntimeError("Diagnostic recovery bytes did not read back exactly")
        journal.event("diagnostic_readback_verified", diagnostic_readback_sha256=metadata["sha256"])

    reversible_trial(journal,
                     lambda: write_recovery(transport, profile, image, metadata["sha256"]), observe,
                     lambda: restore(device, profile, original, serial, transport, journal))
    return journal.path


@exclusive_usb(root=lambda: ROOT)
def restore_recovery(device, snapshot, serial, *, trial=None, arrival_seconds=150):
    if not isinstance(arrival_seconds, int) or not 1 <= arrival_seconds <= 1800:
        raise ValueError("Restoration arrival timeout must be 1..1800 seconds")
    profile = ProbeProfile.load(device)
    original = original_recovery(profile, snapshot)
    previous = Journal.pending(trial, device.id, serial) if trial is not None else None
    if previous is not None and recovery_anchor(previous)[1] != profile.stock_recovery_sha256:
        raise ValueError("Interrupted trial used a different original recovery")
    executable = shutil.which("fastboot")
    if executable is None:
        raise RuntimeError("fastboot absent")
    journal = Journal(device.id, "recovery-original-restore", serial)
    journal.event("original_verified", original_sha256=profile.stock_recovery_sha256,
                  snapshot=str(original.parent))
    if previous is not None:
        journal.event("resuming_interrupted_trial", resumes=str(previous.path),
                      original_sha256=profile.stock_recovery_sha256, snapshot=str(original.parent))
    try:
        restore(device, profile, original, serial, Fastboot(executable, serial), journal,
                arrival_seconds=arrival_seconds)
    except BaseException as error:
        journal.event("restore_pending", restore_pending=True, restore_error=str(error))
        raise
    if previous is not None:
        resolve_related_restores(device, profile, journal, previous)
    return journal.path
