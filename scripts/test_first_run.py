"""Persistent QEMU storage belongs to deployment, never diagnostic commands."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from device_support import qemu

class FirstRunDiskTests(unittest.TestCase):
    def test_create_reuse_and_refuse_existing_invalid_image(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(qemu, 'ROOT', Path(directory)), patch.dict(os.environ, {}, clear=True):
            disk=qemu.system_disk()
            self.assertEqual(disk.stat().st_size, 64*1024*1024)
            self.assertEqual(disk.stat().st_mode & 0o777, 0o600)
            with disk.open('r+b') as image: image.write(b'preserved')
            os.environ.pop('GEN_OS_DISK')
            self.assertEqual(qemu.system_disk(),disk)
            with disk.open('rb') as image:self.assertEqual(image.read(9),b'preserved')
            os.environ.pop('GEN_OS_DISK')
            disk.write_bytes(b'not an empty volume')
            with self.assertRaises(ValueError):qemu.system_disk()
            self.assertEqual(disk.read_bytes(),b'not an empty volume')
    def test_temporary_never_creates_or_attaches_persistent_storage(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(qemu, 'ROOT', Path(directory)), patch.dict(os.environ, {'GEN_OS_TEMPORARY':'1','GEN_OS_DISK':'/does/not/exist'}, clear=True):
            self.assertIsNone(qemu.system_disk())
            self.assertNotIn('GEN_OS_DISK',os.environ)
            self.assertEqual(list(Path(directory).iterdir()),[])
    def test_new_crypto_generation_preserves_the_previous_disk(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(qemu, 'ROOT', Path(directory)), patch.dict(os.environ, {}, clear=True):
            old = Path(directory) / 'state/devices/qemu-virt/system.img'
            old.parent.mkdir(parents=True)
            old.write_bytes(b'previous encrypted generation')
            active = qemu.system_disk()
            self.assertEqual(active, old.parent / 'suite-0309/system.img')
            self.assertEqual(old.read_bytes(), b'previous encrypted generation')
if __name__=='__main__':unittest.main()
