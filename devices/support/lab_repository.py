"""Small private repository primitives shared by campaigns and image storage.

No USB, subprocesses, arbitrary external paths or executable manifest fields.
References bind bytes; they are not hardware attestations or deployment permits.
"""
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import tempfile

from .discovery.bundle import read
from .lab_safety import digest

JSON_LIMIT = 2 * 1024**2
IMAGE_LIMIT = 128 * 1024**2


def checksum(value):
    if not isinstance(value, str) or re.fullmatch('[a-f0-9]{64}', value) is None:
        raise ValueError('A complete SHA-256 is required')
    return value


def unit_selector(serial):
    if (not isinstance(serial, str) or not 1 <= len(serial) <= 256
            or any(not 33 <= ord(c) <= 126 for c in serial)):
        raise ValueError('An explicit bounded device selector is required')
    return hashlib.sha256(serial.encode('ascii')).hexdigest()


def local(root, value):
    root = Path(root).resolve()
    path = Path(value)
    if not path.is_absolute():
        path = root / path
    if '..' in path.parts or not path.is_relative_to(root):
        raise ValueError('Laboratory input must stay inside the repository')
    # Reject symlink parents as well as leaves, including not-yet-created paths.
    current = root
    for part in path.relative_to(root).parts:
        current /= part
        if current.is_symlink():
            raise ValueError('Symlinked laboratory paths are not accepted')
    return path


def directory(root, value):
    path = local(root, value)
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    return path


def object_at(root, value, maximum=JSON_LIMIT):
    value = json.loads(read(local(root, value), maximum))
    if not isinstance(value, dict):
        raise ValueError('A bounded JSON object is required')
    return value


def encoded(value):
    data = (json.dumps(value, sort_keys=True, indent=2, ensure_ascii=False) + '\n').encode()
    if len(data) > JSON_LIMIT:
        raise ValueError('Laboratory record exceeds its budget')
    return data


def identity(value):
    return hashlib.sha256(encoded(value)).hexdigest()


def reference(root, value, maximum=JSON_LIMIT):
    path = local(root, value)
    before = path.stat()
    checksum = digest(path, maximum)
    after = path.stat()
    signature = lambda st: (st.st_ino, st.st_dev, st.st_size, st.st_mtime_ns, st.st_ctime_ns)
    if signature(before) != signature(after):
        raise ValueError('Laboratory input changed during hashing')
    return {'path': str(path.relative_to(Path(root).resolve())),
            'sha256': checksum, 'bytes': after.st_size}


def verify_reference(root, value, maximum=JSON_LIMIT):
    if (not isinstance(value, dict) or set(value) != {'path', 'sha256', 'bytes'}
            or type(value['bytes']) is not int or not 0 < value['bytes'] <= maximum):
        raise ValueError('Invalid bounded laboratory reference')
    checksum(value['sha256'])
    if reference(root, value['path'], maximum) != value:
        raise ValueError('Laboratory input changed or is unavailable')
    return local(root, value['path'])


def sync_directory(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def save(root, path, value, *, replace=False):
    return save_bytes(root,path,encoded(value),JSON_LIMIT,replace=replace)


def save_bytes(root,path,data,maximum=JSON_LIMIT,*,replace=False):
    """Preserve signed bytes exactly; JSON pretty-printing changes their pin."""
    if not isinstance(data,bytes) or not 0<len(data)<=maximum<=IMAGE_LIMIT:
        raise ValueError('Invalid bounded immutable byte record')
    path = local(root, path)
    directory(root, path.parent)
    descriptor, staged = tempfile.mkstemp(prefix='.record-', dir=path.parent)
    try:
        with os.fdopen(descriptor, 'wb') as output:
            output.write(data)
            output.flush()
            os.fsync(output.fileno())
        if replace:
            os.replace(staged, path)
        else:
            os.link(staged, path)  # Fail rather than replace an immutable receipt.
        sync_directory(path.parent)
    finally:
        Path(staged).unlink(missing_ok=True)
    return path


@contextmanager
def locked(root, path):
    path = local(root, path)
    directory(root, path.parent)
    fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError('Laboratory lock must be a regular file')
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise RuntimeError('This laboratory operation is already running') from error
        yield
    finally:
        os.close(fd)


def bounded_entries(root, folder, pattern, limit):
    folder = local(root, folder)
    if not folder.exists():
        return []
    entries = []
    for path in folder.glob(pattern):
        entries.append(local(root, path))
        if len(entries) > limit:
            raise ValueError('Laboratory history exceeds its explicit review budget')
    return sorted(entries)
