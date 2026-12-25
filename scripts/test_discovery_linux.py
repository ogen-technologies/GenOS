import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
from device_support.discovery import linux, bundle, analysis
from device_support.discovery.coverage import describe


class LinuxDiscovery(unittest.TestCase):
    def test_three_architectures_share_bounded_capture_and_full_gap_report(self):
        for machine in ('aarch64','x86_64','riscv64'):
            with self.subTest(machine=machine), tempfile.TemporaryDirectory() as tmp:
                root=Path(tmp); (root/'proc/sys/kernel/random').mkdir(parents=True)
                (root/'proc/sys/kernel/random/boot_id').write_text('fixture-boot')
                (root/'proc/cpuinfo').write_text('processor: 0\n')
                with patch('subprocess.run') as command:
                    records=linux.capture(root=root,machine=machine)
                    captured=bundle.create('linux-local',records,root/'capture',cache=root/'cache')
                    report=analysis.analyze(captured)
                    command.assert_not_called()
                self.assertEqual(report['observations']['architecture'],machine)
                self.assertTrue(report['observations']['same_boot_observed'])
                self.assertFalse(report['installation_ready'])
                domains=describe(report['observations'])
                self.assertEqual(len(domains),13)
                self.assertTrue(all(not d['hardware_passed'] for d in domains))
                self.assertTrue(all(d['missing_probes'] for d in domains))

    def test_acpi_integrity_and_zero_length_madt_entry_rejected(self):
        data=bytearray(44); data[:4]=b'APIC'; struct.pack_into('<I',data,4,len(data))
        data[9]=(-sum(data))%256
        self.assertEqual(linux.acpi_table(data)['interrupt_entry_types'],{})
        data[-1]=1
        with self.assertRaises(ValueError): linux.acpi_table(data)
        data.extend(b'\0\0'); struct.pack_into('<I',data,4,len(data)); data[9]=0; data[9]=(-sum(data))%256
        with self.assertRaises(ValueError): linux.acpi_table(data)

    def test_smbios_does_not_export_serials_and_rejects_truncation(self):
        raw=b'\x01\x04\x01\x00PRIVATE-SERIAL\x00\x00\x7f\x04\xff\xff\x00\x00'
        self.assertNotIn('PRIVATE',json.dumps(linux.smbios_table(raw)))
        with self.assertRaises(ValueError): linux.smbios_table(raw[:-1])

    def test_external_links_and_oversized_sources_cannot_escape_capture(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); (root/'source').symlink_to('/etc/passwd')
            with self.assertRaises(ValueError): linux.read_field(root,'source')
            (root/'large').write_bytes(b'a'*100)
            self.assertEqual(linux.read_field(root,'large',10)['status'],'oversized')
            with patch.object(bundle,'read',side_effect=PermissionError()):
                self.assertEqual(linux.read_field(root,'missing')['status'],'denied')

    def test_class_status_distinguishes_denial_and_no_peripheral_and_excludes_secrets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);battery=root/'sys/class/power_supply/BAT0';battery.mkdir(parents=True)
            (battery/'voltage_now').write_text('4100000');(battery/'serial_number').write_text('PRIVATE')
            records=linux.capture(root=root,machine='x86_64');groups=json.loads(records['peripherals']['data'])
            self.assertEqual(groups['power_supplies']['status'],'ok');self.assertNotIn('PRIVATE',records['peripherals']['data'].decode())
            statuses={}
            with patch.object(linux.os,'scandir',side_effect=PermissionError()):
                self.assertEqual(linux.entries(root,'sys/class/net',statuses=statuses),[])
            self.assertEqual(statuses['sys/class/net'],'denied')

    def test_smbios_entry_checksum_and_maximum_table_bound(self):
        entry=bytearray(24);entry[:5]=b'_SM3_';entry[6:9]=bytes([24,3,5]);entry[12:16]=(128).to_bytes(4,'little');entry[5]=(-sum(entry))%256
        self.assertEqual(linux.smbios_entry(entry,64)['version'],'3.5')
        with self.assertRaises(ValueError):linux.smbios_entry(entry,129)
        entry[-1]^=1
        with self.assertRaises(ValueError):linux.smbios_entry(entry,64)


if __name__=='__main__': unittest.main()
