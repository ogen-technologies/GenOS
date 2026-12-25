#!/usr/bin/env python3
"""Exercise existing native-PC artifacts and external disposable trust only.

No kernel build, physical device, personal vault or production authority is
used. --qemu repeats the normal FirstRun probe through the imported bundle.
"""
import argparse
from dataclasses import replace
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
from unittest.mock import patch

from device_support.catalog import ROOT
from device_support.recipe import resolve_recipe
from device_support import pc_bundle as bundle, lab_releases as releases
from check_release_library import metadata
from update_fixture import prepare


def check(prepared, *, qemu=False):
    recipe = resolve_recipe('qemu-x86-64-uefi', 'default', '1280x800', 'desktop')
    artifacts = ROOT / 'artifacts/ecosystem-next'; artifacts.mkdir(parents=True, exist_ok=True)
    tools = ROOT / '.tools/qemu/usr/bin'
    with tempfile.TemporaryDirectory(prefix='ogen-pc-bundle-check-') as temporary:
        root = Path(temporary)
        preview = bundle.export(recipe, prepared=prepared, output=root / 'preview.pc.tar.gz')
        consumer = replace(recipe, os_version='9.0.0')
        with patch.object(bundle.pc, 'prepare', side_effect=AssertionError('consumer attempted compilation/signing')):
            report = bundle.inspect(preview, consumer)
            assert report['manifest']['os_version'] == recipe.os_version
        # External signing occurs before export. Neither exporter nor importer
        # takes an EFI private key or creates a publisher authority.
        key, cert, signed = (root / name for name in ('fixture.key', 'fixture.pem', 'signed.efi'))
        subprocess.run(['/usr/bin/openssl', 'req', '-new', '-x509', '-newkey', 'rsa:2048',
            '-nodes', '-sha256', '-days', '1', '-subj', '/CN=OGEN disposable bundle check/',
            '-keyout', str(key), '-out', str(cert)], capture_output=True, check=True, timeout=20)
        key.chmod(0o600)
        subprocess.run([str(tools / 'sbsign'), '--key', str(key), '--cert', str(cert),
            '--output', str(signed), str(prepared / 'esp/EFI/BOOT/BOOTX64.EFI')],
            capture_output=True, check=True, timeout=20)
        key.unlink()
        certificate_pin = hashlib.sha256(cert.read_bytes()).hexdigest()
        authenticated = bundle.export(recipe, prepared=prepared, output=root / 'signed.pc.tar.gz',
            signed_loader=signed, efi_certificate=cert, efi_pin=certificate_pin)
        # Reuse the existing real ML-DSA fixture's offline roles; replace its
        # ARM target with this exact PC transport descriptor before promotion.
        provenance = json.loads(recipe.image.with_suffix('.provenance.json').read_text())
        authenticated.with_suffix('.provenance.json').write_bytes(bundle.encoded(provenance))
        pin = prepare(root, authenticated)
        real_native = releases.native
        with patch.object(releases, 'native', side_effect=lambda command, value, **options:
                real_native(command, value, root=ROOT, arguments=options.get('arguments', ()))):
            release = releases.register_pc_bundle(authenticated, 1, root=root,
                efi_certificate=cert, efi_pin=certificate_pin)
            record = releases.inspect(release, root=root)
            attestation = metadata(root, record, 2, 'experimental',
                target='experimental/qemu-x86-64-uefi/default')
            releases.promote(release, 'experimental', attestation, root / 'root.json', pin, root=root)
            options = dict(attestation=attestation, root_file=root / 'root.json', root_pin=pin,
                efi_certificate=cert, efi_pin=certificate_pin)
            with patch.object(bundle.pc, 'prepare', side_effect=AssertionError('consumer attempted signing')):
                verified = bundle.inspect(authenticated, consumer, **options)
            assert verified['publisher_authenticated'] and verified['efi_authenticated']
            assert not verified['physical_installation_admitted']
            try:
                bundle.inspect(authenticated, consumer, **{**options, 'root_pin': '0' * 64})
            except ValueError:
                pass
            else:
                raise AssertionError('Foreign publisher root pin admitted')
            changed = json.loads(attestation.read_text())
            changed['targets']['signed']['targets']['experimental/qemu-x86-64-uefi/default']['length'] += 1
            invalid = root / 'changed-attestation.json'; invalid.write_bytes(bundle.encoded(changed))
            try:
                bundle.inspect(authenticated, consumer, **{**options, 'attestation': invalid})
            except ValueError:
                pass
            else:
                raise AssertionError('Altered signed payload metadata admitted')
            for channel in ('candidate', 'stable'):
                try:
                    releases.promote(release, channel, attestation, root / 'root.json', pin, root=root)
                except ValueError:
                    pass
                else:
                    raise AssertionError('Preview granted physical production promotion')
        # A changed executable section retains a valid kernel signature and
        # metadata hashes, but must fail the independent external EFI gate.
        damaged = bytearray(signed.read_bytes())
        pe = int.from_bytes(damaged[0x3c:0x40], 'little')
        count = int.from_bytes(damaged[pe + 6:pe + 8], 'little')
        table = pe + 24 + int.from_bytes(damaged[pe + 20:pe + 22], 'little')
        for i in range(count):
            at = table + 40 * i
            if damaged[at:at + 8].rstrip(b'\0') == b'.text':
                offset = struct.unpack_from('<I', damaged, at + 20)[0]
                damaged[offset] ^= 1
                break
        else:
            raise AssertionError('Signed PE text section absent')
        invalid = root / 'modified.efi'; invalid.write_bytes(damaged)
        try:
            bundle.export(recipe, prepared=prepared, output=root / 'rejected.pc.tar.gz',
                signed_loader=invalid, efi_certificate=cert, efi_pin=certificate_pin)
        except ValueError as error:
            assert 'EFI signature' in str(error), error
        else:
            raise AssertionError('Modified EFI admitted by its certificate')
        assert not (root / 'rejected.pc.tar.gz').exists()
        booted = False
        if qemu:
            from smoke_pc import Guest
            with patch.object(bundle.pc, 'prepare', side_effect=AssertionError('consumer tried to rebuild')):
                with bundle.verified(preview, consumer) as (selected, directory, _report):
                    disk = directory / 'fresh-data.img'
                    with disk.open('xb') as stream:
                        os.fchmod(stream.fileno(), 0o600); stream.truncate(64 * 1024**2)
                    before = hashlib.sha256(disk.read_bytes()).hexdigest()
                    guest = Guest(selected, directory, disk, directory, network=False)
                    try:
                        guest.wait('BOOT_READY'); guest.wait('SYSTEM_BOOT: FirstRun')
                        guest.process.stdin.write(b'help\n'); guest.process.stdin.flush()
                        guest.wait('run (EL0 application)', 10)
                        assert b'ENTROPY: unavailable' not in guest.output
                        assert hashlib.sha256(disk.read_bytes()).hexdigest() == before
                        booted = True
                    finally:
                        guest.close()
                        (artifacts / 'pc-bundle-qemu.log').write_bytes(guest.output)
        result = {'schema': 'ogen.pc.bundle-check.v1', 'scope': 'disposable-qemu-only',
            'kernel_sha256': provenance['image']['sha256'], 'bundle_sha256': report['bundle_sha256'],
            'embedded_old_version_after_checkout_bump': True, 'kernel_mldsa_signature_verified': True,
            'external_tuf_signature_verified': True, 'external_efi_certificate_verified': True,
            'foreign_root_pin_rejected': True, 'altered_attestation_rejected': True,
            'modified_pe_rejected': True, 'candidate_stable_closed': True,
            'consumer_build_or_sign_calls': 0, 'normal_first_run_from_imported_bundle': booted,
            'physical_installation_admitted': False, 'personal_vault_accessed': False,
            'host_firmware_mutations': False}
    (artifacts / 'pc-bundle-validation.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--prepared', required=True, type=Path)
    parser.add_argument('--qemu', action='store_true')
    arguments = parser.parse_args()
    print(json.dumps(check(arguments.prepared, qemu=arguments.qemu), indent=2))
