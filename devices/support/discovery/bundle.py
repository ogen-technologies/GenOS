"""Private, bounded evidence bundles with content hashes and offline replay.

Blob hard links reuse unchanged captures without duplicating device evidence.
Readers only accept local digest-named regular files; no archive extraction.
"""
from datetime import datetime, timezone
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import stat

from ..catalog import ROOT

MAX_BLOB = 2 * 1024**2
MAX_TOTAL = 8 * 1024**2


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def read(path, maximum):
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, "rb") as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            raise ValueError("Evidence must be a regular local file")
        data = stream.read(maximum + 1)
    if len(data) > maximum:
        raise ValueError("Evidence exceeds its limit")
    return data


def create(adapter, records, directory=None, *, cache=None):
    if adapter not in ("adb-usb", "fastboot-usb", "usb-descriptors", "linux-local") or not 1 <= len(records) <= 16:
        raise ValueError("Invalid discovery adapter/record count")
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")
    directory = Path(directory) if directory is not None else ROOT / "state" / "discovery" / stamp
    cache = Path(cache) if cache is not None else ROOT / "state" / "discovery-blobs"
    cache.mkdir(parents=True, mode=0o700, exist_ok=True)
    directory.mkdir(parents=True, mode=0o700, exist_ok=False)
    blobs = directory / "blobs"
    blobs.mkdir(mode=0o700)
    report = {"schema": 1, "kind": "ogen-hardware-survey", "adapter": adapter,
              "collected_at_utc": datetime.now(timezone.utc).isoformat(),
              "private": True, "device_mutations": False, "hardware_authenticated": False,
              "records": {}}
    total = 0
    for key, record in records.items():
        if not re.fullmatch(r"[a-z][a-z0-9_-]{0,63}", key):
            raise ValueError("Invalid discovery record identifier")
        data = record["data"]
        if not isinstance(data, bytes):
            raise ValueError("Discovery payload must be bytes")
        total += len(data)
        if len(data) > MAX_BLOB or total > MAX_TOTAL:
            raise ValueError("Unbounded discovery input")
        checksum = sha256(data)
        cached = cache / checksum
        try:
            with cached.open("xb") as output:
                os.chmod(cached, 0o600)
                output.write(data)
            cached.chmod(0o400)
        except FileExistsError:
            if read(cached, MAX_BLOB) != data:
                raise ValueError("Corrupted discovery blob cache")
        destination = blobs / checksum
        if not destination.exists():
            try:
                os.link(cached, destination)
            except OSError as error:
                if error.errno != errno.EXDEV:
                    raise
                with destination.open("xb") as output:
                    output.write(data)
                destination.chmod(0o400)
        report["records"][key] = {"sha256": checksum, "bytes": len(data),
                                  "status": record["status"], "source": record["source"]}
    manifest = directory / "manifest.json"
    with manifest.open("x") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    manifest.chmod(0o400)
    return directory


def load(directory):
    directory = Path(directory).resolve(strict=True)
    manifest = json.loads(read(directory / "manifest.json", 65536))
    if (manifest.get("schema") != 1 or manifest.get("kind") != "ogen-hardware-survey"
            or manifest.get("adapter") not in ("adb-usb", "fastboot-usb", "usb-descriptors", "linux-local")
            or manifest.get("device_mutations") is not False or manifest.get("private") is not True
            or not isinstance(manifest.get("records"), dict) or not 1 <= len(manifest["records"]) <= 16
            or (directory / "blobs").is_symlink()):
        raise ValueError("Invalid discovery manifest")
    records, total = {}, 0
    for name, record in manifest["records"].items():
        if (not re.fullmatch(r"[a-z][a-z0-9_-]{0,63}", name)
                or not re.fullmatch(r"[a-f0-9]{64}", record.get("sha256", ""))
                or type(record.get("bytes")) is not int or not 0 <= record["bytes"] <= MAX_BLOB
                or record.get("status") not in ("ok", "unavailable", "denied", "timeout", "oversized", "failed")
                or record.get("source") not in ("installed-os", "bootloader", "usb-descriptor")):
            raise ValueError("Invalid discovery record")
        total += record["bytes"]
        if total > MAX_TOTAL:
            raise ValueError("Discovery bundle exceeds its total limit")
        value = read(directory / "blobs" / record["sha256"], record["bytes"])
        if len(value) != record["bytes"] or sha256(value) != record["sha256"]:
            raise ValueError("Discovery blob checksum mismatch")
        records[name] = value
    return manifest, records
