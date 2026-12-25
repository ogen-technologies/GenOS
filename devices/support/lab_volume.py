"""Offline disposable-volume protocol and the real Rust format/verify tool.

This module has no USB API and cannot grant ownership of a card or partition.
"""
import hashlib
import json
import os
import struct
import subprocess
import zlib
from .catalog import ROOT
from .discovery.bundle import read

VOLUME_BYTES=1024*1024
GUARD_BYTES=4096
FILE_BYTES=VOLUME_BYTES+2*GUARD_BYTES
WRITE_LIMIT=512


def guard(token,offset,length):
    nonce=bytes.fromhex(token)
    if len(nonce)!=16 or token!=nonce.hex() or not any(nonce):raise ValueError('Fresh lowercase nonce required')
    return bytes(nonce[i%16] ^ (i&255) ^ ((i>>5)&255) ^ 0x5a for i in range(offset,offset+length))


def decode_plan(data):
    if len(data)!=132 or data[:8]!=b'OGVOLP01' or zlib.crc32(data[:128])!=struct.unpack_from('<I',data,128)[0]:
        raise ValueError('Invalid factory volume plan')
    capacity,first,count,file,blocks,guards,rca,crc,writes,index=struct.unpack_from('<4Q6I',data,8)
    if (not 0x400000<capacity<=0xffffffff or not 34<=first<first+count<=capacity-33
        or not first<file<file+FILE_BYTES//512<=first+count or file%8
        or blocks!=VOLUME_BYTES//512 or guards!=GUARD_BYTES//512 or writes!=WRITE_LIMIT
        or not 1<=rca<=65535 or not 1<=index<=128
        or any(not any(data[at:at+length]) for at,length in ((64,16),(80,16),(96,32)))):
        raise ValueError('Factory volume bounds or binding rejected')
    return {'first':file+guards,'last':file+guards+blocks-1,'sectors':blocks,'max_writes':writes,
            'fixture_bytes':FILE_BYTES,'rca':rca,'capacity':capacity,'partition_table_crc32':crc,
            'preimage_sha3_256':data[96:128].hex()}


def encode(manifest):
    part=manifest['partition'];data=bytearray(132);data[:8]=b'OGVOLP01'
    struct.pack_into('<4Q6I',data,8,manifest['reference']['sectors'],part['first'],part['sectors'],manifest['file_lba'],
                     VOLUME_BYTES//512,GUARD_BYTES//512,manifest['rca'],manifest['reference']['table_crc32'][0],WRITE_LIMIT,part['index'])
    data[64:80]=bytes.fromhex(manifest['token']);data[80:96]=bytes.fromhex(part['guid'])
    data[96:128]=bytes.fromhex(manifest['preimage_sha3_256']);struct.pack_into('<I',data,128,zlib.crc32(data[:128]))
    decode_plan(data)
    return bytes(data)


def build_tool():
    env=os.environ.copy();env['PATH']=str(ROOT/'.tools/rust/bin')+os.pathsep+env.get('PATH','')
    if (ROOT/'.tools/cargo-home').is_dir():env.setdefault('CARGO_HOME',str(ROOT/'.tools/cargo-home'))
    cache=ROOT/'target/device-probe/port-contracts'
    subprocess.run(['cargo','build','--locked','--offline','--release','--manifest-path',
                    str(ROOT/'tools/device-lab/volume-tool/Cargo.toml'),'--target-dir',str(cache)],env=env,cwd=ROOT,check=True)
    return cache/'release/ogen-volume-tool'


def tool(executable,action,path,token=None):
    from .discovery.transports import bounded
    if action not in ('format','exercise','verify'):raise ValueError('Unknown offline volume operation')
    args=[str(executable),action,str(path)]
    if token is not None:
        guard(token,0,1);args.append(token)
    result=bounded(args,maximum=4096,seconds=60)
    if result['status']!='ok':raise ValueError('Offline volume tool failed: '+result['data'].decode(errors='replace')[:512])
    return json.loads(result['data'])


def image_bytes(path,token):
    data=read(path,VOLUME_BYTES)
    if len(data)!=VOLUME_BYTES:raise ValueError('Exact one MiB formatted volume required')
    return guard(token,0,GUARD_BYTES)+data+guard(token,GUARD_BYTES+VOLUME_BYTES,GUARD_BYTES)


def verify_readback(executable,raw,token,output):
    if len(raw)!=FILE_BYTES:raise ValueError('Incomplete factory volume readback')
    guards=(raw[:GUARD_BYTES]==guard(token,0,GUARD_BYTES) and raw[-GUARD_BYTES:]==guard(token,FILE_BYTES-GUARD_BYTES,GUARD_BYTES))
    if not guards:raise ValueError('A guard outside the leased volume changed')
    from pathlib import Path
    output=Path(output);data=raw[GUARD_BYTES:-GUARD_BYTES]
    if output.exists():
        if output.is_symlink() or read(output,VOLUME_BYTES+1)!=data:raise ValueError('Existing reset image differs from this readback')
    else:open_private(output,data)
    result=tool(executable,'verify',output,token)
    if result.get('encrypted_store_verified') is not True or result.get('crypto_release')!='7.0.0' or result.get('aad_binding_verified') is not True:
        raise ValueError('The real OGEN crypto verifier did not qualify this volume')
    return {**result,'guard_bytes_verified':True,'readback_sha256':hashlib.sha256(raw).hexdigest()}


def open_private(path,data):
    from pathlib import Path
    path=Path(path)
    with path.open('xb') as stream:path.chmod(0o600);stream.write(data);stream.flush();os.fsync(stream.fileno())
    return path
