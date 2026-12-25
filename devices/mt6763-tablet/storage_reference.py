"""Bounded, read-only GPT reference capture for this board's native lab probe.

No native success is inferred from this installed-OS reference. It supplies an
independent comparison, and cannot add a command, MMIO address or write scope.
"""
import hashlib
import json
import re
import struct
import zlib
from pathlib import Path

import port
from device_support.catalog import load
from device_support.inspection import connect,checked_shell
from device_support.operation import exclusive_usb
from device_support.recovery_trial import root_normal
from device_support.discovery.transports import bounded

def header(data,capacity,expected):
    if len(data)!=512 or data[:8]!=b'EFI PART':raise ValueError('GPT reference header signature')
    revision,size,checksum,reserved=struct.unpack_from('<4I',data,8)
    if revision!=0x10000 or not 92<=size<=512 or reserved or any(data[92:]):raise ValueError('GPT reference header format')
    copy=bytearray(data[:size]);copy[16:20]=bytes(4)
    if zlib.crc32(copy)!=checksum:raise ValueError('GPT reference header checksum')
    current,alternate,first,last=struct.unpack_from('<4Q',data,24)
    lba,count,entry_size,crc=struct.unpack_from('<QIII',data,72)
    if capacity<68 or expected not in (1,capacity-1) or current!=expected or alternate!=(capacity-1 if expected==1 else 1):raise ValueError('GPT reference header addresses')
    if not 1<=count<=128 or entry_size not in (128,256,512) or not 34<=first<=last<capacity-1:raise ValueError('GPT reference bounds')
    blocks=(count*entry_size+511)//512
    if (expected==1 and not 2<=lba<=lba+blocks<=first) or (expected!=1 and not last<lba<=lba+blocks<=expected):raise ValueError('GPT reference array addresses')
    return {'first':first,'last':last,'entries_lba':lba,'count':count,'entry_size':entry_size,'crc32':crc,'blocks':blocks,'guid':data[56:72].hex()}

def validate(reference,unit):
    if (not isinstance(unit,str) or not re.fullmatch('[a-f0-9]{64}',unit)
        or not isinstance(reference,dict) or reference.get('kind')!='ogen-gpt-read-reference'
        or reference.get('device')!='mt6763-tablet' or reference.get('source')!='installed-os'
        or reference.get('unit_selector_sha256')!=unit or reference.get('flash_writes') is not False):
        raise ValueError('Selected-unit read-only GPT reference required')
    for key,maximum in [('sectors',0xffffffff),('entry_count',128),('entry_size',512),('used_partitions',128)]:
        if type(reference.get(key)) is not int or not 0<=reference[key]<=maximum:raise ValueError('GPT reference integer bound')
    if reference['sectors']<68 or not reference['entry_count'] or reference['entry_size'] not in (128,256,512):raise ValueError('GPT reference geometry')
    if reference['used_partitions']>reference['entry_count']:raise ValueError('GPT reference partition count')
    if type(reference.get('disk_guid_present',False)) is not bool:raise ValueError('GPT reference disk identity flag')
    for key in ('sector_crc32','table_crc32'):
        values=reference.get(key)
        if not isinstance(values,list) or len(values)!=(3 if key=='sector_crc32' else 2) or any(type(v)is not int or not 0<=v<=0xffffffff for v in values):raise ValueError('GPT reference checksum bounds')
    if reference['table_crc32'][0]!=reference['table_crc32'][1]:raise ValueError('GPT reference array mismatch')

@exclusive_usb(root=lambda:port.ROOT)
def capture(serial,directory):
    from ram_trial import require_no_pending_restore
    require_no_pending_restore()
    adb=root_normal(load('mt6763-tablet'),serial,connect(load('mt6763-tablet'),serial))
    text=checked_shell(adb,'cat /sys/block/mmcblk0/size').strip()
    if not text.isascii() or not text.isdigit() or len(text)>10:raise ValueError('Reference card size unavailable')
    capacity=int(text)
    if not 68<=capacity<0xffffffff:raise ValueError('Reference card capacity out of range')
    directory=Path(directory);directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    def read(lba,count,name):
        if not 0<=lba<lba+count<=capacity or not 1<=count<=128:raise ValueError('Reference read bounds')
        command=f'dd if=/dev/block/mmcblk0 bs=512 skip={lba} count={count} 2>/dev/null'
        reply=bounded([*adb.prefix,'shell','-T',command],maximum=count*512+1,seconds=15)
        if reply['status']!='ok' or len(reply['data'])!=count*512:raise ValueError('Reference sector read incomplete')
        data=reply['data'];path=directory/name
        with path.open('xb') as output:path.chmod(0o600);output.write(data)
        return data
    mbr=read(0,1,'mbr.bin');p_data=read(1,1,'primary-header.bin');b_data=read(capacity-1,1,'backup-header.bin')
    p=header(p_data,capacity,1);b=header(b_data,capacity,capacity-1)
    if any(p[k]!=b[k] for k in ('first','last','count','entry_size','crc32','guid')):raise ValueError('Reference GPT copies disagree')
    a=read(p['entries_lba'],p['blocks'],'primary-array.bin');mirror=read(b['entries_lba'],b['blocks'],'backup-array.bin')
    length=p['count']*p['entry_size']
    if zlib.crc32(a[:length])!=p['crc32'] or zlib.crc32(mirror[:length])!=b['crc32'] or a[:length]!=mirror[:length]:raise ValueError('Reference GPT array integrity')
    ranges=[];guids=set()
    for at in range(0,length,p['entry_size']):
        entry=a[at:at+p['entry_size']]
        if not any(entry[:16]):continue
        first,last=struct.unpack_from('<QQ',entry,32);guid=entry[16:32]
        if not p['first']<=first<=last<=p['last'] or not any(guid) or guid in guids:raise ValueError('Reference partition bounds or GUID')
        if any(first<=end and begin<=last for begin,end in ranges):raise ValueError('Reference overlapping partitions')
        guids.add(guid);ranges.append((first,last))
    result={'kind':'ogen-gpt-read-reference','device':'mt6763-tablet','source':'installed-os',
        'unit_selector_sha256':hashlib.sha256(serial.encode()).hexdigest(),'sectors':capacity,
        'sector_crc32':[zlib.crc32(x) for x in (mbr,p_data,b_data)],'table_crc32':[zlib.crc32(x[:length]) for x in (a,mirror)],
        'entry_count':p['count'],'entry_size':p['entry_size'],'used_partitions':len(ranges),'flash_writes':False}
    result['disk_guid_present']=any(p_data[56:72])
    validate(result,result['unit_selector_sha256'])
    with (directory/'reference.json').open('x') as output:output.write(json.dumps(result,indent=2)+'\n')
    (directory/'reference.json').chmod(0o600)
    return result

def matches(observation,reference,unit):
    try:validate(reference,unit)
    except (ValueError,TypeError):return False
    layout=observation.get('storage_layout') or {};info=observation.get('storage_card_info') or {}
    return bool(layout.get('complete') and info.get('sectors_512')==reference['sectors']
        and [layout.get(key,{}).get('crc32') for key in ('mbr','primary_header','backup_header')]==reference['sector_crc32']
        and [layout.get(key) for key in ('primary_table_crc32','backup_table_crc32')]==reference['table_crc32']
        and layout.get('disk_guid_present')==reference.get('disk_guid_present',False)
        and all(layout.get(key)==reference[key] for key in ('entry_count','entry_size','used_partitions')))
