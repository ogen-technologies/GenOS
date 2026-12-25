"""Quad instance input ABI from pinned v6 fields; never submits a native job."""
import struct
import port
from gpu_descriptors import load_v6,pack,enum

COUNTS=(1,2,3,31,32,33,256,8192)
# OGEN Instance/1, checked against gen_graphics::instance by the Rust tests.
ATTRIBUTES=((0,'RGBA32I'),(16,'RGBA8 UNORM'),(20,'RGBA8 UNORM'),
            (24,'RGBA32I'),(40,'RGBA32I'),(56,'RGBA32I'),(72,'RGBA32I'))


def reference():
    tree=load_v6()[0];rows=[]
    for count in COUNTS:
        words=[count]
        for buffer,offset,fmt in ((0,0,'RGBA32F'),*((1,o,f) for o,f in ATTRIBUTES)):
            words.append(pack(tree,'Attribute',{'Buffer index':buffer,'Offset enable':0,
                'Offset':offset,'Format':(enum(tree,'Format',fmt)<<12)|0x688}))
        buffers=[{'Pointer':0x200100,'Stride':16,'Size':64},
                 {'Pointer':0x200200,'Stride':88 if count>1 else 0,'Size':count*88},{}]
        if count>1:
            buffers[0].update(Type=enum(tree,'Attribute Type','1D Modulus'),Divisor=4)
            buffers[1].update(Type=enum(tree,'Attribute Type','1D POT Divisor'),**{'Divisor R':2})
        for b in buffers:
            fields={'Type':enum(tree,'Attribute Type','1D'),'Divisor':1,**b}
            words.extend(struct.unpack('<2Q',pack(tree,'Attribute Buffer',fields).to_bytes(16,'little')))
        # Vertex workgroups (1,4,count); each local size is one. Non-instanced
        # shift=32 and split=2 follow the pinned pan_encoder.h graphics contract.
        words.append(pack(tree,'Invocation',{'Invocations':(count-1)*4+3,
            'Workgroups Z shift':2 if count>1 else 32,'Thread group split':2}))
        words.append(4 if count>1 else 1)
        rows.append(' '.join(f'{v:016x}' for v in words))
    return '\n'.join(rows)+'\n'


def run():
    if (port.BOARD/'reference/gpu-quad-inputs.hex').read_text()!=reference():
        raise ValueError('Quad instance input descriptors differ from pinned v6 XML')
    return {'kind':'pinned-gpu-quad-input-abi','passed':True,'cases':len(COUNTS),
            'instance_bytes':88,'native_staging_bytes':144,
            'device_mutations':False,'native_hardware_tested':False,
            'vertex_execution_verified':False,'tiler_used':False}
