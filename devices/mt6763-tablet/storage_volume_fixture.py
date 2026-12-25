"""One checked factory boot over an immutable nonce file, never a partition.

The installed filesystem allocates the entire extent. Both guards, the full
formatted preimage, mapping and inode are checked before boot and after reset.
"""
import hashlib
import json
from pathlib import Path
import re
import secrets
import subprocess
import os
import port
import storage_fixture as files
import storage_reference
from device_support import lab,lab_fixture,lab_volume
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.inspection import connect,checked_shell
from device_support.operation import exclusive_usb
from device_support.recovery_trial import root_normal

KIND='ogen-native-encrypted-volume-fixture'


def invoke(adb,m,action,*,input_data=None):
    helper=m['helper'];token=m['token']
    if not re.fullmatch(files.REMOTE+r'/fixture-[a-f0-9]{64}',helper) or action not in ('c','i','r'):
        raise ValueError('Unknown factory volume operation')
    lab_volume.guard(token,0,1)
    if (action=='c') != (input_data is not None) or (input_data is not None and len(input_data)!=lab_volume.FILE_BYTES):
        raise ValueError('Factory create accepts exactly one guarded volume')
    if checked_shell(adb,'test ! -L '+helper+' && sha256sum '+helper).split()[0]!=m['helper_sha256']:
        raise ValueError('Registered factory volume helper changed')
    # The hash-checked helper emits one fixed 128-byte packet. Its input is
    # streamed into its newly-created nonce file; no shell interpolation.
    result=subprocess.run([*adb.prefix,'shell','-T',helper,action,token],input=input_data or b'',capture_output=True,timeout=30)
    reply=lab_fixture.decode(result.stdout,token,removed=action=='r',volume=True)
    if result.returncode:raise ValueError('Factory volume helper failed')
    return reply


def validate_unit(m,unit):
    if (not isinstance(m,dict) or m.get('kind')!=KIND or m.get('device')!='mt6763-tablet'
        or m.get('unit_selector_sha256')!=unit or m.get('phase')!='prepared' or m.get('cleanup_pending') is not True):
        raise ValueError('Fresh selected-unit volume fixture required')
    storage_reference.validate(m['reference'],unit)
    mapping=m['mapping'];part=m['partition']
    if (mapping['extent_bytes']!=lab_volume.FILE_BYTES or mapping['physical']%4096
        or not 4096<=mapping['physical']<=part['sectors']*512-lab_volume.FILE_BYTES
        or m['file_lba']!=part['first']+mapping['physical']//512):raise ValueError('Factory extent changed')
    payload=lab_volume.encode(m)
    if hashlib.sha256(payload).hexdigest()!=m['payload_sha256']:raise ValueError('Factory plan no longer matches its native payload')
    return m


def verify(adb,m,*,after_reset=False,output=None):
    if invoke(adb,m,'i')!=m['mapping']:raise ValueError('Factory file inode, mapping or flags changed')
    part=m['partition'];name='mmcblk0p'+str(part['index']);mapping=m['mapping']
    expected=f"{part['first']}\n{part['sectors']}\n{os.major(mapping['device_number'])}:{os.minor(mapping['device_number'])}"
    if (checked_shell(adb,f'cat /sys/class/block/{name}/start /sys/class/block/{name}/size /sys/class/block/{name}/dev')!=expected
        or checked_shell(adb,'readlink -f /dev/block/by-name/cache')!='/dev/block/'+name):
        raise ValueError('Factory mapping does not match the selected GPT reference')
    path='/cache/ogen-device-lab/'+m['token']+'.bin'
    data=files.data_read(adb,'head -c '+str(lab_volume.FILE_BYTES+1)+' '+path,lab_volume.FILE_BYTES)
    raw=files.data_read(adb,f"dd if=/dev/block/mmcblk0 bs=512 skip={m['file_lba']} count={lab_volume.FILE_BYTES//512} 2>/dev/null",lab_volume.FILE_BYTES)
    if raw!=data:raise ValueError('File content differs from raw extent readback')
    if (raw[:4096]!=lab_volume.guard(m['token'],0,4096)
        or raw[-4096:]!=lab_volume.guard(m['token'],lab_volume.FILE_BYTES-4096,4096)):
        raise ValueError('Factory guard outside the volume changed')
    if after_reset:
        proof=lab_volume.verify_readback(lab_volume.build_tool(),raw,m['token'],output)
    else:
        if hashlib.sha3_256(raw[4096:-4096]).hexdigest()!=m['preimage_sha3_256']:
            raise ValueError('Formatted volume preimage changed')
        proof={'guard_bytes_verified':True,'preimage_verified':True}
    return {**proof,'extent_unchanged':True,'file_matches_raw':True}


@exclusive_usb(root=lambda:port.ROOT)
def prepare(serial,directory,reference_dir):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore();lab.host_tools()
    reference,partition=files.cache_partition(reference_dir)
    storage_reference.validate(reference,hashlib.sha256(serial.encode()).hexdigest())
    adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial))
    directory=Path(directory);directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    tool=lab_volume.build_tool();initial=directory/'initial-volume.bin';lab_volume.tool(tool,'format',initial)
    remote,digest=files.stage_agent(adb,volume=True)
    m={'schema':1,'kind':KIND,'device':'mt6763-tablet','token':secrets.token_hex(16),
       'unit_selector_sha256':reference['unit_selector_sha256'],'reference':reference,'partition':partition,
       'helper':remote,'helper_sha256':digest,'phase':'allocating','cleanup_pending':True,
       'preimage_sha3_256':hashlib.sha3_256(read(initial,lab_volume.VOLUME_BYTES)).hexdigest()}
    manifest=directory/'manifest.json';files.save(manifest,m)
    try:m['mapping']=invoke(adb,m,'c',input_data=lab_volume.image_bytes(initial,m['token']))
    except BaseException:
        path='/cache/ogen-device-lab/'+m['token']+'.bin'
        absent=checked_shell(adb,'if test -e '+path+' || test -L '+path+'; then printf present; else printf absent; fi')=='absent'
        m['cleanup_pending']=not absent;m['phase']='allocation-failed';files.save(manifest,m);raise
    files.save(manifest,m)
    try:
        cards=checked_shell(adb,'ls -d /sys/bus/mmc/devices/mmc0:*').splitlines()
        if len(cards)!=1 or not re.fullmatch('/sys/bus/mmc/devices/mmc0:[0-9a-f]{4}',cards[0]):raise ValueError('One observed MMC relative address required')
        m['rca']=int(cards[0].rsplit(':',1)[1],16);m['file_lba']=partition['first']+m['mapping']['physical']//512
        m['payload_sha256']=hashlib.sha256(lab_volume.encode(m)).hexdigest();m['phase']='prepared'
        validate_unit(m,reference['unit_selector_sha256']);m['preflight']=verify(adb,m);files.save(manifest,m)
        lab_volume.open_private(directory/'payload.bin',lab_volume.encode(m))
    except BaseException:
        invoke(adb,m,'r');m['cleanup_pending']=False;m['phase']='aborted-and-removed';files.save(manifest,m);raise
    return manifest


@exclusive_usb(root=lambda:port.ROOT)
def finish(serial,path,*,after_reset=True):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore();m=json.loads(read(path,65536));unit=hashlib.sha256(serial.encode()).hexdigest()
    if m.get('kind')==KIND and m.get('unit_selector_sha256')==unit and m.get('phase')=='removed' and m.get('cleanup_pending') is False:
        return m.get('postflight')
    validate_unit(m,unit);lab.host_tools()
    adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial));proof=None
    try:proof=verify(adb,m,after_reset=after_reset,output=Path(path).parent/'reset-volume.bin')
    finally:
        if invoke(adb,m,'i')!=m['mapping']:raise ValueError('Cannot remove a substituted factory inode')
        invoke(adb,m,'r');m['phase']='removed';m['cleanup_pending']=False;m['postflight']=proof;files.save(path,m)
    return proof


def finalize(serial,journal_path):
    from device_support.recovery_trial import Journal,recovery_anchor
    from lab_result import analyze
    state=analyze(journal_path)
    if not state['restoration_verified']:raise ValueError('Restore original boot/recovery before factory cleanup')
    requested=Journal.open(journal_path,'mt6763-tablet',serial);anchor,_=recovery_anchor(requested)
    journal=Journal.open(anchor,'mt6763-tablet',serial)
    m=journal.data.get('storage_volume_fixture');validate_unit(m,hashlib.sha256(serial.encode()).hexdigest())
    path=Path(journal.data['storage_volume_fixture_path']).resolve()
    if not path.is_relative_to((port.ROOT/'state/device-lab').resolve()) or path.name!='manifest.json':raise ValueError('Private factory manifest required')
    current=json.loads(read(path,65536))
    if current.get('payload_sha256')!=m['payload_sha256'] or current.get('mapping')!=m['mapping']:raise ValueError('Factory cleanup manifest substituted')
    proof=finish(serial,path)
    journal.event(journal.data['phase'],storage_volume_postflight=proof,storage_volume_fixture_removed=True)
    return proof


if __name__=='__main__':
    import argparse
    parser=argparse.ArgumentParser(description='Finalize only a guarded factory file after verified original restoration')
    parser.add_argument('--serial',required=True)
    source=parser.add_mutually_exclusive_group(required=True)
    source.add_argument('--journal',type=Path);source.add_argument('--manifest',type=Path,help='remove an abandoned preparation without a new native boot')
    args=parser.parse_args()
    try:
        if args.journal:finalize(args.serial,args.journal)
        else:finish(args.serial,args.manifest,after_reset=False)
    except (ValueError,OSError,RuntimeError) as error:parser.exit(2,str(error).replace(args.serial,'[selected-device]')+'\n')
