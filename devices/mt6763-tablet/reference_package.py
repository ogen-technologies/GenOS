"""Exact reference-recovery container. Never an OGEN signing key or installer.

The saved Recovery trusts AOSP's public test key. Its legacy SHA-1/RSA footer
is used only for this read-only diagnostic, never for OGEN confidentiality,
application signatures or production updates. The original Recovery stays intact.
"""
import hashlib
import io
import json
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib

import port
import reference_scatter
if str(port.ROOT/'scripts') not in sys.path:
    sys.path.insert(0,str(port.ROOT/'scripts'))
from device_support.boot_image import parse_header
from device_support.discovery.bundle import read

RECOVERY_SHA = '4d0c37a92774ed964ba5e1f6699879cc7820fde33b067dc5e18cfc28aba2150c'
KEYS_SHA = 'cd0788004cfa998c7bbede4811b791187139504a01415b9d30df5609458398df'
CERT_SHA = 'a4384ba815b9499a5ce349b4e33c1755278873fe2eac150a068823f526e6dbde'
PUBLIC_TEST_KEY_SHA = '495675d32e89a149d5abe191f4e9c0e218b9068714e9b53a7c91e164a0741a23'
BINARY = 'META-INF/com/google/android/update-binary'
MANIFEST = 'OGEN-REFERENCE.json'


def pinned(path, checksum, maximum):
    data = read(path, maximum)
    if hashlib.sha256(data).hexdigest() != checksum: raise ValueError('Reference input changed: '+path.name)
    return data


def reference_file(snapshot, name, checksum):
    raw = pinned(snapshot/'recovery.img', RECOVERY_SHA, 32*1024**2)
    part = parse_header(raw[:1660],len(raw))['components']['ramdisk']
    dec=zlib.decompressobj(31)
    archive=dec.decompress(raw[part['offset']:part['offset']+part['bytes']],64*1024**2)
    if not dec.eof or dec.unconsumed_tail: raise ValueError('Reference ramdisk bounds')
    off=0;found=None
    for _ in range(4096):
        h=archive[off:off+110]
        if h[:6] not in (b'070701',b'070702'): raise ValueError('Reference CPIO header')
        size,n=int(h[54:62],16),int(h[94:102],16)
        if not 1<=n<=256: raise ValueError('Reference CPIO name bound')
        entry_name=archive[off+110:off+110+n-1]
        start=(off+110+n+3)&~3
        if start+size>len(archive): raise ValueError('Reference CPIO extent')
        if entry_name==name: found=archive[start:start+size];break
        if entry_name==b'TRAILER!!!': break
        off=(start+size+3)&~3
    if found is None or hashlib.sha256(found).hexdigest()!=checksum: raise ValueError('Exact Recovery member required')
    return found


def reference_key(snapshot):
    keys=reference_file(snapshot,b'res/keys',KEYS_SHA)
    match=re.fullmatch(rb'\{64,0x[0-9a-f]+,\{([0-9,]+)\},\{[0-9,]+\}\}\s*',keys)
    if not match: raise ValueError('Unsupported reference key format')
    words=[int(x) for x in match[1].split(b',')]
    return int.from_bytes(struct.pack('<64I',*words),'little'),3


def der_children(data, expected):
    def item(at):
        if at+2>len(data):raise ValueError('Truncated DER header')
        tag,n=data[at],data[at+1];start=at+2
        if n&128:
            count=n&127
            if not 1<=count<=4 or start+count>len(data): raise ValueError('DER length bound')
            n=int.from_bytes(data[start:start+count],'big');start+=count
        end=start+n
        if end>len(data): raise ValueError('Truncated DER')
        return tag,data[start:end],end
    tag,body,end=item(0)
    if tag!=expected or end!=len(data): raise ValueError('Unexpected DER envelope')
    result=[]; data=body;at=0
    while at<len(data):
        tag,body,end=item(at);result.append((tag,body));at=end
        if len(result)>16: raise ValueError('DER children bound')
    return result


def wrapped(tag, data):
    size=len(data)
    length=bytes([size]) if size<128 else bytes([0x82])+size.to_bytes(2,'big')
    return bytes([tag])+length+data


def signature_bytes(der):
    root=der_children(der,0x30)
    if len(root)!=2 or root[0]!=(6,bytes.fromhex('2a864886f70d010702')) or root[1][0]!=0xa0:
        raise ValueError('PKCS7 SignedData required')
    body=der_children(root[1][1],0x30)
    if len(body)!=5 or body[-1][0]!=0x31: raise ValueError('SignerInfos required')
    signers=der_children(wrapped(0x31,body[-1][1]),0x31)
    if len(signers)!=1 or signers[0][0]!=0x30: raise ValueError('One signer required')
    signer=der_children(wrapped(0x30,signers[0][1]),0x30)
    if len(signer)!=5 or [x[0] for x in signer] != [2,0x30,0x30,0x30,4]:
        raise ValueError('Detached signer without attributes required')
    return signer[-1][1]


def verify(data, key):
    if not 22<len(data)<=1024**2: raise ValueError('Diagnostic ZIP bound')
    start,marker,size=struct.unpack('<HHH',data[-6:])
    if marker!=65535 or not 6<start==size<=65535 or size+22>len(data): raise ValueError('Recovery signature footer')
    eocd=len(data)-size-22
    if data[eocd:eocd+4]!=b'PK\x05\x06' or b'PK\x05\x06' in data[eocd+4:]: raise ValueError('Ambiguous ZIP footer')
    if struct.unpack_from('<H',data,eocd+20)[0]!=size: raise ValueError('ZIP comment length')
    signature=signature_bytes(data[-start:-6]);modulus,exponent=key
    if len(signature)!=256: raise ValueError('Reference RSA size')
    digest=bytes.fromhex('3021300906052b0e03021a05000414')+hashlib.sha1(data[:eocd+20]).digest()
    expected=b'\0\1'+b'\xff'*(253-len(digest))+b'\0'+digest
    if pow(int.from_bytes(signature,'big'),exponent,modulus).to_bytes(256,'big')!=expected:
        raise ValueError('Reference signature mismatch')
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        if archive.namelist()!=[BINARY,MANIFEST,reference_scatter.SCATTER_NAME]:
            raise ValueError('Only the collector, public manifest and exact partition comparison are permitted')
        for info in archive.infolist():
            if info.file_size>512*1024 or info.compress_type!=zipfile.ZIP_STORED: raise ValueError('Diagnostic entry bound')
        manifest=json.loads(archive.read(MANIFEST))
        if not isinstance(manifest,dict): raise ValueError('Public manifest object required')
        if archive.read(reference_scatter.SCATTER_NAME)!=reference_scatter.content():
            raise ValueError('Reference partition comparison metadata changed')
        return archive.read(BINARY),manifest


def build(binary, manifest, key):
    root=port.ROOT/'.tools/t40-analysis'
    cert=root/'recovery-public-testkey.x509.pem'
    private=root/'recovery-reference/testkey.pk8'
    pinned(cert,CERT_SHA,4096);pinned(private,PUBLIC_TEST_KEY_SHA,4096)
    result=io.BytesIO()
    with zipfile.ZipFile(result,'w',compression=zipfile.ZIP_STORED) as archive:
        for name,data,mode in ((BINARY,binary,0o100755),
                (MANIFEST,(json.dumps(manifest,sort_keys=True)+'\n').encode(),0o100600),
                (reference_scatter.SCATTER_NAME,reference_scatter.content(),0o100600)):
            info=zipfile.ZipInfo(name,date_time=(1980,1,1,0,0,0));info.create_system=3
            info.external_attr=mode<<16;archive.writestr(info,data)
    unsigned=result.getvalue(); assert unsigned[-22:-18]==b'PK\x05\x06' and unsigned[-2:]==b'\0\0'
    cache=port.ROOT/'target/device-probe/reference-contracts';cache.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='sign-',dir=cache) as directory:
        directory=Path(directory);content=directory/'content';output=directory/'signature'
        content.write_bytes(unsigned[:-2])
        subprocess.run(['openssl','cms','-sign','-binary','-noattr','-md','sha1',
            '-signer',str(cert),'-inkey',str(private),'-keyform','DER','-in',str(content),
            '-outform','DER','-out',str(output)],check=True,capture_output=True,timeout=15)
        der=read(output,16384)
    size=len(der)+6
    signed=unsigned[:-2]+struct.pack('<H',size)+der+struct.pack('<HHH',size,65535,size)
    actual,description=verify(signed,key)
    if actual!=binary or description!=manifest: raise ValueError('Signed package changed its collector')
    return signed
