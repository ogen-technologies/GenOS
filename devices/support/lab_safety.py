"""Read-only readiness and mandatory admission for new physical operations.

No generic evidence import or force flag. A board evaluator must be registered
in trusted code and replay its own measurements/journals. Current research
adapters have not qualified the full safety contract and fail closed.
"""
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import stat
import time

from .catalog import ROOT, identifier
from .lab_adapters import ADAPTERS
from .safety import Binding, Qualification, STAGES, assess


class AdmissionError(ValueError):
    pass


@dataclass(frozen=True)
class Request:
    device: str
    unit_sha256: str
    image: Path
    rollback: Path | None


def digest(path, maximum):
    """Bounded regular-file read; never devices, FIFOs or symlink leaves."""
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    with os.fdopen(fd, 'rb') as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= maximum:
            raise ValueError('Invalid bounded qualification artifact')
        value = hashlib.sha256()
        remaining = before.st_size
        while remaining:
            block = stream.read(min(65536, remaining))
            if not block:
                raise ValueError('Qualification artifact was truncated')
            value.update(block); remaining -= len(block)
        after = os.fstat(stream.fileno())
        if (before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (after.st_size, after.st_mtime_ns, after.st_ctime_ns):
            raise ValueError('Qualification artifact changed during verification')
        return value.hexdigest()


def report(device, serial=None, image=None, rollback=None, *, root=None, now=None):
    identifier(device)
    root = Path(root) if root is not None else ROOT
    now = int(time.time()) if now is None else now
    if serial is not None and (not isinstance(serial, str) or not 1 <= len(serial) <= 256
            or any(ord(c) < 33 or ord(c) > 126 for c in serial)):
        raise ValueError('Explicit bounded unit selector required')
    unit = hashlib.sha256(serial.encode('ascii')).hexdigest() if serial else None
    adapter = ADAPTERS.get(device)
    evaluator = adapter.safety_evaluator if adapter else None
    reasons = []
    if evaluator is None: reasons.append('qualification-adapter-unavailable')
    if not unit: reasons.append('selected-unit-required')
    if image is None: reasons.append('candidate-image-required')
    if reasons:
        return dict(assess(None, (), now=now, verify_artifact=lambda _e: False,
                           blockers=tuple(reasons)), device=device)
    request = Request(device, unit, Path(image), Path(rollback) if rollback is not None else None)
    # Capture the exact inputs before evaluation, then detect concurrent edits.
    before = (digest(request.image, 128*1024**2),
              digest(request.rollback, 128*1024**2) if request.rollback is not None else None)
    result = evaluator(request, root)
    if (not isinstance(result, Qualification) or not isinstance(result.binding, Binding)
            or not result.binding.valid() or result.binding.device != device
            or result.binding.unit_sha256 != unit
            or (result.binding.image_sha256, result.binding.rollback_sha256) != before):
        raise ValueError('Board safety evaluator returned a foreign or invalid qualification')
    if before != (digest(request.image, 128*1024**2),
                  digest(request.rollback, 128*1024**2) if request.rollback is not None else None):
        raise ValueError('Candidate or rollback changed during qualification')
    directory = (root / 'state/devices' / device / 'qualification' / unit).resolve()

    def verify(evidence):
        path = Path(evidence.artifact)
        if not path.is_absolute(): path = root / path
        try:
            # No traversal through another unit, a symlink or a public cache.
            return (path.is_relative_to(directory) and path.resolve() == path
                    and digest(path, 1024**2) == evidence.artifact_sha256)
        except (ValueError, OSError):
            return False

    return dict(assess(result.binding, result.evidence, now=now, verify_artifact=verify,
                       blockers=result.blockers, advisories=result.advisories), device=device)


def require(device, serial, stage, image, *, rollback=None, root=None):
    if stage not in STAGES:
        raise ValueError('Unknown safety admission stage')
    try:
        result = report(device, serial, image, rollback, root=root)
    except (OSError, ValueError) as error:
        raise AdmissionError('Device safety admission blocked (' + stage
                             + '): local qualification could not be verified: ' + str(error)) from error
    decision = next(s for s in result['stages'] if s['id'] == stage)
    if not decision['admitted']:
        raise AdmissionError('Device safety admission blocked (' + stage + '): '
                             + ', '.join(decision['blockers'])
                             + '. No new trial, reboot or installation authorized; existing restoration remains available.')
    return result


def arguments(parser):
    parser.add_argument('--device', required=True)
    parser.add_argument('--serial')
    parser.add_argument('--image', type=Path)
    parser.add_argument('--rollback', type=Path)


def run(args):
    result = report(args.device, args.serial, args.image, args.rollback)
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return result['installation_ready']
