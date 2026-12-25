#!/usr/bin/env python3
"""Exercise library promotion with real disposable ML-DSA signatures, offline.

No server, USB, production key, bootable image or hardware admission is used.
Build gen-update-tool first; temporary keys and library records are discarded.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import patch

from device_support import lab_release_channels as channels, lab_releases as releases
from device_support import lab_repository as repo
from qemu_common import ROOT
from update_fixture import canonical, prepare


def sign(folder, role, value, version):
    signer = 3 if role == 'targets' else 4
    unsigned = folder / f'{role}-{version}.unsigned'
    signed = folder / f'{role}-{version}.signed'
    unsigned.write_bytes(canonical({'signed': value, 'signatures': []}))
    subprocess.run([str(ROOT/'target/debug/gen-update-tool'), 'sign', str(unsigned),
                    str(folder/f'key{signer}.sealed'), str(folder/f'key{signer}.wrap'), str(signed)],
                   check=True, capture_output=True, timeout=15)
    return json.loads(signed.read_bytes())


def described(data):
    return {'length': len(data), 'hashes': {'sha256': hashlib.sha256(data).hexdigest()}}


def metadata(folder, record, version, channel, *, target=None):
    target = target or f'{channel}/qemu-virt/gic2'
    base = {'spec_version': '1.0.37', 'version': version, 'expires': '2030-01-01T00:00:00Z'}
    descriptor = record['descriptor']
    targets = sign(folder, 'targets', {**base, '_type': 'targets', 'targets': {target: {
        'length': descriptor['bytes'], 'hashes': {'sha256': descriptor['sha256']},
        'custom': {'ogen': descriptor['release']}}}}, version)
    snapshot = sign(folder, 'snapshot', {**base, '_type': 'snapshot', 'meta': {
        'targets.json': {'version': version, **described(canonical(targets))}}}, version)
    timestamp = sign(folder, 'timestamp', {**base, '_type': 'timestamp', 'meta': {
        'snapshot.json': {'version': version, **described(canonical(snapshot))}}}, version)
    path = folder / f'bundle-{version}.json'
    path.write_bytes(canonical({'target': target, 'targets': targets, 'snapshot': snapshot, 'timestamp': timestamp}))
    return path


def check():
    if not (ROOT/'target/debug/gen-update-tool').is_file():
        raise ValueError('Build the shared validator: cargo build --offline --locked -p gen-update-tool')
    native = releases.native
    with tempfile.TemporaryDirectory(prefix='ogen-release-library-') as temporary:
        root = Path(temporary)
        image = root/'image.elf'
        header=bytearray(64);header[:7]=b'\x7fELF\x02\x01\x01';header[16:20]=b'\x02\0\xb7\0'
        image.write_bytes(header+b'disposable-nonbootable-library-fixture')
        build = {'schema': 1, 'kind': 'ogen-release-build', 'scope': 'target', 'device': 'qemu-virt',
                 'variant': 'gic2', 'os_version': '0.2.0', 'provisioning_abi': 1,
                 **{name: str(i)*64 for i, name in enumerate(
                     ('bsp_sha256', 'source_sha256', 'configuration_sha256', 'toolchain_sha256'), 1)},
                 'image': repo.reference(root, image)}
        provenance = repo.save(root, image.with_suffix('.provenance.json'), build)
        image_metadata = {'device': build['device'], 'variant': build['variant'], 'features': [],
                          'target': 'aarch64-unknown-none', 'format': 'elf64-aarch64',
                          'os_version': build['os_version'], 'bsp_sha256': build['bsp_sha256'],
                          'sha256': build['image']['sha256']}
        repo.save(root, image.with_suffix('.json'), image_metadata)
        pin = prepare(root, image)
        # Use the real reviewed validator executable with the disposable library.
        with patch.object(releases, 'native', side_effect=lambda command, value, **kw:
                          native(command, value, arguments=kw.get('arguments', ()), root=ROOT)):
            first = releases.register(provenance, 2, root=root)
            args = (first, 'experimental', root/'bundle.json', root/'root.json', pin)
            receipt = releases.promote(*args, root=root)
            assert releases.promote(*args, root=root) == receipt
            build['os_version'] = image_metadata['os_version'] = '0.3.0'
            repo.save(root, provenance, build, replace=True)
            repo.save(root, image.with_suffix('.json'), image_metadata, replace=True)
            second = releases.register(provenance, 3, root=root)
            second_record = releases.inspect(second, root=root)
            for version, channel in enumerate(channels.CHANNELS, 2):
                bundle = metadata(root, second_record, version, channel)
                releases.promote(second, channel, bundle, root/'root.json', pin, root=root)
            # Fresh valid signatures for an old image cannot lower the channel.
            old = metadata(root, releases.inspect(first, root=root), 5, 'experimental')
            try:
                releases.promote(first, 'experimental', old, root/'root.json', pin, root=root)
            except ValueError as error:
                assert 'older' in str(error)
            else:
                raise AssertionError('Old release replaced the current channel')
            # A new metadata version must still pass the real signature check.
            corrupt = metadata(root, second_record, 6, 'experimental')
            value = json.loads(corrupt.read_bytes())
            value['targets']['signed']['targets']['experimental/qemu-virt/gic2']['length'] += 1
            corrupt.write_bytes(canonical(value))
            try:
                releases.promote(second, 'experimental', corrupt, root/'root.json', pin, root=root)
            except ValueError as error:
                assert 'Native system-release contract rejected' in str(error)
            else:
                raise AssertionError('Tampered signed target was published')
            heads = channels.projection(root, 'qemu-virt', 'gic2')['channels']
            assert all(heads[name]['descriptor']['release']['sequence'] == 3 for name in channels.CHANNELS)
    return {'schema': 1, 'real_signatures': 'ML-DSA-65', 'channels': list(channels.CHANNELS),
            'idempotent_retry': True, 'cross_release_checkpoint': True, 'rollback_rejected': True,
            'tampering_rejected': True, 'physical_device_mutations': False}


if __name__ == '__main__':
    print(json.dumps(check(), indent=2))
