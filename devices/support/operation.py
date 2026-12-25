"""One mutating USB workflow per physical serial, across ADB/Fastboot and BSPs.

The advisory lock file is private, contains no serial and is never unlinked:
unlinking a live flock file would allow a second owner through a new inode.
Kernel file locks disappear even when an interrupted process cannot clean up.
"""
from contextlib import contextmanager
import fcntl
from functools import wraps
import hashlib
import inspect
import json
import os
from pathlib import Path
import stat


@contextmanager
def usb_lease(serial, root, *, purpose='diagnostic'):
    if (not isinstance(serial, str) or not 1 <= len(serial) <= 256
            or any(ord(char) < 33 or ord(char) > 126 for char in serial)):
        raise ValueError("A bounded explicit USB serial is required")
    if purpose not in ('diagnostic','installation'):raise ValueError('Unknown USB workflow purpose')
    directory = Path(root) / "state" / "usb-operations"
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    if directory.is_symlink() or directory.resolve() != Path(root).resolve() / "state" / "usb-operations":
        raise ValueError("USB operation lock outside the private state directory")
    info = directory.stat()
    if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) & 0o077:
        raise ValueError("USB operation directory must be private and owned by the caller")
    name = hashlib.sha256(serial.encode("ascii")).hexdigest() + ".lock"
    descriptor = os.open(directory / name, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) & 0o077:
            raise ValueError("Invalid private USB operation lock")
        try:
            fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise RuntimeError("Another USB operation already owns this device; wait for its restoration to finish") from error
        # Once native ownership conversion starts, ordinary diagnostic rollback
        # must never boot a legacy OS over the OGEN volume. Only the separately
        # registered installer may resume this selected unit.
        ownership=Path(root)/'state/device-installations'/(hashlib.sha256(serial.encode('ascii')).hexdigest()+'.json')
        if purpose!='installation' and ownership.exists():
            from .discovery.bundle import read
            record=json.loads(read(ownership,16384))
            if record.get('exclusive_native_volume')is not False:
                raise RuntimeError('This unit belongs to an OGEN installation; use its typed installation resume, not a diagnostic restore')
        yield
    finally:
        os.close(descriptor)


def exclusive_usb(*, root, purpose='diagnostic'):
    """Decorate a host workflow whose signature requires an explicit serial."""
    def decorate(function):
        signature = inspect.signature(function)

        @wraps(function)
        def selected(*args, **kwargs):
            arguments = signature.bind(*args, **kwargs).arguments
            with usb_lease(arguments["serial"], root(), purpose=purpose):
                return function(*args, **kwargs)

        return selected
    return decorate
