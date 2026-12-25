"""Immutable release library. Public target payloads never contain unit data.

Promotion records reference signed metadata verified by the native contract.
They are publication decisions, never substitutes for per-device admissions.
"""
from datetime import datetime,timezone
import json
from pathlib import Path
import subprocess
from . import lab_repository as repo,lab_images
from . import lab_release_channels as channels
from .catalog import ROOT,identifier
from .discovery.bundle import read
import struct

MAX_RELEASES=channels.MAX_RELEASES
CHANNELS=channels.CHANNELS


def archive(root,path,data,maximum=repo.JSON_LIMIT):
    """Recover a partially published immutable record without replacing bytes."""
    try:
        return repo.save_bytes(root,path,data,maximum)
    except FileExistsError:
        path=repo.local(root,path)
        if read(path,maximum)!=data:
            raise ValueError('Immutable publication archive differs') from None
        return path


def native(command,value,*,root=ROOT,arguments=()):
    executable=Path(root)/'target/debug/gen-update-tool'
    if not executable.is_file(): raise ValueError('Build gen-update-tool before preparing releases')
    response=subprocess.run([str(executable),command,*arguments],input=json.dumps(value).encode(),
        capture_output=True,timeout=15,check=False)
    if response.returncode or len(response.stdout)>16384:
        raise ValueError('Native system-release contract rejected the input')
    return json.loads(response.stdout)


def register(provenance,sequence,*,root=ROOT):
    provenance=repo.local(root,provenance)
    build=repo.object_at(root,provenance,16384)
    if (build.get('schema')!=1 or build.get('kind')!='ogen-release-build' or build.get('scope')!='target'
            or build.get('device') not in ('qemu-virt','qemu-x86-64-uefi')):
        raise ValueError('Only a registered target build can enter the global release library; legacy unit images stay private')
    image=repo.verify_reference(root,build['image'],repo.IMAGE_LIMIT)
    metadata=repo.object_at(root,image.with_suffix('.json'),16384)
    if (metadata.get('device')!=build['device'] or metadata.get('variant')!=build['variant']
            or metadata.get('sha256')!=build['image']['sha256'] or metadata.get('bsp_sha256')!=build['bsp_sha256']
            or metadata.get('os_version')!=build['os_version']):
        raise ValueError('Build provenance does not match the image metadata')
    if metadata.get('features'):
        raise ValueError('Qualification/probe builds are not public system releases')
    expected={'qemu-virt':('aarch64-unknown-none','elf64-aarch64',183),
              'qemu-x86-64-uefi':('x86_64-unknown-none','elf64-x86_64',62)}[build['device']]
    with image.open('rb') as source:header=source.read(64)
    if (metadata.get('target')!=expected[0] or metadata.get('format')!=expected[1]
            or len(header)!=64 or header[:7]!=b'\x7fELF\x02\x01\x01'
            or struct.unpack_from('<HH',header,16)!=(2,expected[2])):
        raise ValueError('System release ISA/format differs from its actual ELF and selected target')
    return _register(build,metadata,image,sequence,root=root)


def register_pc_bundle(path,sequence,*,root=ROOT,efi_certificate=None,efi_pin=None):
    """Register the complete transport payload; TUF signs these exact bytes.

    Kernel provenance remains embedded and separately archived. No EFI hash is
    put into firmware_sha256, whose existing firmware-compatibility meaning is
    preserved. PC candidate/stable admission remains closed below.
    """
    from . import pc_bundle
    from .recipe import resolve_recipe
    path=repo.local(root,path)
    _payload,entries=pc_bundle.unpack(path)
    manifest=pc_bundle.object_bytes(entries['manifest.json'],32768)
    display=manifest.get('display',{})
    recipe=resolve_recipe('qemu-x86-64-uefi','default',f'{display.get("width")}x{display.get("height")}','desktop')
    report=pc_bundle.inspect(path,recipe,efi_certificate=efi_certificate,efi_pin=efi_pin)
    metadata,source=report['metadata'],report['provenance']
    reference=repo.reference(root,path,repo.IMAGE_LIMIT)
    build={**source,'kind':'ogen-pc-bundle-build','image':reference,'kernel_build':source}
    metadata={**metadata,'schema':3,'format':'pc-uefi-bundle-v1','sha256':reference['sha256']}
    return _register(build,metadata,path,sequence,root=root)


def _register(build,metadata,image,sequence,*,root):
    release=native('validate-release',{'schema':1,'os_version':build['os_version'],'sequence':sequence,
        'device':build['device'],'variant':build['variant'],'architecture':'x86_64' if build['device']=='qemu-x86-64-uefi' else 'aarch64',
        'bsp_revision':build['bsp_sha256'],'source_sha256':build['source_sha256'],
        'configuration_sha256':build['configuration_sha256'],'toolchain_sha256':build['toolchain_sha256'],
        'firmware_sha256':[],'data_schema':1,'rollback_data_schema':1,'provisioning_abi':build['provisioning_abi'],
        'scope':'target'},root=root)
    descriptor={'release':release,'sha256':build['image']['sha256'],'bytes':build['image']['bytes']}
    digest=repo.identity(descriptor);base=Path(root)/'state/releases'
    with repo.locked(root,base/'.publish.lock'):
        entries=repo.bounded_entries(root,base,'*/release.json',MAX_RELEASES)
        for prior in entries:
            record=channels.record(root,prior);other=record['descriptor']['release']
            if (other['device'],other['variant'],other['os_version'])==(release['device'],release['variant'],release['os_version']):
                if record['id']!=digest:raise ValueError('Published target/version is immutable')
                return prior
            if ((other['device'],other['variant'])==(release['device'],release['variant'])
                    and other['sequence']==release['sequence']):
                raise ValueError('A target release sequence cannot identify two versions')
        if len(entries)>=MAX_RELEASES:raise ValueError('Release library capacity exhausted')
        blob=lab_images.store_blob(root,image,descriptor['sha256'])
        archived_provenance=archive(root,base/digest/'provenance.json',repo.encoded(build))
        archived_metadata=archive(root,base/digest/'image-metadata.json',repo.encoded(metadata))
        return repo.save(root,base/digest/'release.json',{'schema':1,'kind':'ogen-system-release',
            'id':digest,'descriptor':descriptor,'blob':str(blob.relative_to(Path(root).resolve())),
            'provenance':repo.reference(root,archived_provenance),'metadata':repo.reference(root,archived_metadata),
            'created_at':datetime.now(timezone.utc).isoformat(),
            'initial_channel':'experimental','deployment_authorized':False})


def inspect(path,*,root=ROOT):
    record=channels.record(root,path)
    repo.verify_reference(root,record['provenance'])
    repo.verify_reference(root,record['metadata'])
    blob=repo.local(root,record['blob'])
    observed=repo.reference(root,blob,repo.IMAGE_LIMIT)
    if observed['sha256']!=record['descriptor']['sha256'] or observed['bytes']!=record['descriptor']['bytes']:
        raise ValueError('Release artifact changed')
    return record


def promote(path,channel,bundle,root_file,pin,*,root=ROOT):
    if channel not in CHANNELS:raise ValueError('Unknown release channel')
    path=repo.local(root,path);record=inspect(path,root=root);release=record['descriptor']['release']
    if release['device']=='qemu-x86-64-uefi' and channel in ('candidate','stable'):
        # The current PC adapter has only a disposable VM signing authority.
        # JSON flags, an observed SecureBoot fixture or a signed kernel ELF do
        # not implement publication of a production EFI chain/bundle.
        raise ValueError('PC production EFI bundle does not grant physical admission: production signing/boot/update qualification remains unavailable; candidate/stable promotion is unavailable')
    expected=f'{channel}/{release["device"]}/{release["variant"]}'
    envelope=repo.object_at(root,bundle,512*1024)
    if envelope.get('target')!=expected:raise ValueError('Signed target must bind the selected channel and BSP')
    events=path.parent/'promotions'
    # One owner across releases: per-release locks allow concurrent promotions
    # to lose a channel checkpoint or accept a previously published old image.
    with repo.locked(root,Path(root)/'state/releases/.publish.lock'):
        history=channels.history(root,release['device'],release['variant'])
        own_history=[item for item in history if item['record']['id']==record['id']]
        previous_channel={'candidate':'experimental','stable':'candidate'}.get(channel)
        if previous_channel and not any(item['event']['channel']==previous_channel for item in own_history):
            raise ValueError('Promotion requires the prior signed channel of this exact artifact')
        if history and pin!=history[0]['event']['pinned_root_sha256']:
            raise ValueError('Target publication cannot replace its pinned trust root')
        head=channels.head(history,channel)
        if head is not None:channels.release_follows(head['record'],record)
        prior=head['event']['checkpoint'] if head else channels.EMPTY_CHECKPOINT.copy()
        envelope={**envelope,'checkpoint':prior}
        checked=native('verify-bundle',envelope,root=root,arguments=(str(repo.local(root,root_file)),repo.checksum(pin)))
        channels.follows(prior,checked['checkpoint'])
        if any(checked[key]!=record['descriptor'][key] for key in ('release','sha256','bytes')):
            raise ValueError('Signed promotion differs from the immutable artifact')
        # Revalidating later advances the observed clock, not the publication.
        versions={name:value for name,value in checked['checkpoint'].items() if name!='observed_time'}
        key=repo.identity({'channel':channel,'release':record['id'],'checkpoint':versions})
        completed=events/(key+'.json')
        if completed.exists():
            return completed
        if len(own_history)>=channels.MAX_PROMOTIONS:raise ValueError('Promotion history budget exhausted')
        evidence=path.parent/'publication'/repo.identity(envelope)
        saved_bundle=archive(root,evidence/'bundle.json',repo.encoded(envelope),512*1024)
        root_bytes=read(repo.local(root,root_file),128*1024)
        import hashlib
        if hashlib.sha256(root_bytes).hexdigest()!=pin:
            raise ValueError('Pinned root changed during publication')
        saved_root=archive(root,evidence/'root.json',root_bytes,128*1024)
        value={'schema':1,'channel':channel,'release':record['id'],
               'metadata':repo.reference(root,saved_bundle,512*1024),'root':repo.reference(root,saved_root,128*1024),
               'pinned_root_sha256':pin,
               'checkpoint':checked['checkpoint'],'promoted_at':datetime.now(timezone.utc).isoformat(),
               'hardware_qualified':False,'deployment_authorized':False}
        return repo.save(root,completed,value)


def arguments(parser):
    commands=parser.add_subparsers(dest='release_action',required=True)
    create=commands.add_parser('register')
    source=create.add_mutually_exclusive_group(required=True)
    source.add_argument('--provenance',type=Path)
    source.add_argument('--pc-bundle',type=Path)
    create.add_argument('--efi-certificate',type=Path)
    create.add_argument('--efi-pin')
    create.add_argument('--sequence',required=True,type=int)
    inspect_parser=commands.add_parser('inspect');inspect_parser.add_argument('--release',required=True,type=Path)
    channel_parser=commands.add_parser('channels')
    channel_parser.add_argument('--device',required=True)
    channel_parser.add_argument('--variant',required=True)
    promotion=commands.add_parser('promote');promotion.add_argument('--release',required=True,type=Path)
    promotion.add_argument('--channel',choices=CHANNELS,required=True);promotion.add_argument('--bundle',required=True,type=Path)
    promotion.add_argument('--root',required=True,type=Path);promotion.add_argument('--pin',required=True)


def run(args):
    if args.release_action=='register':
        print(register_pc_bundle(args.pc_bundle,args.sequence,efi_certificate=args.efi_certificate,efi_pin=args.efi_pin) if args.pc_bundle else register(args.provenance,args.sequence))
    elif args.release_action=='inspect':print(json.dumps(inspect(args.release),indent=2))
    elif args.release_action=='channels':print(json.dumps(channels.projection(ROOT,args.device,args.variant),indent=2))
    else:print(promote(args.release,args.channel,args.bundle,args.root,args.pin))
