"""Portable lab file protocol; no USB, root, raw write or volume ownership API."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import zlib

from .catalog import ROOT
from .discovery.bundle import read

SIZE = 16384
OFFSET = 4096


def initial(token):
    nonce = bytes.fromhex(token)
    if len(nonce) != 16 or token != nonce.hex():
        raise ValueError('A lowercase 128-bit fixture nonce is required')
    return bytes(nonce[i % 16] ^ (i & 255) ^ ((i >> 5) & 255) ^ 0x5a for i in range(SIZE))


def expected_after_reset(token):
    data = bytearray(initial(token))
    data[OFFSET + 512:OFFSET + 1024] = bytes(b ^ 0x3c for b in data[OFFSET + 512:OFFSET + 1024])
    return bytes(data)


def decode_plan(data):
    if len(data)!=104 or data[:8]!=b'OGFIXP01' or zlib.crc32(data[:100])!=struct.unpack_from('<I',data,100)[0]:
        raise ValueError('Immutable fixture plan integrity rejected')
    capacity,first,count,file,blocks,offset,rca,crc=struct.unpack_from('<4Q4I',data,8)
    index=struct.unpack_from('<I',data,96)[0]
    if (not 0x400000<capacity<=0xffffffff or not 34<=first<first+count<=capacity-33
        or not first+8<=file<file+32<=first+count or file%8 or blocks!=32 or offset!=8
        or not 1<=rca<=65535 or not 1<=index<=128 or not any(data[64:80]) or not any(data[80:96])):
        raise ValueError('Immutable fixture plan bounds rejected')
    initial_data=initial(data[64:80].hex())
    if tuple(zlib.crc32(initial_data[at:at+512]) for at in (OFFSET,OFFSET+512))!=struct.unpack_from('<2I',data,56):
        raise ValueError('Fixture preimage differs from its deterministic dummy file')
    return {'first':file+8,'last':file+9,'max_writes':3,'fixture_bytes':SIZE,'rca':rca,'capacity':capacity,
            'partition_table_crc32':crc}


def decode(data, token, *, removed=False, volume=False):
    initial(token)
    if len(data) == 128 and data[:8] == b'OGFIXERR':
        stage, code = struct.unpack_from('<Qq', data, 8)
        raise ValueError(f'Fixture agent stopped at stage {stage} (errno {code})')
    size=1024*1024+8192 if volume else SIZE
    magic=(b'OVLDONE1' if removed else b'OVLFIX01') if volume else (b'OGFXDONE' if removed else b'OGFIXT01')
    if len(data) != 128 or data[:8] != magic:
        raise ValueError('Incomplete fixture-agent report')
    values = {key:struct.unpack_from('<Q',data,at)[0] for key,at in
              (('bytes',8),('device_number',16),('inode',24),('flags',40),('filesystem',48),
               ('filesystem_block_size',56),('logical',72),('physical',80),('extent_bytes',88))}
    values.update({key:struct.unpack_from('<I',data,at)[0] for key,at in
                   (('mode',32),('uid',36),('map_flags',64),('extent_count',68),('extent_flags',96),('allocated_sectors',100))})
    if (data[104:120].hex()!=token or any(data[120:]) or values['allocated_sectors']<size//512
        or values['bytes']!=size or values['mode']!=0x8000|0o600 or values['uid']!=0
        or not values['inode'] or not values['device_number'] or values['filesystem']!=0xef53
        or values['filesystem_block_size']!=4096 or values['logical']!=0
        or values['extent_bytes']!=size or values['physical']<4096 or values['physical']%4096
        or values['flags']&0x10==0 or values['flags']&(0x4|0x20|0x800|0x100000)
        or values['map_flags']!=1 or values['extent_count']!=1 or values['extent_flags']!=1):
        raise ValueError('Fixture extent, ownership or filesystem contract rejected')
    return values


def validate_executable(data):
    if not 64 <= len(data) <= 65536 or data[:7] != b'\x7fELF\x02\x01\x01':
        raise ValueError('Bounded Linux AArch64 fixture ELF required')
    kind,machine=struct.unpack_from('<HH',data,16)
    entry,offset=struct.unpack_from('<QQ',data,24)
    size,count=struct.unpack_from('<HH',data,54)
    if kind!=2 or machine!=183 or size!=56 or not 1<=count<=8 or offset+count*size>len(data):
        raise ValueError('Fixture ELF ABI rejected')
    executable=False
    for at in range(offset,offset+count*size,size):
        tag,flags,start,address,physical,length,memory,alignment=struct.unpack_from('<II6Q',data,at)
        if tag in (2,3,7) or flags&3==3:
            raise ValueError('Dynamic, TLS or writable executable fixture segment')
        if tag==1:
            if (not 0x10000<=address<=address+memory<1<<48 or memory>2*1024**2
                or length>memory or start+length>len(data) or address%4096!=start%4096
                or alignment!=4096 or physical!=address):
                raise ValueError('Fixture load segment rejected')
            executable |= bool(flags&1 and address<=entry<address+length)
    if not executable:raise ValueError('Fixture entry is outside executable file bytes')


def build(*,volume=False):
    """One small cached freestanding Linux executable, using the existing SDK."""
    source=ROOT/'tools/device-lab/agents/linux-aarch64/fixture.rs'
    folder=ROOT/'target/device-probe/fixture-agent';folder.mkdir(parents=True,exist_ok=True)
    local=ROOT/'.tools/rust/bin/rustc'
    rustc=str(local) if local.is_file() else shutil.which('rustc')
    if not rustc:raise RuntimeError('Rust compiler unavailable for the registered Linux helper')
    env=os.environ.copy()
    if (ROOT/'.tools/cargo-home').is_dir():env.setdefault('CARGO_HOME',str(ROOT/'.tools/cargo-home'))
    version=subprocess.run([rustc,'--version'],check=True,capture_output=True,text=True,env=env).stdout.strip()
    binding={'source_sha256':hashlib.sha256(read(source,65536)).hexdigest(),'compiler':version,'recipe':2,'volume':volume}
    name='volume-linux-aarch64' if volume else 'linux-aarch64'
    executable=folder/name;metadata=folder/(name+'.json')
    with (folder/'build.lock').open('a') as lock:
        fcntl.flock(lock.fileno(),fcntl.LOCK_EX)
        try:
            stored=json.loads(read(metadata,4096));data=read(executable,65536)
            if stored.get('binding')==binding and stored.get('sha256')==hashlib.sha256(data).hexdigest():
                validate_executable(data);return executable,stored['sha256']
        except (ValueError,OSError):pass
        subprocess.run([rustc,'--edition=2024','--target','aarch64-unknown-none-softfloat',
            '-C','opt-level=s','-C','panic=abort','-C','relocation-model=static','-C','strip=symbols',
            '-C','link-arg=-e_start','-C','link-arg=--build-id=none','-C','link-arg=-zmax-page-size=4096',
            *(['--cfg','ogen_volume'] if volume else []),'-o',str(executable),str(source)],env=env,check=True)
        data=read(executable,65536);validate_executable(data);digest=hashlib.sha256(data).hexdigest()
        metadata.write_text(json.dumps({'binding':binding,'sha256':digest})+'\n')
        return executable,digest
