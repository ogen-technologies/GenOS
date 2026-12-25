"""Read-only physical preparation, separate from deployment and native drivers.

Only a selected USB ADB transport is used. No root/reboot/flash/erase command is
implemented here. A matching declaration does not make a BSP bootable.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

from .catalog import ROOT
from .evidence import Adb, collect, render_report

# Small non-user partitions only. Keep factory calibration, credentials, IMEI,
# userdata and whole disks out of development snapshots.
BOOT_PARTITIONS = ("boot", "recovery", "dtbo")
MAX_PARTITION_BYTES = 64 * 1024 * 1024
MAX_SNAPSHOT_BYTES = 128 * 1024 * 1024


def checked_shell(adb, command):
    result = adb.shell(command)
    if result["returncode"]:
        raise RuntimeError(f"Lecture refusée : {command}: {result['stderr'][:256]}")
    return result["stdout"].strip()


def connect(device, serial=None):
    if device.inspection is None or device.inspection.adapter != "adb-usb":
        raise ValueError(f"{device.id}: aucun adaptateur d'inspection USB")
    executable = shutil.which("adb")
    if executable is None:
        raise RuntimeError("ADB absent sur l'hôte ; il ne fait pas partie de l'OS")
    adb = Adb(executable, serial)
    actual = {key: checked_shell(adb, "getprop " + key) for key in
              ("ro.product.board", "ro.hardware")}
    if actual != {"ro.product.board": device.inspection.board,
                  "ro.hardware": device.inspection.hardware}:
        raise RuntimeError("Identité déclarée incompatible avec le BSP sélectionné ; aucune sauvegarde effectuée")
    return adb


def inspect(device, serial=None):
    adb = connect(device, serial)
    identity = checked_shell(adb, "id")
    report = collect(adb)
    # The previous standalone collector deliberately never requests root.
    # Accurately label an already privileged transport, without requesting it.
    report["collection"] = "read-only selected USB; no root request, reboot or partition write; serial excluded"
    report["root_observed"] = identity.startswith("uid=0(")
    report["device"] = device.id
    report["deployment"] = {
        "adapter": device.deployment.adapter,
        "ready": device.status == "supported" and device.kernel is not None,
        "blockers": list(device.blockers),
    }
    return report


def save_report(report, path):
    path = Path(path)
    if path.suffix != ".json":
        raise ValueError("Le rapport doit avoir l'extension .json")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    path.with_suffix(".txt").write_text(render_report(report))


def _digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _remote_digest(adb, partition):
    value = checked_shell(adb, "sha256sum /dev/block/by-name/" + partition)
    match = re.fullmatch(r"([a-f0-9]{64})\s+/dev/block/by-name/" + partition, value)
    if not match:
        raise RuntimeError("Empreinte de partition manquante ou ambiguë")
    return match[1]


def snapshot(device, serial=None, *, directory=None):
    """Preserve exact boot bytes and hashes; success is not a proven recovery."""
    adb = connect(device, serial)
    if not checked_shell(adb, "id").startswith("uid=0("):
        raise RuntimeError("La sauvegarde nécessite un accès root déjà autorisé ; aucun accès root demandé automatiquement")
    sizes = {}
    for name in BOOT_PARTITIONS:
        value = checked_shell(adb, "blockdev --getsize64 /dev/block/by-name/" + name)
        if not value.isascii() or not value.isdigit():
            raise RuntimeError(f"Taille invalide pour {name}")
        size = int(value)
        if not 4096 <= size <= MAX_PARTITION_BYTES or size % 512:
            raise RuntimeError(f"Partition {name} hors des limites de sauvegarde")
        sizes[name] = size
    if sum(sizes.values()) > MAX_SNAPSHOT_BYTES:
        raise RuntimeError("Sauvegarde trop volumineuse")
    now = datetime.now(timezone.utc)
    directory = Path(directory) if directory is not None else (
        ROOT / "state" / "devices" / device.id / "recovery" / now.strftime("%Y%m%dT%H%M%S.%fZ"))
    directory.parent.mkdir(parents=True, exist_ok=True)
    # Never overwrite an original, including an interrupted snapshot.
    directory.mkdir(mode=0o700, exist_ok=False)
    manifest = {"schema": 1, "device": device.id, "collected_at_utc": now.isoformat(),
                "source": "selected USB, installed kernel; serial excluded",
                "recovery_tested": False, "partitions": {}}
    for name, size in sizes.items():
        before = _remote_digest(adb, name)
        path = directory / f"{name}.img"
        # A .partial file can never be mistaken for a completed recovery image.
        partial = directory / f"{name}.partial"
        try:
            with partial.open("xb") as output:
                os.chmod(partial, 0o600)
                result = subprocess.run(adb.prefix + ["shell", "-T", "head", "-c", str(size),
                                                      "/dev/block/by-name/" + name],
                                        stdout=output, stderr=subprocess.PIPE, timeout=90)
                output.flush()
                os.fsync(output.fileno())
            if result.returncode or partial.stat().st_size != size:
                raise RuntimeError(f"Lecture incomplète de {name}")
            digest = _digest(partial)
            if digest != before or digest != _remote_digest(adb, name):
                raise RuntimeError(f"Empreintes divergentes pour {name}")
            partial.rename(path)
            os.chmod(path, 0o400)
            manifest["partitions"][name] = {"file": path.name, "bytes": size, "sha256": digest}
        finally:
            partial.unlink(missing_ok=True)
    path = directory / "manifest.json"
    partial = directory / "manifest.partial"
    try:
        with partial.open("x") as output:
            json.dump(manifest, output, indent=2, ensure_ascii=False)
            output.write("\n")
            output.flush()
            os.fsync(output.fileno())
        os.chmod(partial, 0o400)
        partial.rename(path)
    finally:
        partial.unlink(missing_ok=True)
    return path
