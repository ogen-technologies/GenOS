"""Content-addressed OS/diagnostic image library; never a deployment engine.

One immutable blob per digest. Manifests remain separated by BSP, variant and
unit scope. A historical success or an archived candidate never grants flash.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import tempfile

from .catalog import ROOT, identifier
from . import lab_repository as repo

MAX_ENTRIES = 256
MAX_BLOBS = 512
MAX_BLOB_BYTES = 4 * 1024**3
MIN_FREE_BYTES = 256 * 1024**2


def manifest_directory(root, device):
    return Path(root)/'state/devices'/identifier(device)/'images/manifests'


def store_blob(root, source, expected):
    """Copy once, never hard-link mutable build caches into the image library."""
    source = repo.local(root, source)
    expected = repo.checksum(expected)
    folder = repo.directory(root, Path(root)/'state/image-library/blobs')
    target = folder/expected
    with repo.locked(root, folder.parent/'.publish.lock'):
        if target.exists():
            if repo.digest(repo.local(root,target),repo.IMAGE_LIMIT)!=expected:
                raise ValueError('Corrupted image library blob')
            return target
        size=source.stat().st_size
        if not 0<size<=repo.IMAGE_LIMIT:
            raise ValueError('Image exceeds the library file budget')
        entries=repo.bounded_entries(root,folder,'*',MAX_BLOBS)
        if (len(entries)>=MAX_BLOBS or sum(p.stat().st_size for p in entries)+size>MAX_BLOB_BYTES
                or shutil.disk_usage(folder).free<size+MIN_FREE_BYTES):
            raise ValueError('Image library disk budget exhausted; no automatic deletion')
        fd=os.open(source,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        staged=None
        try:
            with os.fdopen(fd,'rb') as stream:
                before=os.fstat(stream.fileno())
                if not stat.S_ISREG(before.st_mode) or before.st_size!=size:
                    raise ValueError('Image changed before archival')
                out,staged=tempfile.mkstemp(prefix='.image-',dir=folder.parent)
                checksum=hashlib.sha256();count=0
                with os.fdopen(out,'wb') as output:
                    while data:=stream.read(65536):
                        count+=len(data)
                        if count>size:raise ValueError('Image grew while archiving')
                        checksum.update(data);output.write(data)
                    output.flush();os.fsync(output.fileno())
                after=os.fstat(stream.fileno())
                fields=lambda st:(st.st_size,st.st_mtime_ns,st.st_ctime_ns)
                if count!=size or fields(before)!=fields(after) or checksum.hexdigest()!=expected:
                    raise ValueError('Image bytes differ from their verified source')
                os.chmod(staged,0o400)
                os.link(staged,target);repo.sync_directory(folder)
        finally:
            if staged is not None:Path(staged).unlink(missing_ok=True)
    return target


def register(root, descriptor):
    required={'device','variant','purpose','unit_sha256','image','metadata','source','os_version'}
    if not isinstance(descriptor,dict) or set(descriptor)!=required:
        raise ValueError('A registered image description is required')
    device=identifier(descriptor['device']);identifier(descriptor['variant'])
    if descriptor['purpose'] not in ('os-build','diagnostic','reserved-rollback'):
        raise ValueError('Only built OS images or explicit diagnostics can be archived')
    unit=descriptor['unit_sha256']
    if unit is not None:repo.checksum(unit)
    if descriptor['purpose']!='os-build' and unit is None:
        raise ValueError('Physical diagnostic images must retain their unit binding')
    image=repo.verify_reference(root,descriptor['image'],repo.IMAGE_LIMIT)
    repo.verify_reference(root,descriptor['source'])
    if not isinstance(descriptor['metadata'],dict) or descriptor['metadata'].get('sha256')!=descriptor['image']['sha256']:
        raise ValueError('Image metadata does not bind its bytes')
    if descriptor['os_version'] is not None and (not isinstance(descriptor['os_version'],str)
            or len(descriptor['os_version'])>64):
        raise ValueError('Invalid OS version')
    payload={**descriptor,'scope':'unit' if unit else 'board',
             'deployment_authorized':False,'hardware_qualified':False}
    key=repo.identity(payload)
    folder=manifest_directory(root,device)
    with repo.locked(root,folder.parent/'.index.lock'):
        path=folder/(key+'.json')
        if path.exists():
            verify(root,device,key)
            return path
        if len(repo.bounded_entries(root,folder,'*.json',MAX_ENTRIES))>=MAX_ENTRIES:
            raise ValueError('Image manifest budget exhausted')
        blob=store_blob(root,image,descriptor['image']['sha256'])
        record={'schema':1,'kind':'ogen-image-library-entry','id':key,'descriptor':payload,
                'blob':str(blob.relative_to(Path(root).resolve())),
                'archived_at':datetime.now(timezone.utc).isoformat()}
        repo.save(root,path,record)
    return path


def read_entry(root, device, key):
    repo.checksum(key)
    record=repo.object_at(root,manifest_directory(root,device)/(key+'.json'))
    d=record.get('descriptor',{})
    required={'device','variant','purpose','unit_sha256','image','metadata','source','os_version',
              'scope','deployment_authorized','hardware_qualified'}
    if not isinstance(d,dict) or set(d)!=required or not isinstance(d['image'],dict):
        raise ValueError('Malformed image description')
    if (record.get('schema')!=1 or record.get('kind')!='ogen-image-library-entry'
            or record.get('id')!=key or repo.identity(d)!=key or d.get('device')!=device
            or d.get('deployment_authorized')is not False or d.get('hardware_qualified')is not False
            or record.get('blob')!='state/image-library/blobs/'+repo.checksum(d['image'].get('sha256'))):
        raise ValueError('Invalid image library manifest')
    identifier(d.get('variant'))
    if (d.get('purpose') not in ('os-build','diagnostic','reserved-rollback')
            or not isinstance(d.get('metadata'),dict)
            or d['metadata'].get('sha256')!=d['image']['sha256']
            or type(d['image'].get('bytes'))is not int or not 0<d['image']['bytes']<=repo.IMAGE_LIMIT
            or d.get('scope')!=('unit' if d.get('unit_sha256') else 'board')):
        raise ValueError('Invalid scoped image description')
    if d.get('unit_sha256') is not None:repo.checksum(d['unit_sha256'])
    elif d['purpose']!='os-build':raise ValueError('Physical diagnostic lost its unit scope')
    return record


def verify(root,device,key,*,unit=None):
    record=read_entry(root,device,key);d=record['descriptor']
    if d['unit_sha256'] is not None and unit is not None and d['unit_sha256']!=repo.checksum(unit):
        raise ValueError('Image is restricted to another physical unit')
    blob=repo.local(root,record['blob'])
    if (blob.stat().st_size!=d['image']['bytes']
            or repo.digest(blob,repo.IMAGE_LIMIT)!=d['image']['sha256']):
        raise ValueError('Archived image is missing or corrupted')
    # Verify archival integrity independently of a mutable build tree/journal.
    return {**record,'integrity_verified':True,'deployment_authorized':False}


def listing(root,device,unit=None):
    if unit is not None:repo.checksum(unit)
    grouped={}
    for path in repo.bounded_entries(root,manifest_directory(root,device),'*.json',MAX_ENTRIES):
        record=read_entry(root,device,path.stem);d=record['descriptor']
        if unit and d['unit_sha256'] not in (None,unit):continue
        row={'id':record['id'],'variant':d['variant'],'purpose':d['purpose'],
                     'scope':d['scope'],'os_version':d['os_version'],'bytes':d['image']['bytes'],
                     'image_sha256':d['image']['sha256'],'archived_at':record['archived_at'],
                     'integrity_verified':False,'deployment_authorized':False}
        key=(d['variant'],d['purpose'],d['unit_sha256'],d['os_version'],d['image']['sha256'])
        prior=grouped.get(key)
        sources=[record['id'],*(prior['related_manifests'] if prior else [])]
        if prior and (prior['archived_at'],prior['id'])>(row['archived_at'],row['id']):row=prior
        grouped[key]={**row,'related_manifests':sorted(sources)}
    return sorted(grouped.values(),key=lambda r:(r['archived_at'],r['id']),reverse=True)


def build_source(args):
    from .recipe import resolve_recipe
    from .artifacts import verify_image
    recipe=resolve_recipe(args.device,args.variant,args.screen,args.layout,args.features)
    image=repo.local(ROOT,args.image or recipe.image)
    metadata=verify_image(image,recipe)
    return {'device':recipe.device.id,'variant':recipe.variant.name,'purpose':'os-build',
            'unit_sha256':None,'image':repo.reference(ROOT,image,repo.IMAGE_LIMIT),
            'metadata':metadata,'source':repo.reference(ROOT,image.with_suffix('.json')),
            'os_version':recipe.os_version}


def arguments(parser):
    parser.add_argument('image_action',choices=('add-build','add-probe','list','verify'))
    parser.add_argument('--device',required=True)
    parser.add_argument('--image',type=Path);parser.add_argument('--plan',type=Path)
    parser.add_argument('--id');parser.add_argument('--unit')
    parser.add_argument('--variant');parser.add_argument('--screen')
    parser.add_argument('--layout',choices=('adaptive','classic'),default='adaptive')
    parser.add_argument('--features',nargs='*',default=[])


def run(args):
    identifier(args.device)
    if args.image_action=='list':result=listing(ROOT,args.device,args.unit)
    elif args.image_action=='verify':result=verify(ROOT,args.device,args.id,unit=args.unit)
    elif args.image_action=='add-build':result={'manifest':str(register(ROOT,build_source(args)))}
    else:
        from .lab_adapters import ADAPTERS
        adapter=ADAPTERS.get(args.device)
        if not adapter or not adapter.campaign_inspector or not args.plan:
            raise ValueError('A reviewed candidate adapter and explicit plan are required')
        result=adapter.campaign_inspector({'plan':str(repo.local(ROOT,args.plan)),'unit':args.unit},ROOT)
        result={'manifest':str(register(ROOT,result['candidate']['library_source']))}
    print(json.dumps(result,indent=2,ensure_ascii=False))
    return result
