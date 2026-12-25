"""PC surveys are technical evidence, never an installer or device identity."""
import argparse
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab
from device_support.catalog import load
from device_support.discovery import analysis, bundle, linux, pc, planning
from device_support.discovery.coverage import describe
from device_support.discovery.cli import register, run


def write(root, name, value):
    path = root/name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(value if isinstance(value, bytes) else value.encode())


def fixture(root, device='0x1234'):
    write(root, 'proc/sys/kernel/random/boot_id', 'fixture-boot\n')
    write(root, 'proc/cpuinfo', 'processor: 0\nvendor_id: GenuineIntel\n'
          'cpu family: 6\nmodel: 85\nflags: sse sse2 aes avx\nSerial: PRIVATE-CPU\n\n'
          'processor: 1\nvendor_id: GenuineIntel\ncpu family: 6\nmodel: 85\n'
          'flags: sse sse2 aes\n')
    write(root, 'proc/meminfo', 'MemTotal: 16777216 kB\nMemFree: 1 kB\n')
    write(root, 'sys/devices/system/cpu/present', '0-1\n')
    write(root, 'sys/devices/system/cpu/online', '0-1\n')
    pci = 'sys/bus/pci/devices/0000:01:00.0/'
    for key, value in {'vendor':'0x8086', 'device':device, 'class':'0x010802', 'revision':'0x01',
                       'subsystem_vendor':'0x8086', 'subsystem_device':'0x4321'}.items():
        write(root, pci+key, value+'\n')
    (root/'sys/bus/pci/drivers/nvme').mkdir(parents=True)
    (root/pci/'driver').symlink_to(root/'sys/bus/pci/drivers/nvme', target_is_directory=True)
    (root/'sys/kernel/iommu_groups/3').mkdir(parents=True)
    (root/pci/'iommu_group').symlink_to(root/'sys/kernel/iommu_groups/3', target_is_directory=True)
    write(root, pci+'resource', '0000000080000000 0000000080003fff 0000000000040200\n'
          '0000000000000000 0000000000000000 0000000000000000\n')
    write(root, pci+'irq', '42\n')
    guid = '-8be4df61-93ca-11d2-aa0d-00e098032b8c'
    write(root, 'sys/firmware/efi/efivars/SecureBoot'+guid, b'\x07\0\0\0\1')
    write(root, 'sys/firmware/efi/efivars/SetupMode'+guid, b'\x07\0\0\0\0')
    write(root, 'sys/class/block/nvme0n1/size', '2097152\n')
    write(root, 'sys/class/block/nvme0n1/queue/logical_block_size', '4096\n')
    write(root, 'sys/class/block/nvme0n1/ro', '0\n')
    write(root, 'sys/class/block/nvme0n1/removable', '0\n')
    write(root, 'sys/class/block/nvme0n1/device/serial', 'PRIVATE-DISK')
    write(root, 'sys/class/net/eth0/address', 'PRIVATE-MAC')
    write(root, 'sys/firmware/dmi/tables/DMI', b'\x01\x04\x01\x00PRIVATE-SMBIOS\0\0\x7f\x04\xff\xff\0\0')
    write(root, 'etc/shadow', 'PRIVATE-SHADOW')
    return linux.capture(root=root, machine='x86_64')


def analyze_records(records):
    values = {name:item['data'] for name, item in records.items()}
    return linux.analyze(values, records)


class PcDiscovery(unittest.TestCase):
    def test_connector_ownership_and_vmd_storage_follow_sysfs_parents(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture(root)
            pci = root/'sys/bus/pci/devices'
            drm = root/'sys/class/drm'
            drm.mkdir(parents=True)
            for card, address, output in [('card5', '0000:03:00.0', 'DP-2'),
                                          ('card2', '0000:00:02.0', 'eDP-1')]:
                gpu = root/'sys/devices/pci0000:00'/address
                connector = gpu/'drm'/card/(card+'-'+output)
                write(gpu, 'class', '0x030000')
                write(connector, 'status', 'connected\n')
                write(connector, 'modes', '1920x1080\n1920x1080\n')
                (pci/address).symlink_to(gpu)
                (drm/connector.name).symlink_to(connector)
            vmd = root/'sys/devices/pci0000:00/0000:00:0e.0'
            drive = vmd/'pci10000:e0/10000:e1:00.0'
            block = drive/'nvme/nvme2/nvme2n1'
            write(block, 'size', '4096\n')
            write(drive, 'class', '0x010802')
            driver = root/'sys/bus/pci/drivers/vmd'
            driver.mkdir()
            (vmd/'driver').symlink_to(driver)
            (pci/vmd.name).symlink_to(vmd)
            (pci/drive.name).symlink_to(drive)
            (root/'sys/class/block/nvme2n1').symlink_to(block)
            records = linux.capture(root=root, machine='x86_64')
            desc = analyze_records(records)[0]['pc']
            self.assertEqual([(o['connector'],o['controller_pci']) for o in desc['display_outputs']],
                             [('eDP-1','0000:00:02.0'),('DP-2','0000:03:00.0')])
            self.assertEqual(desc['display_outputs'][0]['modes'], ['1920x1080'])
            self.assertEqual(next(d for d in desc['storage'] if d['node']=='nvme2n1')['controller_pci'], drive.name)
            self.assertEqual(next(d for d in desc['pci'] if d['address']==drive.name)['parent_pci'], vmd.name)
            work = {w['id']:w for w in desc['port_plan']['work']}
            self.assertEqual(work['intel-vmd-nvme']['controller_paths'], [[vmd.name,drive.name]])
            self.assertEqual(len(work['multi-gpu-scanout']['outputs']), 2)
            nodes = json.loads(records['pci']['data'])
            next(d for d in nodes if d['address']==vmd.name)['parent_pci'] = drive.name
            records['pci']['data'] = json.dumps(nodes).encode()
            with self.assertRaisesRegex(ValueError, 'ancestry'):
                analyze_records(records)

    def test_cpu_feature_intersection_firmware_pci_and_storage_are_normalized(self):
        with tempfile.TemporaryDirectory() as tmp:
            facts, issues = analyze_records(fixture(Path(tmp)))
        description = facts['pc']
        self.assertEqual(description['cpu']['feature_intersection'], ['aes', 'sse', 'sse2'])
        self.assertEqual(description['cpu']['logical_processors'], 2)
        self.assertEqual(description['cpu']['online_processors'], 2)
        self.assertEqual(description['memory']['claimed_bytes'], 16*1024**3)
        self.assertIs(description['firmware']['secure_boot'], True)
        self.assertIs(description['firmware']['setup_mode'], False)
        self.assertEqual(description['pci'][0]['role'], 'nvme-storage')
        self.assertEqual(description['pci'][0]['iommu_group'], 3)
        self.assertEqual(description['pci'][0]['linux_irq'], 42)
        self.assertEqual(description['pci'][0]['resources']['regions'][0]['declared_bytes'], 16384)
        self.assertFalse(description['pci'][0]['resources']['regions'][0]['ownership_verified'])
        self.assertEqual(description['dma']['groups_observed'], 1)
        self.assertFalse(description['dma']['isolation_verified'])
        self.assertEqual(description['storage'][0]['bytes'], 1024**3)
        self.assertEqual(description['storage'][0]['logical_sector_bytes'], 4096)
        self.assertFalse(description['storage'][0]['owned_by_ogen'])
        self.assertNotIn('PRIVATE', json.dumps(facts))
        self.assertNotIn('PRIVATE-DISK', json.dumps(description))

    def test_extended_linux_pci_domains_are_observed_without_claiming_native_segment(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);fixture(root)
            old=root/'sys/bus/pci/devices/0000:01:00.0'
            old.rename(old.with_name('10000:01:00.0'))
            facts,_=analyze_records(linux.capture(root=root,machine='x86_64'))
        device=facts['pc']['pci'][0]
        self.assertEqual(device['address'],'10000:01:00.0')
        self.assertEqual(device['linux_domain'],65536)
        self.assertFalse(device['native_segment_verified'])
        self.assertFalse(device['native_implemented'])

    def test_acpi_directory_enumeration_is_not_a_successful_table_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            records=fixture(Path(tmp))
        records['acpi']['data']=json.dumps({'APIC':{'status':'denied','data':''}}).encode()
        metadata=json.loads(records['linux_metadata']['data'])
        metadata['enumeration']['sys/firmware/acpi/tables']='ok'
        records['linux_metadata']['data']=json.dumps(metadata).encode()
        facts,_=analyze_records(records)
        self.assertEqual(facts['capture_fields']['acpi']['status'],'denied')
        self.assertEqual(facts['capture_fields']['acpi']['enumeration_status'],'ok')
        self.assertEqual(facts['capture_fields']['acpi']['tables_read'],0)

    def test_description_changes_with_pci_hardware_not_timestamp_or_boot_id(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = fixture(root)
            facts, _ = analyze_records(first)
            digest = facts['pc']['description_sha256']
            metadata = json.loads(first['linux_metadata']['data'])
            metadata['observed_at'] = '2030-01-01T00:00:00Z'
            metadata['boot_id_before']['data'] = b'another-boot'.hex()
            first['boot_id_after']['data'] = b'another-boot'
            first['linux_metadata']['data'] = json.dumps(metadata).encode()
            self.assertEqual(analyze_records(first)[0]['pc']['description_sha256'], digest)
            write(root, 'sys/bus/pci/devices/0000:01:00.0/device', '0x9999')
            second = linux.capture(root=root, machine='x86_64')
            self.assertNotEqual(analyze_records(second)[0]['pc']['description_sha256'], digest)

    def test_lab_fingerprint_distinguishes_pc_without_a_device_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            records = fixture(root/'linux')
            one = bundle.create('linux-local', records, root/'one', cache=root/'cache')
            first = lab.assemble(one)
            write(root/'linux', 'sys/bus/pci/devices/0000:01:00.0/device', '0x9999')
            second = bundle.create('linux-local', linux.capture(root=root/'linux', machine='x86_64'),
                                   root/'two', cache=root/'cache')
            self.assertNotEqual(first['hardware_description_sha256'], lab.assemble(second)['hardware_description_sha256'])

    def test_port_plan_names_x86_work_and_never_exposes_installation(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            survey = bundle.create('linux-local', fixture(root/'linux'), root/'capture', cache=root/'cache')
            work = planning.plan(survey)
            pc_work = work['platform_work']
            self.assertFalse(pc_work['native_kernel_available'])
            self.assertFalse(pc_work['installation_ready'])
            self.assertFalse(pc_work['automatic_flash_available'])
            entry = next(item for item in pc_work['work'] if item['id'] == 'firmware-entry')
            self.assertIn('x86_64 paging', ' '.join(entry['requires']))
            target = planning.scaffold(survey, 'pc-fixture', root=root)
            profile = load('pc-fixture', root=root)
            self.assertEqual(profile.architecture, 'x86_64')
            self.assertEqual(profile.status, 'research')
            self.assertIsNone(profile.kernel)
            self.assertEqual(profile.deployment.adapter, 'unavailable')
            with self.assertRaises(ValueError):
                profile.require_buildable()
            self.assertTrue((target/'porting.json').is_file())

    def test_public_report_and_html_are_offline_and_keep_the_full_domain_catalogue(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            records = fixture(root/'linux')
            survey = bundle.create('linux-local', records, root/'capture', cache=root/'cache')
            with patch('subprocess.run') as run_command, patch('subprocess.Popen') as process:
                output = pc.collect_report(root/'report', survey=survey)
                run_command.assert_not_called()
                process.assert_not_called()
            report = json.loads((output/'report.json').read_text())
            self.assertEqual(len(report['coverage']), 13)
            self.assertFalse(report['device_mutations'])
            self.assertFalse(report['installation_ready'])
            self.assertIn('Plateforme PC', (output/'index.html').read_text())
            self.assertTrue((output/'port-plan.json').is_file())
            self.assertNotIn('PRIVATE', (output/'report.json').read_text())
            security = next(item for item in report['coverage'] if item['id'] == 'security')
            self.assertIn('iommu_groups', security['collected_probes'])
            boot = next(item for item in report['coverage'] if item['id'] == 'boot')
            self.assertNotIn('fdt', boot['missing_probes'])
            self.assertTrue(all(not domain['hardware_passed'] for domain in describe(report['observations'])))
            with self.assertRaises(FileExistsError):
                pc.collect_report(root/'report', survey=survey)

    def test_cli_replay_never_calls_a_transport_and_uses_the_shared_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            survey = bundle.create('linux-local', fixture(root/'linux'), root/'capture', cache=root/'cache')
            parser = argparse.ArgumentParser()
            register(parser.add_subparsers(dest='action', required=True))
            args = parser.parse_args(['discover-pc', '--output', str(root/'report'), '--bundle', str(survey)])
            with patch('device_support.discovery.transports.capture') as transport:
                self.assertEqual(run(args), 0)
                transport.assert_not_called()
            self.assertTrue((root/'report/report.json').is_file())

    def test_uefi_unknown_is_distinct_from_disabled_and_bad_boolean_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            records = fixture(Path(tmp))
        values = json.loads(records['uefi']['data'])
        values['variables']['SecureBoot'] = {'status':'denied', 'data':''}
        records['uefi']['data'] = json.dumps(values).encode()
        firmware = analyze_records(records)[0]['pc']['firmware']
        self.assertEqual(firmware['secure_boot'], 'unknown')
        self.assertEqual(firmware['secure_boot_source_status'], 'denied')
        values['variables']['SecureBoot'] = {'status':'ok', 'data':b'\7\0\0\0\2'.hex()}
        records['uefi']['data'] = json.dumps(values).encode()
        with self.assertRaisesRegex(ValueError, 'boolean'):
            analyze_records(records)

    def test_secure_boot_and_cpu_contradictions_are_explicit(self):
        with tempfile.TemporaryDirectory() as tmp:
            records = fixture(Path(tmp))
        values = json.loads(records['uefi']['data'])
        values['variables']['SetupMode']['data'] = b'\7\0\0\0\1'.hex()
        records['uefi']['data'] = json.dumps(values).encode()
        metadata = json.loads(records['linux_metadata']['data'])
        metadata['pc_fields']['cpu_online']['data'] = b'0-3'.hex()
        records['linux_metadata']['data'] = json.dumps(metadata).encode()
        issues = {item['code'] for item in analyze_records(records)[1]}
        self.assertTrue({'pc_secure_boot_contradiction', 'pc_cpu_topology_contradiction'} <= issues)

    def test_cpu_ranges_and_topology_are_bounded_without_expanding_huge_ranges(self):
        self.assertEqual(pc.cpu_list('0-3,5,7-9'), 8)
        for value in ('0-99999999', '3-1', '0-3,3-4', '0,0', 'private', '0-4096'):
            with self.subTest(value=value), self.assertRaises(ValueError):
                pc.cpu_list(value)

    def test_invalid_pci_addresses_ids_driver_names_and_iommu_groups_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            original = fixture(Path(tmp))
        for change in ({'address':'../../etc/shadow'}, {'driver':'unsafe\ntext'},
                       {'iommu_group':-1}, {'iommu_group':True}):
            records = copy.deepcopy(original)
            devices = json.loads(records['pci']['data'])
            devices[0].update(change)
            records['pci']['data'] = json.dumps(devices).encode()
            with self.subTest(change=change), self.assertRaises(ValueError):
                analyze_records(records)
        records = copy.deepcopy(original)
        devices = json.loads(records['pci']['data'])
        devices[0]['fields']['device']['data'] = b'0x12345678'.hex()
        records['pci']['data'] = json.dumps(devices).encode()
        with self.assertRaisesRegex(ValueError, 'field width'):
            analyze_records(records)

    def test_capture_budget_aborts_before_another_read_and_never_executes_a_helper(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch('subprocess.run') as command, patch.object(linux, 'MAX_READS', 1):
                with self.assertRaisesRegex(ValueError, 'read budget'):
                    linux.capture(root=root, machine='x86_64')
                command.assert_not_called()
            budget = linux.CaptureBudget()
            with patch.object(linux.time, 'monotonic', return_value=budget.started + 31), \
                    patch.object(linux, 'read_field') as read:
                with self.assertRaisesRegex(ValueError, 'time budget'):
                    budget.read(root, 'proc/cpuinfo')
                read.assert_not_called()

    def test_pci_resource_bounds_are_declarations_and_malformed_ranges_are_rejected(self):
        self.assertEqual(pc.pci_resources(None)['status'], 'not-collected')
        for value in ('ffff fffe 200', '0000 ffffffffffffffff 200',
                      'garbage 1234 200', '0 1 2 3', ('0 1 200\n' * 33)):
            with self.subTest(value=value), self.assertRaises(ValueError):
                pc.pci_resources({'status':'ok', 'data':value.encode().hex()})

    def test_backward_linux_bundle_without_pc_extension_remains_readable(self):
        with tempfile.TemporaryDirectory() as tmp:
            records = fixture(Path(tmp))
        metadata = json.loads(records['linux_metadata']['data'])
        del metadata['pc_fields']
        records['linux_metadata']['data'] = json.dumps(metadata).encode()
        devices = json.loads(records['pci']['data'])
        del devices[0]['iommu_group']
        records['pci']['data'] = json.dumps(devices).encode()
        facts, _ = analyze_records(records)
        self.assertEqual(facts['pc']['dma']['source_status'], 'not-collected')
        self.assertFalse(facts['pc']['installation_ready'])

    def test_integrity_failure_does_not_become_a_port_plan(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            survey = bundle.create('linux-local', fixture(root/'linux'), root/'capture', cache=root/'cache')
            manifest = json.loads((survey/'manifest.json').read_text())
            source = survey/'blobs'/manifest['records']['pci']['sha256']
            source.chmod(0o600)
            source.write_bytes(b'[]')
            with self.assertRaisesRegex(ValueError, 'checksum'):
                analysis.analyze(survey)


if __name__ == '__main__':
    unittest.main()
