"""An installed OS using a volume must never grant the native OS write access."""
from pathlib import Path
import tempfile
import subprocess
import unittest

from device_support import lab
from device_support.discovery import storage_usage, transports
from test_discovery import metadata_fixture, survey


MOUNTS = (
    '64 14 259:1 / /cache rw,nosuid shared:21 - ext4 /dev/block/by-name/cache rw,discard\n'
    '63 14 252:0 / /data rw,nosuid shared:29 - ext4 /dev/block/dm-0 rw\n'
    '90 63 252:0 /data /data/user/0 rw - ext4 /dev/block/dm-0 rw\n'
    '23 14 179:31 / /vendor ro,relatime - ext4 /dev/block/by-name/vendor ro\n')
FSTAB = (
    '/vendor/etc/fstab.board\n# configuration\n'
    '/dev/block/by-name/cache /cache ext4 noatime wait,check,formattable\n'
    '/dev/block/by-name/userdata /data ext4 noatime wait,formattable,resize,forcefdeorfbe=/dev/block/by-name/metadata\n'
    '/dev/block/by-name/boot /boot emmc defaults defaults\n')


class StorageUsage(unittest.TestCase):
    def describe(self, mounts=MOUNTS, fstab=FSTAB, *, same_boot=True):
        metadata = {key: {'value': value} for key, value in
                    (('mounted_filesystems', mounts), ('filesystem_config', fstab))}
        fields = {key: {'status': 'ok'} for key in metadata}
        return storage_usage.describe(metadata, fields, same_boot=same_boot)

    def test_active_and_formattable_cache_never_becomes_a_spare_volume(self):
        result = self.describe()
        self.assertTrue(result['capture_complete'])
        mounts = {item['mountpoint']: item for item in result['mounted_block_filesystems']}
        self.assertFalse(mounts['/cache']['read_only'])
        self.assertTrue(mounts['/vendor']['read_only'])
        self.assertEqual(mounts['/data']['source'], '/dev/block/dm-0')
        self.assertNotIn('/data/user/0', mounts)
        configured = {item['mountpoint']: item for item in result['configured_filesystems']}
        self.assertTrue(configured['/cache']['may_format'])
        self.assertTrue(configured['/data']['may_resize'])
        self.assertTrue(configured['/data']['encryption_declared'])
        self.assertNotIn('/boot', configured)
        self.assertFalse(result['ownership_established'])
        self.assertFalse(result['write_authorized'])
        alternate = self.describe(MOUNTS.replace('/dev/block/dm-0', '/dev/mapper/data'))
        self.assertEqual(alternate['mounted_block_filesystems'][1]['source'], '/dev/mapper/data')

    def test_incomplete_or_changed_boot_cannot_claim_a_complete_capture(self):
        self.assertFalse(self.describe(same_boot=False)['capture_complete'])
        for state in ('not-collected', 'partial', 'unavailable'):
            result = storage_usage.describe({'mounted_filesystems': {'value': MOUNTS}},
                {'mounted_filesystems': {'status': state}}, same_boot=True)
            self.assertFalse(result['capture_complete'])
            self.assertIn('filesystem_config', result['gaps'])
            self.assertFalse(result['write_authorized'])

    def test_dynamic_removable_mounts_do_not_invent_a_fixed_native_volume(self):
        fstab = FSTAB + '/devices/platform/external* auto auto defaults voldmanaged=sdcard1:auto,encryptable=userdata\n'
        result = self.describe(fstab=fstab)
        self.assertTrue(result['capture_complete'])
        removable = result['configured_filesystems'][-1]
        self.assertTrue(removable['dynamic_mount'])
        self.assertEqual(removable['mountpoint'], 'auto')
        self.assertFalse(result['write_authorized'])

    def test_escaped_paths_parse_once_and_bad_or_excess_records_remain_gaps(self):
        result = self.describe(MOUNTS.replace('/cache rw,', r'/cache\040test rw,'))
        self.assertEqual(result['mounted_block_filesystems'][0]['mountpoint'], '/cache test')
        self.assertEqual(storage_usage.unescape(r'/dev/\134040'), r'/dev/\040')
        for invalid in (MOUNTS + 'broken\n', MOUNTS.replace('/cache rw,', r'/cache\999 rw,'),
                        'x\n' * 1025, 'x' * 65537):
            result = self.describe(invalid)
            self.assertFalse(result['capture_complete'])
            self.assertFalse(result['write_authorized'])

    def test_offline_replay_exposes_conflicts_without_copying_raw_configuration(self):
        data = metadata_fixture()
        for key, value in (('mounted_filesystems', MOUNTS), ('filesystem_config', FSTAB)):
            data = data.replace(f'OGEN_SURVEY_1 {key} 0 \n'.encode(),
                                f'OGEN_SURVEY_1 {key} 0 {value.encode().hex()}\n'.encode())
        with tempfile.TemporaryDirectory() as folder:
            report = lab.assemble(survey(Path(folder), metadata=data))
        usage = report['observations']['storage_usage']
        self.assertTrue(usage['capture_complete'])
        page = lab.html(report)
        self.assertIn('Utilisation des volumes', page)
        self.assertIn('/cache', page)
        self.assertNotIn('forcefdeorfbe=', page)
        self.assertFalse(report['installation_ready'])

    def test_multiple_large_config_files_stay_bounded_and_report_incomplete(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            command = transports.filesystem_config_command((str(root / 'fstab.*'),))
            empty = subprocess.run(['sh', '-c', command], capture_output=True, check=False, timeout=5)
            self.assertNotEqual(empty.returncode, 0)
            for index in range(8):
                (root / f'fstab.{index}').write_text('x' * 8000)
            result = subprocess.run(['sh', '-c', command], capture_output=True, check=False, timeout=5)
            self.assertNotEqual(result.returncode, 0)
            self.assertLess(len(result.stdout), 65536)
            self.assertEqual(result.stderr, b'')
            for path in root.iterdir():
                path.write_text(FSTAB)
            complete = subprocess.run(['sh', '-c', command], capture_output=True, check=False, timeout=5)
            self.assertEqual(complete.returncode, 0)
            (root / 'fstab.9').write_text(FSTAB)
            excess = subprocess.run(['sh', '-c', command], capture_output=True, check=False, timeout=5)
            self.assertNotEqual(excess.returncode, 0)
            self.assertLess(len(excess.stdout), 65536)


if __name__ == '__main__':
    unittest.main()
