"""Versioned, self-contained virtual-PC payloads, never a physical installer.

The archive supplies data only. Verification tools, publisher root and EFI
certificate come from the caller's installed trust policy, never the archive.
"""
from contextlib import contextmanager, redirect_stdout
import hashlib
import gzip
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tarfile
import tempfile

from .catalog import ROOT
from . import artifacts, pc, pc_payload
from .recipe import deployment_version

KIND = 'ogen-pc-deployment-bundle'
LEGACY_LIMITS = {'kernel.elf': 64 * 1024**2, 'esp/EFI/BOOT/BOOTX64.EFI': 32 * 1024**2,
          'kernel.pub': 1952, 'kernel.sig': 3309, 'image-metadata.json': 16384,
          'build-provenance.json': 16384, 'loader-contract.json': 16384,
          'manifest.json': 32768}
LIMITS = {**LEGACY_LIMITS, 'kernel.boot.elf':32*1024**2, 'kernel-payload.json':16384}
TOTAL = sum(LIMITS.values())
ARCHIVE_LIMIT = 128 * 1024**2


def digest(value):
    return hashlib.sha256(value).hexdigest()


def encoded(value):
    return (json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True) + '\n').encode()


def object_bytes(data, maximum):
    def pairs(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError('Duplicate JSON member')
            result[key] = value
        return result
    def invalid(_value):
        raise ValueError('Non-integral JSON value')
    if len(data) > maximum:
        raise ValueError('Bundle JSON exceeds its bound')
    try:
        value = json.loads(data, object_pairs_hook=pairs, parse_float=invalid, parse_constant=invalid)
    except (UnicodeError, json.JSONDecodeError, RecursionError) as error:
        raise ValueError('Invalid bundle JSON') from error
    count = 0
    def bounded(item, depth=0):
        nonlocal count
        count += 1
        if depth > 12 or count > 4096:
            raise ValueError('Bundle JSON structure exceeds its bound')
        if isinstance(item, dict):
            for key, val in item.items():
                if not isinstance(key, str) or len(key) > 256:
                    raise ValueError('Invalid bundle JSON key')
                bounded(val, depth + 1)
        elif isinstance(item, list):
            for val in item:
                bounded(val, depth + 1)
        elif isinstance(item, str) and len(item) > 8192:
            raise ValueError('Bundle JSON string exceeds its bound')
    bounded(value)
    if not isinstance(value, dict):
        raise ValueError('Bundle JSON object required')
    return value


def regular(path, maximum):
    path = Path(path)
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, 'rb') as source:
        before = os.fstat(source.fileno())
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= maximum:
            raise ValueError('Bounded regular bundle input required')
        data = source.read(maximum + 1)
        after = os.fstat(source.fileno())
        identity = lambda s: (s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns)
        if len(data) != before.st_size or identity(before) != identity(after):
            raise ValueError('Bundle input changed during its read')
    return data


def native_verify(directory, *, load_start, load_end):
    executable = ROOT / 'target/debug/gen-pc-bundle'
    if not executable.is_file() or executable.is_symlink():
        raise ValueError('Install trusted gen-pc-bundle verifier before consuming a bundle; no build is performed')
    payload=directory/'kernel.boot.elf'
    arguments=([str(executable),'verify-payload',str(directory/'esp/EFI/BOOT/BOOTX64.EFI'),str(directory/'kernel.elf'),str(payload),str(directory/'kernel-payload.json')]
        if payload.exists() else [str(executable),'verify',str(directory/'esp/EFI/BOOT/BOOTX64.EFI'),str(directory/'kernel.elf')])
    response = subprocess.run([*arguments,str(directory / 'kernel.pub'), str(directory / 'kernel.sig'), hex(load_start), hex(load_end)],
        capture_output=True, timeout=20, check=False)
    if response.returncode or len(response.stdout) > 1024:
        raise ValueError('Native ELF/PE/kernel-signature verification rejected the bundle')
    value = object_bytes(response.stdout, 1024)
    if value != {'schema': 1, 'kind': 'ogen.pc.bundle-verification', 'kernel_verified': True,
                 'efi_inputs_bound': True, 'physical_installation_admitted': False}:
        raise ValueError('Unexpected native bundle verifier contract')


def efi_verify(directory, certificate, pin):
    if certificate is None or not isinstance(pin, str) or re.fullmatch('[0-9a-f]{64}', pin) is None:
        raise ValueError('EFI verification requires an external certificate and explicit SHA-256 pin')
    cert = regular(certificate, 16384)
    if digest(cert) != pin:
        raise ValueError('External EFI authority pin differs')
    # Stage the caller's pinned bytes, not a certificate selected by the archive.
    trusted = directory / 'external-authority.pem'
    with trusted.open('xb') as output:
        os.fchmod(output.fileno(), 0o600)
        output.write(cert)
    executable = ROOT / '.tools/qemu/usr/bin/sbverify'
    if not executable.is_file():
        raise ValueError('Install the trusted sbverify tool before authenticated EFI use')
    response = subprocess.run([str(executable), '--cert', str(trusted),
        str(directory / 'esp/EFI/BOOT/BOOTX64.EFI')], capture_output=True, timeout=20, check=False)
    if response.returncode or len(response.stdout) + len(response.stderr) > 65536:
        raise ValueError('EFI signature does not match the external authority')


def target(recipe, manifest):
    if (recipe.device.id != 'qemu-x86-64-uefi' or recipe.variant.name != 'default'
            or recipe.features or recipe.display.layout != 'desktop'):
        raise ValueError('Bundle consumption requires the normal virtual PC reference')
    if set(manifest) != {'schema', 'kind', 'scope', 'device', 'variant', 'architecture',
            'target', 'os_version', 'bsp_sha256', 'display', 'features', 'files',
            'efi_certificate_sha256', 'physical_installation_admitted'}:
        raise ValueError('Unknown or missing deployment bundle contract member')
    if (type(manifest['schema']) is not int or manifest['schema'] not in (1,2) or manifest['kind'] != KIND or manifest['scope'] != 'qemu-preview'
            or manifest['physical_installation_admitted'] is not False
            or manifest['device'] != recipe.device.id or manifest['variant'] != recipe.variant.name
            or manifest['architecture'] != 'x86_64' or manifest['target'] != recipe.device.kernel.target
            or manifest['bsp_sha256'] != recipe.bsp_sha256
            or manifest['display'] != {'width': recipe.display.width, 'height': recipe.display.height, 'layout': 'desktop'}
            or manifest['features'] != []):
        raise ValueError('Bundle target/BSP/display/scope is incompatible with the selected virtual reference')
    return deployment_version(recipe, manifest['os_version'])


def unpack(path):
    payload = regular(path, ARCHIVE_LIMIT)
    entries = {}
    try:
        # Bound decompression before the tar parser sees extension headers.
        # GNU/PAX/sparse headers can otherwise allocate before iteration yields
        # a member. The closed USTAR contract needs none of those extensions.
        maximum = TOTAL + len(LIMITS) * 1024 + 10240
        with gzip.GzipFile(fileobj=io.BytesIO(payload)) as compressed:
            data = compressed.read(maximum + 1)
        if len(data) > maximum:
            raise ValueError('Deployment bundle decompression budget exceeded')
        offset = 0
        while offset + 512 <= len(data):
            header = data[offset:offset + 512]
            if header == bytes(512):
                if len(data) - offset < 1024 or any(data[offset:]):
                    raise ValueError('Unexpected data after bundle end marker')
                break
            if header[257:263] != b'ustar\0' or header[263:265] != b'00':
                raise ValueError('Only closed USTAR bundle headers are accepted')
            member = tarfile.TarInfo.frombuf(header, 'utf-8', 'strict')
            if (member.name not in LIMITS or member.name in entries or member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE)
                    or member.issparse() or member.linkname or member.mode & 0o7111
                    or not 0 < member.size <= LIMITS[member.name]
                    or len(entries) >= len(LIMITS)):
                raise ValueError('Untrusted bundle member, type, duplicate or extent')
            begin = offset + 512
            end = begin + member.size
            padded = (end + 511) // 512 * 512
            if padded > len(data) or any(data[end:padded]):
                raise ValueError('Truncated bundle member or invalid padding')
            entries[member.name] = data[begin:end]
            offset = padded
        else:
            raise ValueError('Missing bundle end marker')
        if set(entries) not in (set(LEGACY_LIMITS),set(LIMITS)):
            raise ValueError('Bundle member set differs from its closed contract')
    except (tarfile.TarError, EOFError, OSError, UnicodeError, RecursionError) as error:
        raise ValueError('Invalid compressed deployment bundle') from error
    return payload, entries


def validate(recipe, entries):
    manifest = object_bytes(entries['manifest.json'], LIMITS['manifest.json'])
    selected = target(recipe, manifest)
    members=LEGACY_LIMITS if manifest['schema']==1 else LIMITS
    if set(entries)!=set(members):
        raise ValueError('Bundle schema and closed member set differ')
    references = manifest['files']
    if not isinstance(references, dict) or set(references) != set(members) - {'manifest.json'}:
        raise ValueError('Bundle file references differ from the closed member set')
    for name, value in references.items():
        if value != {'bytes': len(entries[name]), 'sha256': digest(entries[name])}:
            raise ValueError('Bundle bytes differ from its manifest')
    metadata = object_bytes(entries['image-metadata.json'], 16384)
    artifacts.verify_metadata(metadata, entries['kernel.elf'], selected)
    provenance = object_bytes(entries['build-provenance.json'], 16384)
    if (type(provenance.get('schema')) is not int or provenance.get('schema') != 1 or provenance.get('kind') != 'ogen-release-build'
            or provenance.get('scope') != 'target' or provenance.get('device') != selected.device.id
            or provenance.get('variant') != selected.variant.name or provenance.get('os_version') != selected.os_version
            or provenance.get('bsp_sha256') != selected.bsp_sha256
            or provenance.get('image', {}).get('sha256') != metadata['sha256']
            or provenance.get('image', {}).get('bytes') != len(entries['kernel.elf'])):
        raise ValueError('Kernel build provenance differs from the deployment payload')
    for key in ('source_sha256', 'configuration_sha256', 'toolchain_sha256'):
        if not isinstance(provenance.get(key), str) or re.fullmatch('[0-9a-f]{64}', provenance[key]) is None:
            raise ValueError('Missing source/configuration/toolchain provenance')
    loader = object_bytes(entries['loader-contract.json'], 16384)
    if (loader.get('kind') != 'ogen-qemu-uefi-fixture' or type(loader.get('schema')) is not int or loader.get('schema') != manifest['schema']
            or loader.get('device') != selected.device.id or loader.get('architecture') != 'x86_64'
            or loader.get('bsp_sha256') != selected.bsp_sha256 or loader.get('display') != selected.display.key
            or loader.get('kernel_sha256') != metadata['sha256']
            or loader.get('loader_sha256') != digest(entries['esp/EFI/BOOT/BOOTX64.EFI'])
            or loader.get('public_key_sha256') != digest(entries['kernel.pub'])
            or loader.get('kernel_signature_sha256') != digest(entries['kernel.sig'])
            or loader.get('physical_installation_admitted') is not False):
        raise ValueError('EFI contract differs from the kernel/signature/BSP payload')
    if manifest['schema']==2:
        object_bytes(entries['kernel-payload.json'],16384)
        if loader.get('boot_payload')!=pc_payload.descriptor(entries['kernel.elf'],entries['kernel.boot.elf'],entries['kernel-payload.json']):
            raise ValueError('Loader payload contract differs from the original ELF/provenance')
    elif 'boot_payload'in loader:
        raise ValueError('Legacy bundle cannot claim an unverified transformed payload')
    pin = manifest['efi_certificate_sha256']
    if pin is not None and (not isinstance(pin, str) or re.fullmatch('[0-9a-f]{64}', pin) is None):
        raise ValueError('Invalid EFI certificate identity')
    return selected, manifest, metadata, provenance, loader


@contextmanager
def verified(path, recipe, *, attestation=None, root_file=None, root_pin=None,
             efi_certificate=None, efi_pin=None):
    payload, entries = unpack(path)
    selected, manifest, metadata, provenance, loader = validate(recipe, entries)
    publisher = False
    if any(value is not None for value in (attestation, root_file, root_pin)):
        if attestation is None or root_file is None or root_pin is None:
            raise ValueError('Authenticated bundle requires external metadata/root/pin together')
        from . import lab_releases, lab_release_channels
        envelope = object_bytes(regular(attestation, 512 * 1024), 512 * 1024)
        if envelope.get('target') != f'experimental/{selected.device.id}/{selected.variant.name}':
            raise ValueError('Authenticated PC bundle must bind the experimental virtual target')
        # The artifact cannot choose a previous checkpoint or a trust root.
        envelope['checkpoint'] = lab_release_channels.EMPTY_CHECKPOINT.copy()
        checked = lab_releases.native('verify-bundle', envelope,
            arguments=(str(Path(root_file).resolve()), root_pin))
        release = checked.get('release', {})
        if (checked.get('sha256') != digest(payload) or checked.get('bytes') != len(payload)
                or release.get('device') != selected.device.id or release.get('variant') != selected.variant.name
                or release.get('architecture') != 'x86_64' or release.get('os_version') != selected.os_version
                or release.get('bsp_revision') != selected.bsp_sha256
                or release.get('provisioning_abi') != provenance.get('provisioning_abi')
                or release.get('data_schema') != 1 or release.get('rollback_data_schema') != 1
                or any(release.get(key) != provenance[key] for key in
                    ('source_sha256', 'configuration_sha256', 'toolchain_sha256'))):
            raise ValueError('Signed system release differs from the complete PC bundle')
        publisher = True
        if manifest['efi_certificate_sha256'] is None:
            raise ValueError('Authenticated PC distribution also requires an externally signed EFI loader')
    with tempfile.TemporaryDirectory(prefix='ogen-pc-bundle-') as temporary:
        directory = Path(temporary)
        # All names/types/sizes/JSON/hash/target/authority checks above precede
        # extraction. No path or executable supplied by the archive is run.
        for name, contents in entries.items():
            output = directory / name
            output.parent.mkdir(parents=True, exist_ok=True)
            with output.open('xb') as stream:
                os.fchmod(stream.fileno(), 0o600)
                stream.write(contents)
        from check_elf import check
        with redirect_stdout(io.StringIO()):
            check(directory / 'kernel.elf', device=selected.device)
        native_verify(directory, load_start=selected.device.kernel.load_start, load_end=selected.device.kernel.load_end)
        if manifest['efi_certificate_sha256'] is not None:
            if efi_pin != manifest['efi_certificate_sha256']:
                raise ValueError('Signed EFI requires its caller-pinned external authority')
            efi_verify(directory, efi_certificate, efi_pin)
        elif efi_certificate is not None or efi_pin is not None:
            raise ValueError('Bundle does not claim the selected EFI certificate')
        # pc.command accepts this existing contract and performs its independent
        # immutable file/BSP checks. It never invokes compilation or signing.
        (directory / 'manifest.json').write_bytes(encoded(loader))
        yield selected, directory, {'manifest': manifest, 'metadata': metadata, 'provenance': provenance,
            'publisher_authenticated': publisher, 'efi_authenticated': manifest['efi_certificate_sha256'] is not None,
            'physical_installation_admitted': False, 'bundle_sha256': digest(payload), 'bundle_bytes': len(payload)}


def inspect(path, recipe, **trust):
    with verified(path, recipe, **trust) as (_selected, _directory, report):
        return report


def export(recipe, *, output=None, prepared=None, signed_loader=None, efi_certificate=None, efi_pin=None):
    if recipe.features or recipe.device.id != 'qemu-x86-64-uefi':
        raise ValueError('Only a normal virtual-PC build can be exported')
    if signed_loader is None and (efi_certificate is not None or efi_pin is not None):
        raise ValueError('EFI authority options require an already signed loader; export never signs')
    if signed_loader is not None and (efi_certificate is None or efi_pin is None):
        raise ValueError('Exporting signed EFI requires its external certificate and pin')
    artifacts.verify_image(recipe.image, recipe)
    prepared = Path(prepared) if prepared is not None else pc.prepare(recipe)
    pc.private_parents(prepared)
    entries = {
        'kernel.elf': regular(recipe.image, LIMITS['kernel.elf']),
        'esp/EFI/BOOT/BOOTX64.EFI': regular(signed_loader or prepared / 'esp/EFI/BOOT/BOOTX64.EFI', LIMITS['esp/EFI/BOOT/BOOTX64.EFI']),
        'kernel.pub': regular(prepared / 'signature/kernel.pub', 1952),
        'kernel.sig': regular(prepared / 'signature/kernel.sig', 3309),
        'image-metadata.json': regular(recipe.image.with_suffix('.json'), 16384),
        'build-provenance.json': regular(recipe.image.with_suffix('.provenance.json'), 16384),
        'loader-contract.json': regular(prepared / 'manifest.json', 16384),
    }
    loader = object_bytes(entries['loader-contract.json'], 16384)
    if loader.get('schema')==2:
        entries['kernel.boot.elf']=regular(prepared/'kernel.boot.elf',LIMITS['kernel.boot.elf'])
        entries['kernel-payload.json']=regular(prepared/'kernel-payload.json',16384)
        pc_payload.verify(prepared,loader.get('boot_payload'))
    loader['loader_sha256'] = digest(entries['esp/EFI/BOOT/BOOTX64.EFI'])
    entries['loader-contract.json'] = encoded(loader)
    manifest = {'schema': loader.get('schema'), 'kind': KIND, 'scope': 'qemu-preview', 'device': recipe.device.id,
        'variant': recipe.variant.name, 'architecture': 'x86_64', 'target': recipe.device.kernel.target,
        'os_version': recipe.os_version, 'bsp_sha256': recipe.bsp_sha256,
        'display': {'width': recipe.display.width, 'height': recipe.display.height, 'layout': recipe.display.layout},
        'features': [], 'files': {name: {'bytes': len(value), 'sha256': digest(value)} for name, value in entries.items()},
        'efi_certificate_sha256': efi_pin if signed_loader is not None else None,
        'physical_installation_admitted': False}
    entries['manifest.json'] = encoded(manifest)
    validate(recipe, entries)
    folder = ROOT / 'target/packages' / recipe.device.id / recipe.variant.name
    if output is None:
        pc.owned_cache_directory(folder)
        output = folder / f'gen-os-{recipe.os_version}-{recipe.display.key}-{digest(entries["manifest.json"])[:20]}.pc.tar.gz'
    output = Path(output)
    pc.private_parents(output.parent)
    with tempfile.TemporaryDirectory(prefix='.pc-bundle-', dir=output.parent) as temporary:
        stage = Path(temporary) / 'bundle.tar.gz'
        with stage.open('xb') as stream:
            os.fchmod(stream.fileno(), 0o600)
            with gzip.GzipFile(fileobj=stream, mode='wb', mtime=0, filename='') as compressed:
                with tarfile.open(fileobj=compressed, mode='w', format=tarfile.USTAR_FORMAT) as archive:
                    for name in sorted(entries):
                        entry = tarfile.TarInfo(name)
                        entry.size, entry.mode, entry.mtime = len(entries[name]), 0o600, 0
                        archive.addfile(entry, io.BytesIO(entries[name]))
            stream.flush(); os.fsync(stream.fileno())
        inspect(stage, recipe, efi_certificate=efi_certificate if signed_loader else None,
                efi_pin=efi_pin if signed_loader else None)
        try:
            os.link(stage, output, follow_symlinks=False)
        except FileExistsError:
            if regular(output, ARCHIVE_LIMIT) != regular(stage, ARCHIVE_LIMIT):
                raise ValueError('Immutable PC bundle output already differs') from None
        from .lab_repository import sync_directory
        sync_directory(output.parent)
    return output


def launch(path, recipe, *, headless=False, network=True, **trust):
    with verified(path, recipe, **trust) as (selected, directory, _report):
        # A preview never opens an existing vault or downgrades its schema.
        disk = directory / 'preview-data.img'
        with disk.open('xb') as stream:
            os.fchmod(stream.fileno(), 0o600)
            stream.truncate(64 * 1024**2)
        try:
            return subprocess.call(pc.command(selected, directory, disk, headless=headless,
                                              network=network, allow_reboot=True))
        except KeyboardInterrupt:
            return 0


def trust_arguments(parser):
    parser.add_argument('--attestation', type=Path, help='external signed TUF metadata for the complete bundle payload')
    parser.add_argument('--publisher-root', type=Path, help='caller-provided trusted publisher root')
    parser.add_argument('--publisher-pin', help='external SHA-256 of the trusted publisher root')
    parser.add_argument('--efi-certificate', type=Path, help='caller-provided EFI signing certificate')
    parser.add_argument('--efi-pin', help='external SHA-256 of the EFI certificate bytes')


def trust_options(args):
    return {'attestation': args.attestation, 'root_file': args.publisher_root,
            'root_pin': args.publisher_pin, 'efi_certificate': args.efi_certificate, 'efi_pin': args.efi_pin}


def arguments(parser):
    commands = parser.add_subparsers(dest='pc_bundle_action', required=True)
    for action in ('export', 'inspect', 'run'):
        command = commands.add_parser(action)
        command.add_argument('--screen', default='1280x800')
        if action == 'export':
            command.add_argument('--output', type=Path)
            command.add_argument('--prepared', type=Path, help='existing verified local EFI composition; producer only')
            command.add_argument('--signed-loader', type=Path, help='EFI application signed outside this command')
            command.add_argument('--efi-certificate', type=Path)
            command.add_argument('--efi-pin')
        else:
            command.add_argument('--bundle', required=True, type=Path)
            trust_arguments(command)
        if action == 'run':
            command.add_argument('--headless', action='store_true')


def run(args):
    from .recipe import resolve_recipe
    recipe = resolve_recipe('qemu-x86-64-uefi', 'default', args.screen, 'desktop')
    if args.pc_bundle_action == 'export':
        print(export(recipe, output=args.output, prepared=args.prepared, signed_loader=args.signed_loader,
                     efi_certificate=args.efi_certificate, efi_pin=args.efi_pin))
        return 0
    if args.pc_bundle_action == 'inspect':
        print(json.dumps(inspect(args.bundle, recipe, **trust_options(args)), indent=2))
        return 0
    return launch(args.bundle, recipe, headless=args.headless, **trust_options(args))
