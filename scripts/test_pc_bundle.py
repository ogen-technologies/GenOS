"""Archive/admission regressions; no QEMU, personal vault or physical device."""
from dataclasses import replace
import gzip
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

from device_support import artifacts, pc_bundle as b
from device_support.recipe import resolve_recipe


class Bundles(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.recipe = resolve_recipe('qemu-x86-64-uefi', 'default', '1280x800', 'desktop')
        (self.root / 'Cargo.toml').write_text('[workspace.package]\nversion="9.0.0"\n')
        selected = patch('device_support.recipe.ROOT', self.root)
        selected.start(); self.addCleanup(selected.stop)
        self.native = patch.object(b, 'native_verify')
        self.verifier = self.native.start(); self.addCleanup(self.native.stop)
        elf = patch('check_elf.check')
        elf.start(); self.addCleanup(elf.stop)
        kernel = bytearray(256)
        kernel[:7] = b'\x7fELF\x02\x01\x01'
        kernel[16:20] = b'\x02\0\x3e\0'
        self.kernel = bytes(kernel)
        self.recipe.image.parent.mkdir(parents=True)
        self.recipe.image.write_bytes(self.kernel)
        self.metadata = artifacts.metadata(self.recipe, self.kernel)
        self.recipe.image.with_suffix('.json').write_bytes(b.encoded(self.metadata))
        self.provenance = {'schema': 1, 'kind': 'ogen-release-build', 'scope': 'target',
            'device': self.recipe.device.id, 'variant': 'default', 'os_version': self.recipe.os_version,
            'bsp_sha256': self.recipe.bsp_sha256, 'source_sha256': '1' * 64,
            'configuration_sha256': '2' * 64, 'toolchain_sha256': '3' * 64,
            'provisioning_abi': 1, 'image': {'path': 'target/frozen.elf',
                'bytes': len(self.kernel), 'sha256': b.digest(self.kernel)}}
        self.recipe.image.with_suffix('.provenance.json').write_bytes(b.encoded(self.provenance))
        self.prepared = self.root / 'prepared'
        self.loader = self.prepared / 'esp/EFI/BOOT/BOOTX64.EFI'
        self.loader.parent.mkdir(parents=True)
        self.loader.write_bytes(b'MZ fixture, native verification is isolated in these host tests')
        signature = self.prepared / 'signature'; signature.mkdir()
        (signature / 'kernel.pub').write_bytes(bytes(1952))
        (signature / 'kernel.sig').write_bytes(bytes(3309))
        loader = {'schema': 1, 'kind': 'ogen-qemu-uefi-fixture', 'device': self.recipe.device.id,
            'architecture': 'x86_64', 'bsp_sha256': self.recipe.bsp_sha256,
            'display': self.recipe.display.key, 'kernel_sha256': b.digest(self.kernel),
            'loader_sha256': b.digest(self.loader.read_bytes()),
            'public_key_sha256': b.digest(bytes(1952)), 'kernel_signature_sha256': b.digest(bytes(3309)),
            'physical_installation_admitted': False, 'firmware_signature_qualified': False}
        (self.prepared / 'manifest.json').write_bytes(b.encoded(loader))
        self.output = self.root / 'bundle.pc.tar.gz'
        b.export(self.recipe, output=self.output, prepared=self.prepared)
        self.payload, self.entries = b.unpack(self.output)
        self.verifier.reset_mock()

    def archive(self, entries=None, *, extra=None):
        output = self.root / 'changed.pc.tar.gz'
        with gzip.open(output, 'wb') as stream:
            with tarfile.open(fileobj=stream, mode='w', format=tarfile.USTAR_FORMAT) as archive:
                for name, data in (entries or self.entries).items():
                    info = tarfile.TarInfo(name); info.size = len(data); info.mode = 0o600
                    archive.addfile(info, io.BytesIO(data))
                if extra is not None:
                    archive.addfile(extra, io.BytesIO(b'x') if extra.size else None)
        return output

    def manifest(self, **changes):
        entries = dict(self.entries)
        value = json.loads(entries['manifest.json']); value.update(changes)
        entries['manifest.json'] = b.encoded(value)
        return self.archive(entries)

    def test_self_contained_preview_is_verified_without_compiler_or_signer(self):
        with patch.object(b.pc, 'prepare', side_effect=AssertionError('consumer cannot compile/sign')):
            report = b.inspect(self.output, self.recipe)
        self.assertEqual(report['manifest']['os_version'], self.recipe.os_version)
        self.assertFalse(report['publisher_authenticated'])
        self.assertFalse(report['efi_authenticated'])
        self.assertFalse(report['physical_installation_admitted'])
        self.verifier.assert_called_once()

    def test_v2_keeps_full_provenance_and_authenticates_the_separate_boot_payload(self):
        (self.prepared/'kernel.elf').write_bytes(self.kernel)
        payload=b'compact boot payload';contract=b'{"schema":1}\n'
        (self.prepared/'kernel.boot.elf').write_bytes(payload)
        (self.prepared/'kernel-payload.json').write_bytes(contract)
        path=self.prepared/'manifest.json';loader=json.loads(path.read_bytes())
        loader.update(schema=2,boot_payload=b.pc_payload.descriptor(self.kernel,payload,contract));path.write_bytes(b.encoded(loader))
        output=self.root/'v2.pc.tar.gz'
        with patch.object(b.pc_payload,'verify')as comparison:
            b.export(self.recipe,output=output,prepared=self.prepared)
            comparison.assert_called_once()
        _,entries=b.unpack(output)
        report=b.inspect(output,self.recipe)
        self.assertEqual(report['manifest']['schema'],2)
        self.assertEqual(entries['kernel.elf'],self.kernel)
        self.assertEqual(report['provenance'],self.provenance)
        self.assertEqual(entries['kernel.boot.elf'],payload)
        self.assertEqual(b.inspect(self.output,self.recipe)['manifest']['schema'],1)
        self.verifier.reset_mock()
        changed=dict(entries);changed['kernel.boot.elf']+=b'corruption'
        outer=json.loads(changed['manifest.json']);outer['files']['kernel.boot.elf']={'bytes':len(changed['kernel.boot.elf']),'sha256':b.digest(changed['kernel.boot.elf'])};changed['manifest.json']=b.encoded(outer)
        with self.assertRaisesRegex(ValueError,'payload contract'):
            b.inspect(self.archive(changed),self.recipe)
        self.verifier.assert_not_called()
        changed=dict(entries);outer=json.loads(changed['manifest.json']);outer['schema']=1;changed['manifest.json']=b.encoded(outer)
        with self.assertRaisesRegex(ValueError,'closed member set'):
            b.inspect(self.archive(changed),self.recipe)

    def test_selected_archive_owns_version_after_checkout_bump(self):
        newer = replace(self.recipe, os_version='9.0.0')
        with b.verified(self.output, newer) as (selected, _directory, report):
            self.assertEqual(selected.os_version, self.recipe.os_version)
            self.assertEqual(report['manifest']['os_version'], self.recipe.os_version)
        self.assertEqual(newer.os_version, '9.0.0')

    def test_wrong_target_bsp_display_and_self_declared_authority_are_refused(self):
        for changes in ({'device': 'qemu-virt'}, {'architecture': 'aarch64'},
                {'bsp_sha256': 'a' * 64}, {'features': ['el0-selftest']},
                {'scope': 'production'}, {'physical_installation_admitted': True},
                {'display': {'width': 1600, 'height': 1000, 'layout': 'desktop'}},
                {'schema': True}, {'os_version': '01.0.0'}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                b.inspect(self.manifest(**changes), self.recipe)
        self.verifier.assert_not_called()

    def test_archive_paths_links_duplicate_members_and_extensions_are_rejected(self):
        for name, kind in [('../outside', tarfile.REGTYPE), ('/tmp/outside', tarfile.REGTYPE),
                ('kernel.elf', tarfile.SYMTYPE), ('kernel.elf', tarfile.LNKTYPE),
                ('kernel.elf', tarfile.REGTYPE), ('unknown.py', tarfile.REGTYPE),
                ('pax', tarfile.XHDTYPE), ('long', tarfile.GNUTYPE_LONGNAME),
                ('kernel.elf', tarfile.GNUTYPE_SPARSE)]:
            info = tarfile.TarInfo(name); info.type = kind; info.size = 1 if kind == tarfile.REGTYPE else 0
            info.linkname = 'outside' if kind in (tarfile.SYMTYPE, tarfile.LNKTYPE) else ''
            with self.subTest(name=name, kind=kind), self.assertRaises(ValueError):
                b.inspect(self.archive(extra=info), self.recipe)
        self.verifier.assert_not_called()

    def test_payload_tamper_missing_members_or_duplicate_json_fail_before_staging(self):
        changed = dict(self.entries); changed['kernel.elf'] += b'changed'
        missing = dict(self.entries); del missing['kernel.sig']
        duplicate = dict(self.entries); duplicate['manifest.json'] = b'{"schema":1,' + duplicate['manifest.json'][1:]
        for entries in (changed, missing, duplicate):
            with self.assertRaises(ValueError):
                b.inspect(self.archive(entries), self.recipe)
        self.verifier.assert_not_called()

    def test_decompression_is_bounded_before_extension_processing(self):
        bomb = self.root / 'bomb.gz'
        bomb.write_bytes(gzip.compress(bytes(30000)))
        with patch.object(b, 'TOTAL', 0), self.assertRaisesRegex(ValueError, 'decompression budget'):
            b.unpack(bomb)

    def test_trailing_nonzero_tar_content_and_nonregular_input_are_refused(self):
        raw = gzip.decompress(self.payload)
        path = self.root / 'trailing.gz'; path.write_bytes(gzip.compress(raw + b'not another archive'))
        with self.assertRaises(ValueError): b.unpack(path)
        link = self.root / 'alias'; link.symlink_to(self.output)
        with self.assertRaises(OSError): b.unpack(link)

    def test_bundle_cannot_supply_its_own_publisher_authority(self):
        info = tarfile.TarInfo('root.json'); info.size = 1; info.mode = 0o600
        with self.assertRaises(ValueError): b.inspect(self.archive(extra=info), self.recipe)
        with self.assertRaisesRegex(ValueError, 'metadata/root/pin together'):
            b.inspect(self.output, self.recipe, attestation=self.root / 'self-authority.json')

    def test_signed_efi_claim_requires_the_external_certificate_pin(self):
        path = self.manifest(efi_certificate_sha256='a' * 64)
        with self.assertRaisesRegex(ValueError, 'caller-pinned'):
            b.inspect(path, self.recipe)
        cert = self.root / 'foreign.pem'; cert.write_bytes(b'foreign public authority')
        with self.assertRaisesRegex(ValueError, 'authority pin differs'):
            b.inspect(path, self.recipe, efi_certificate=cert, efi_pin='a' * 64)

    def test_provenance_or_loader_contract_changes_cannot_be_hidden_by_outer_hashes(self):
        for name, field, value in [('build-provenance.json', 'device', 'qemu-virt'),
                                   ('loader-contract.json', 'kernel_sha256', '0' * 64)]:
            entries = dict(self.entries); document = json.loads(entries[name]); document[field] = value
            entries[name] = b.encoded(document)
            manifest = json.loads(entries['manifest.json'])
            manifest['files'][name] = {'bytes': len(entries[name]), 'sha256': b.digest(entries[name])}
            entries['manifest.json'] = b.encoded(manifest)
            with self.assertRaises(ValueError): b.inspect(self.archive(entries), self.recipe)

    def test_export_is_immutable_and_reproducible_for_existing_frozen_inputs(self):
        before = self.output.read_bytes()
        self.assertEqual(b.export(self.recipe, output=self.output, prepared=self.prepared), self.output)
        self.assertEqual(self.output.read_bytes(), before)
        self.output.write_bytes(b'not the immutable payload')
        with self.assertRaises(ValueError): b.export(self.recipe, output=self.output, prepared=self.prepared)

    def test_preview_never_opens_an_existing_user_vault(self):
        captured = []
        def command(_recipe, directory, disk, **_options):
            self.assertEqual(disk.parent, directory)
            self.assertEqual(disk.stat().st_size, 64 * 1024**2)
            self.assertEqual(disk.stat().st_mode & 0o777, 0o600)
            captured.append(directory)
            return ['trusted-qemu']
        with (patch.object(b.pc, 'disk', side_effect=AssertionError('personal vault accessed')),
                patch.object(b.pc, 'prepare', side_effect=AssertionError('signer invoked')),
                patch.object(b.pc, 'command', side_effect=command), patch.object(b.subprocess, 'call', return_value=0)):
            self.assertEqual(b.launch(self.output, self.recipe), 0)
        self.assertFalse(captured[0].exists())

    def test_global_registration_binds_the_complete_bundle_and_preserves_kernel_provenance(self):
        from device_support import lab_releases, lab_repository
        with patch.object(lab_releases, 'native', side_effect=lambda _command, value, **_options: value):
            path = lab_releases.register_pc_bundle(self.output, 1, root=self.root)
        record = lab_releases.inspect(path, root=self.root)
        self.assertEqual(record['descriptor']['sha256'], b.digest(self.payload))
        self.assertEqual(record['descriptor']['bytes'], len(self.payload))
        self.assertNotEqual(record['descriptor']['sha256'], b.digest(self.kernel))
        self.assertEqual(record['descriptor']['release']['architecture'], 'x86_64')
        self.assertEqual(record['descriptor']['release']['firmware_sha256'], [])
        build = lab_repository.object_at(self.root, record['provenance']['path'])
        self.assertEqual(build['kernel_build'], self.provenance)
        self.assertFalse(record['deployment_authorized'])


if __name__ == '__main__':
    unittest.main()
