"""Bounded offline reference encoder from the exact pinned Mesa schema."""
import hashlib
import json
import tarfile
import xml.etree.ElementTree as ET
import port


def load_v6():
    lock=json.loads((port.ROOT/'tools/gpu-shaders/compiler.lock.json').read_text())
    archive=port.ROOT/'.tools/panfrost/mesa.tar.gz'
    if archive.stat().st_size>lock['archive_max_bytes']:raise ValueError('Oversized descriptor archive')
    with archive.open('rb') as source:
        if hashlib.file_digest(source,'sha256').hexdigest()!=lock['archive_sha256']:
            raise ValueError('Exact pinned descriptor source archive required')
    with tarfile.open(archive) as package:
        members=[m for m in package.getmembers() if m.name.endswith('/src/panfrost/lib/genxml/v6.xml')]
        if len(members)!=1 or not members[0].isfile() or members[0].size>262144:
            raise ValueError('Bounded v6 ABI required')
        raw=package.extractfile(members[0]).read()
    return ET.fromstring(raw),lock,raw


def enum(tree,name,value):
    field=tree.find(f"enum[@name='{name}']/value[@name='{value}']")
    if field is None:raise ValueError('Missing enum value')
    return int(field.attrib['value'],0)


def pack(tree,name,values):
    layout=tree.find(f"struct[@name='{name}']")
    if layout is None:raise ValueError('Missing structure')
    result=0
    for key,value in values.items():
        f=layout.find(f"field[@name='{key}']")
        if f is None or type(value)is not int:raise ValueError('Missing or untyped ABI field')
        modifier=f.attrib.get('modifier')
        if f.attrib.get('type') == 'padded':
            if value <= 0:raise ValueError('Positive padded ABI field required')
            shift=(value & -value).bit_length()-1
            odd=value>>(shift+1)
            if shift>31 or odd>7:raise ValueError('Unrepresentable padded ABI field')
            value=shift|(odd<<5)
        if modifier=='minus(1)':value-=1
        elif modifier=='log2':
            if value<=0 or value&(value-1):raise ValueError('Power-of-two ABI field required')
            value=value.bit_length()-1
        elif modifier and modifier.startswith('shr('):
            shift=int(modifier[4:-1])
            if value<0 or value&((1<<shift)-1):raise ValueError('Unaligned ABI field')
            value>>=shift
        elif modifier and modifier.startswith('align('):
            alignment=int(modifier[6:-1])
            if value<0 or alignment<=0 or alignment&(alignment-1):
                raise ValueError('Invalid aligned ABI field')
            value=(value+alignment-1)&-alignment
        elif modifier:raise ValueError('Unsupported ABI modifier')
        parts=list(map(int,f.attrib['start'].split(':')))
        start=parts[0]*32+parts[1] if len(parts)==2 else parts[0]
        if not 0<=value<1<<int(f.attrib['size']):raise ValueError('ABI field overflow')
        result|=value<<start
    return result
