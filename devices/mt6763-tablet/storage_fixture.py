"""Private disposable file extents for a bounded native write experiment.

The installed OS allocates its own file; OGEN never edits ext4 metadata.
Only two sectors of that file may be written. This grants no OS volume.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import struct
import subprocess
import zlib

import port
import storage_reference
from device_support import lab, lab_fixture
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.discovery.transports import bounded
from device_support.inspection import connect, checked_shell
from device_support.operation import exclusive_usb
from device_support.recovery_trial import root_normal

KIND='ogen-native-write-fixture'
REMOTE='/data/local/tmp/ogen-device-lab'


def save(path,value):
    path=Path(path);temporary=path.with_suffix('.pending')
    with temporary.open('x') as out:
        temporary.chmod(0o600);json.dump(value,out,indent=2);out.write('\n');out.flush();os.fsync(out.fileno())
    temporary.replace(path)
    fd=os.open(path.parent,os.O_RDONLY|os.O_DIRECTORY)
    try:os.fsync(fd)
    finally:os.close(fd)


def cache_partition(reference_dir):
    reference_dir=Path(reference_dir)
    ref=json.loads(read(reference_dir/'reference.json',16384))
    storage_reference.validate(ref,ref['unit_selector_sha256'])
    header=storage_reference.header(read(reference_dir/'primary-header.bin',512),ref['sectors'],1)
    data=read(reference_dir/'primary-array.bin',65536)
    if zlib.crc32(data[:header['count']*header['entry_size']])!=header['crc32']:
        raise ValueError('Reference partition array changed')
    found=[]
    for index in range(header['count']):
        entry=data[index*header['entry_size']:(index+1)*header['entry_size']]
        if not any(entry[:16]):continue
        if entry[56:128].decode('utf-16-le').rstrip('\0')=='cache':
            first,last=struct.unpack_from('<QQ',entry,32)
            found.append({'index':index+1,'first':first,'sectors':last-first+1,'guid':entry[16:32].hex()})
    if len(found)!=1 or header['entry_size']!=128:raise ValueError('Exact GPT cache reference required for this fixture provider')
    return ref,found[0]


def stage_agent(adb,*,volume=False):
    executable,digest=lab_fixture.build(volume=volume);remote=REMOTE+'/fixture-'+digest
    checked_shell(adb, 'test ! -L '+REMOTE+' && (test -d '+REMOTE+' || mkdir -m 700 '+REMOTE+') && '
                  'test "$(stat -c \'%u:%a\' '+REMOTE+')" = 0:700')
    present=checked_shell(adb,'if test -e '+remote+'; then sha256sum '+remote+'; else printf absent; fi')
    if present=='absent':
        result=subprocess.run([*adb.prefix,'push',str(executable),remote],capture_output=True,timeout=20)
        if result.returncode:raise RuntimeError('Fixture helper transfer failed')
    actual=checked_shell(adb,'test ! -L '+remote+' && sha256sum '+remote)
    if actual.split()[0]!=digest:raise ValueError('Fixture helper readback differs from the locally built executable')
    checked_shell(adb,'chmod 500 '+remote)
    return remote,digest


def invoke(adb,manifest,action):
    helper=manifest['helper'];token=manifest['token']
    if not re.fullmatch(REMOTE+r'/fixture-[a-f0-9]{64}',helper) or action not in ('c','i','r'):
        raise ValueError('Unknown registered fixture operation')
    lab_fixture.initial(token)
    actual=checked_shell(adb,'test ! -L '+helper+' && sha256sum '+helper)
    if actual.split()[0]!=manifest['helper_sha256']:raise ValueError('Fixture helper changed before execution')
    reply=bounded([*adb.prefix,'shell','-T',helper,action,token],maximum=129,seconds=20)
    value=lab_fixture.decode(reply['data'],token,removed=action=='r')
    if reply['status']!='ok':raise RuntimeError('Fixture helper did not finish successfully')
    return value


def data_read(adb,command,size):
    result=bounded([*adb.prefix,'shell','-T',command],maximum=size+1,seconds=15)
    if result['status']!='ok' or len(result['data'])!=size:raise ValueError('Fixture readback incomplete')
    return result['data']


def validate(manifest,serial):
    return validate_unit(manifest,hashlib.sha256(serial.encode()).hexdigest())


def validate_unit(manifest,unit):
    if (not isinstance(manifest,dict) or manifest.get('kind')!=KIND or manifest.get('device')!='mt6763-tablet'
        or manifest.get('unit_selector_sha256')!=unit
        or manifest.get('cleanup_pending') is not True or manifest.get('phase')!='prepared'):
        raise ValueError('Fresh, selected-unit write fixture required')
    lab_fixture.initial(manifest['token'])
    mapping=manifest['mapping'];part=manifest['partition'];reference=manifest['reference']
    storage_reference.validate(reference,manifest['unit_selector_sha256'])
    if (type(manifest['rca'])is not int or not 1<=manifest['rca']<=65535 or not 1<=part['index']<=128
        or mapping['physical']%4096 or mapping['extent_bytes']!=lab_fixture.SIZE
        or not 34<=part['first']<part['first']+part['sectors']<reference['sectors']-32
        or not 4096<=mapping['physical']<=part['sectors']*512-lab_fixture.SIZE
        or len(bytes.fromhex(part['guid']))!=16 or not any(bytes.fromhex(part['guid']))):
        raise ValueError('Fixture extent outside the reference partition')
    if manifest['file_lba']!=part['first']+mapping['physical']//512:
        raise ValueError('Fixture sector address changed')
    if manifest['write_lba']!=manifest['file_lba']+lab_fixture.OFFSET//512:
        raise ValueError('Fixture write offset changed')
    payload=encode(manifest)
    if hashlib.sha256(payload).hexdigest()!=manifest['payload_sha256']:
        raise ValueError('Fixture manifest differs from its immutable native payload')
    return manifest


def encode(m):
    raw=bytearray(104);raw[:8]=b'OGFIXP01';part=m['partition']
    struct.pack_into('<4Q4I',raw,8,m['reference']['sectors'],part['first'],part['sectors'],m['file_lba'],
                     lab_fixture.SIZE//512,lab_fixture.OFFSET//512,m['rca'],m['reference']['table_crc32'][0])
    data=lab_fixture.initial(m['token'])
    struct.pack_into('<2I',raw,56,*[zlib.crc32(data[at:at+512]) for at in (lab_fixture.OFFSET,lab_fixture.OFFSET+512)])
    raw[64:80]=bytes.fromhex(m['token']);raw[80:96]=bytes.fromhex(part['guid'])
    struct.pack_into('<I',raw,96,part['index']);struct.pack_into('<I',raw,100,zlib.crc32(raw[:100]))
    return bytes(raw)


def verify(adb,m,*,after_reset=False):
    mapping=invoke(adb,m,'i')
    if mapping!=m['mapping']:raise ValueError('Fixture inode, extent or attributes changed')
    part=m['partition'];index=part['index'];name='mmcblk0p'+str(index)
    expected=f"{part['first']}\n{part['sectors']}\n{os.major(mapping['device_number'])}:{os.minor(mapping['device_number'])}"
    got=checked_shell(adb,f'cat /sys/class/block/{name}/start /sys/class/block/{name}/size /sys/class/block/{name}/dev')
    if got!=expected or checked_shell(adb,'readlink -f /dev/block/by-name/cache')!='/dev/block/'+name:
        raise ValueError('Mapped filesystem does not match the selected reference partition')
    expected_data=lab_fixture.expected_after_reset(m['token']) if after_reset else lab_fixture.initial(m['token'])
    path='/cache/ogen-device-lab/'+m['token']+'.bin'
    file=data_read(adb,'head -c '+str(lab_fixture.SIZE+1)+' '+path,lab_fixture.SIZE)
    raw=data_read(adb,f"dd if=/dev/block/mmcblk0 bs=512 skip={m['file_lba']} count={lab_fixture.SIZE//512} 2>/dev/null",lab_fixture.SIZE)
    return {'extent_unchanged':True,'file_matches_expected':file==expected_data,
            'raw_matches_expected':raw==expected_data,'file_matches_raw':file==raw,
            'guard_bytes_verified':raw[:lab_fixture.OFFSET]==expected_data[:lab_fixture.OFFSET]
                and raw[lab_fixture.OFFSET+1024:]==expected_data[lab_fixture.OFFSET+1024:],
            'readback_sha256':hashlib.sha256(raw).hexdigest()}


@exclusive_usb(root=lambda:port.ROOT)
def prepare(serial,directory,reference_dir):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore();lab.host_tools()
    reference,partition=cache_partition(reference_dir)
    storage_reference.validate(reference,hashlib.sha256(serial.encode()).hexdigest())
    adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial))
    directory=Path(directory);directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    remote,digest=stage_agent(adb)
    m={'schema':1,'kind':KIND,'device':'mt6763-tablet','token':secrets.token_hex(16),
       'unit_selector_sha256':reference['unit_selector_sha256'],'helper':remote,'helper_sha256':digest,
       'reference':reference,'partition':partition,'cleanup_pending':True,'phase':'allocating'}
    manifest=directory/'manifest.json';save(manifest,m)
    try:m['mapping']=invoke(adb,m,'c')
    except BaseException:
        path='/cache/ogen-device-lab/'+m['token']+'.bin'
        absent=checked_shell(adb,'if test -e '+path+' || test -L '+path+'; then printf present; else printf absent; fi')=='absent'
        m['phase']='allocation-failed';m['cleanup_pending']=not absent;save(manifest,m)
        raise
    save(manifest,m)
    try:
        cards=checked_shell(adb,'ls -d /sys/bus/mmc/devices/mmc0:*').splitlines()
        if len(cards)!=1 or not re.fullmatch('/sys/bus/mmc/devices/mmc0:[0-9a-f]{4}',cards[0]):
            raise ValueError('A single observed MMC relative address required')
        m['rca']=int(cards[0].rsplit(':',1)[1],16)
        m['file_lba']=partition['first']+m['mapping']['physical']//512
        m['write_lba']=m['file_lba']+lab_fixture.OFFSET//512
        m['payload_sha256']=hashlib.sha256(encode(m)).hexdigest();m['phase']='prepared'
        validate(m,serial)
        observed=verify(adb,m)
        if not all(observed[key] for key in ('extent_unchanged','file_matches_expected','raw_matches_expected','file_matches_raw','guard_bytes_verified')):
            raise ValueError('Fresh disposable file differs from its actual raw sectors')
        m['preflight']=observed;save(manifest,m)
        payload=directory/'payload.bin'
        with payload.open('xb') as out:payload.chmod(0o600);out.write(encode(m))
    except BaseException:
        invoke(adb,m,'r');m['cleanup_pending']=False;m['phase']='aborted-and-removed';save(manifest,m)
        raise
    return manifest


@exclusive_usb(root=lambda:port.ROOT)
def finish(serial,manifest_path,*,after_reset=True):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore();m=json.loads(read(manifest_path,65536))
    if (m.get('kind')==KIND and m.get('unit_selector_sha256')==hashlib.sha256(serial.encode()).hexdigest()
        and m.get('cleanup_pending') is False and m.get('phase')=='removed'):
        return m.get('postflight')
    validate(m,serial)
    lab.host_tools();adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial))
    # Always remove this exact owned inode, even if the experiment failed its
    # expected byte pattern. Never repair a raw sector from the installed OS.
    observed=None
    try:observed=verify(adb,m,after_reset=after_reset)
    finally:
        if invoke(adb,m,'i')!=m['mapping']:raise ValueError('Refusing to remove a substituted fixture')
        invoke(adb,m,'r');m['cleanup_pending']=False;m['phase']='removed';m['postflight']=observed
        save(manifest_path,m)
    return observed


def finalize(serial,journal_path):
    """Resumeable after the ordinary recovery-restoration workflow completed."""
    from device_support.recovery_trial import Journal,recovery_anchor
    from lab_result import analyze
    state=analyze(journal_path)
    if not state['restoration_verified']:raise ValueError('Originals must be restored before fixture cleanup')
    requested=Journal.open(journal_path,'mt6763-tablet',serial)
    anchor,_=recovery_anchor(requested);journal=Journal.open(anchor,'mt6763-tablet',serial)
    m=journal.data.get('storage_write_fixture');validate(m,serial)
    path=Path(journal.data['storage_write_fixture_path']).resolve()
    if not path.is_relative_to((port.ROOT/'state/device-lab').resolve()) or path.name!='manifest.json':
        raise ValueError('Write fixture cleanup requires its private laboratory manifest')
    current=json.loads(read(path,65536))
    if current.get('payload_sha256')!=m['payload_sha256'] or current.get('mapping')!=m['mapping']:
        raise ValueError('Cleanup manifest differs from the trial inode and scope')
    result=finish(serial,path)
    journal.event(journal.data['phase'],storage_write_postflight=result,storage_write_fixture_removed=True)
    print('WRITE_FIXTURE_REMOVED — reset marker and guard comparison recorded',flush=True)
    return result


if __name__=='__main__':
    import argparse
    parser=argparse.ArgumentParser(description='Finalize only a journal-bound disposable file after verified stock restoration')
    parser.add_argument('--serial',required=True)
    source=parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--journal',type=Path);source.add_argument('--manifest',type=Path,help='remove an allocated preparation before any native trial')
    args=parser.parse_args()
    try:
        if args.journal:finalize(args.serial,args.journal)
        else:finish(args.serial,args.manifest,after_reset=False)
    except (ValueError,OSError,RuntimeError,subprocess.SubprocessError) as e:parser.exit(2,str(e).replace(args.serial,'[selected-device]')+'\n')
