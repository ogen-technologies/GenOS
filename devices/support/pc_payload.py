"""Producer payload transformation and read-only consumer equivalence check.

No kernel recompilation, signing authority, firmware or device access here.
The native verifier shares its exact PT_LOAD implementation with the producer.
"""
import hashlib
import os
from pathlib import Path
import stat
import subprocess
from .catalog import ROOT


def regular(path, maximum):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, 'rb') as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= maximum:
            raise ValueError('Bounded regular PC payload input required')
        value = stream.read(maximum + 1)
        after = os.fstat(stream.fileno())
        identity = lambda s: (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
        if len(value) != before.st_size or identity(before) != identity(after):
            raise ValueError('PC payload input changed during read')
    return value


def descriptor(original, payload, contract):
    # Native verification remains authoritative for the canonical contract and
    # every load segment. These identities also bind the immutable manifest.
    return {'format': 'nonloaded-tail-v1',
        'original_sha256': hashlib.sha256(original).hexdigest(),
        'sha256': hashlib.sha256(payload).hexdigest(), 'bytes': len(payload),
        'contract_sha256': hashlib.sha256(contract).hexdigest()}


def verify(directory, expected):
    directory = Path(directory)
    original = regular(directory / 'kernel.elf', 64 * 1024**2)
    payload = regular(directory / 'kernel.boot.elf', 32 * 1024**2)
    contract = regular(directory / 'kernel-payload.json', 16384)
    if expected != descriptor(original, payload, contract):
        raise ValueError('PC payload identities differ from original ELF/provenance')
    executable = ROOT / 'target/debug/gen-pc-bundle'
    if not executable.is_file() or executable.is_symlink():
        raise ValueError('Install trusted gen-pc-bundle verifier; the consumer never builds/signs')
    response = subprocess.run([str(executable), 'compare', str(directory / 'kernel.elf'),
        str(directory / 'kernel.boot.elf'), str(directory / 'kernel-payload.json')],
        capture_output=True, timeout=20, check=False)
    if response.returncode or response.stdout or len(response.stderr) > 65536:
        raise ValueError('PC load equivalence/canonical payload verification rejected')


def create(directory, signer):
    directory = Path(directory)
    folder = directory / 'boot-payload'
    if not folder.exists():
        subprocess.run([str(signer), '--boot-payload', str(directory / 'kernel.elf'), str(folder)],
            check=True, timeout=30)
    info=folder.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid!=os.geteuid():
        raise ValueError('PC payload output is not a direct owned directory')
    for name in ('kernel.boot.elf', 'kernel-payload.json'):
        value = regular(folder / name, 32 * 1024**2 if name.endswith('.elf') else 16384)
        target = directory / name
        try:
            with target.open('xb') as stream:
                os.fchmod(stream.fileno(), 0o600)
                stream.write(value); stream.flush(); os.fsync(stream.fileno())
        except FileExistsError:
            if regular(target, len(value)) != value:
                raise ValueError('Immutable PC payload changed') from None
    original = regular(directory / 'kernel.elf', 64 * 1024**2)
    payload = regular(directory / 'kernel.boot.elf', 32 * 1024**2)
    contract = regular(directory / 'kernel-payload.json', 16384)
    result = descriptor(original, payload, contract)
    verify(directory, result)
    return result
