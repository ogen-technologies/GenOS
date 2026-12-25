"""Independent v6 vertex/fragment linkage and quad raster descriptors.

Only immutable ABI fixtures; no USB, DMA, runtime enablement or admission.
"""
import struct
import port
from gpu_descriptors import load_v6, pack, enum
from gpu_geometry_check import COUNTS


def reference():
    t=load_v6()[0];rows=[]
    def words(name,fields,size):
        return list(struct.unpack('<'+'Q'*(size//8),pack(t,name,fields).to_bytes(size,'little')))
    for count in COUNTS:
        row=[count]
        for i in range(9):
            row+=words('Attribute',{'Buffer index':1 if i==0 else 0,
                'Format':(enum(t,'Format','Snap 4' if i==0 else 'RGBA32F')<<12)|0x688,
                'Offset':0 if i==0 else (i-1)*16},8)
        for i in range(8):
            row+=words('Attribute',{'Buffer index':0,
                'Format':(enum(t,'Format','RG32F' if i==0 else 'RGBA32F')<<12)|(0xb08 if i==0 else 0x688),
                'Offset':i*16},8)
        for ptr,stride,size in ((0x300000+count*64,128,count*512),(0x300000,16,count*64),(0,0,0)):
            row+=words('Attribute Buffer',{'Type':1,'Divisor':1,'Pointer':ptr,'Stride':stride,'Size':size},16)
        job=bytearray(256)
        def put(offset,name,fields,size):job[offset:offset+size]=pack(t,name,fields).to_bytes(size,'little')
        put(0,'Job Header',{'Is 64b':1,'Type':enum(t,'Job Type','Tiler'),'Index':2,'Suppress Prefetch':1},32)
        put(32,'Invocation',{'Invocations':count*4-1,'Workgroups Z shift':2 if count>1 else 32,'Thread group split':2},8)
        put(40,'Primitive',{'Draw mode':enum(t,'Draw Mode','Triangle strip'),
            'First provoking vertex':1,'Low Depth Cull':1,'High Depth Cull':1,'Job Task Split':6,'Index count':4},24)
        put(64,'Primitive Size',{'Constant':0x3f800000},8)
        put(72,'Tiler Pointer',{'Address':0x900040},8)
        put(128,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,
            'Instance Size':4 if count>1 else 1,'Instance Primitive Size':1,
            'Position':0x300000,'Uniform buffers':0x100300,'Textures':0x100320,'Samplers':0x100340,
            'State':0x100280,'Varying buffers':0x1004c0,'Varyings':0x100480,
            'Viewport':0x100200,'Thread Storage':0x100380},128)
        row+=struct.unpack('<32Q',job)
        row+=words('Viewport',{'Minimum X':0xff800000,'Minimum Y':0xff800000,
            'Maximum X':0x7f800000,'Maximum Y':0x7f800000,'Maximum Z':0x3f800000,
            'Scissor Maximum X':18,'Scissor Maximum Y':16},32)
        rows.append(' '.join(f'{v:016x}' for v in row))
    return '\n'.join(rows)+'\n'


def vertex_reference():
    t=load_v6()[0];rows=[]
    for count in COUNTS:
        job=bytearray(192)
        def put(at,name,fields,size):
            job[at:at+size]=pack(t,name,fields).to_bytes(size,'little')
        put(0,'Job Header',{'Is 64b':1,'Type':enum(t,'Job Type','Vertex'),'Index':1,'Suppress Prefetch':1},32)
        put(32,'Invocation',{'Invocations':count*4-1,'Workgroups Z shift':2 if count>1 else 32,'Thread group split':2},8)
        put(40,'Compute Job Parameters',{'Job Task Split':5},24)
        put(64,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,
            'Instance Size':4 if count>1 else 1,'Instance Primitive Size':1,
            'Uniform buffers':0x100300,'State':0x100280,'Thread Storage':0x100380,
            'Attribute buffers':0x100540,'Attributes':0x100500,
            'Varying buffers':0x1004c0,'Varyings':0x100400},128)
        rows.append(' '.join(f'{v:016x}' for v in [count,*struct.unpack('<24Q',job)]))
    return '\n'.join(rows)+'\n'


def scene_chain_reference():
    tree = load_v6()[0]
    # A retained pass with two draws, followed by a clear-only output pass.
    # Tiler 4 depends on its vertex 3 and the preceding tiler 2.
    jobs = (
        (0x100940, 'Vertex', 1, 0, 0, 0x100a00),
        (0x100a00, 'Tiler', 2, 1, 0, 0x100d40),
        (0x100d40, 'Vertex', 3, 0, 0, 0x100e00),
        (0x100e00, 'Tiler', 4, 3, 2, 0),
        (0x1004c0, 'Fragment', 1, 0, 0, 0),
        (0x100700, 'Fragment', 1, 0, 0, 0),
    )
    rows = []
    for address, kind, index, local, previous, next_address in jobs:
        header = pack(tree, 'Job Header', {
            'Is 64b': 1, 'Type': enum(tree, 'Job Type', kind), 'Index': index,
            'Suppress Prefetch': 1, 'Dependency 1': local,
            'Dependency 2': previous, 'Next': next_address,
        })
        words = struct.unpack('<4Q', header.to_bytes(32, 'little'))
        rows.append(' '.join(f'{word:016x}' for word in (address, *words)))
    return '\n'.join(rows) + '\n'


def run():
    from gpu_program_check import run as system_programs
    if (port.BOARD/'reference/gpu-quad-raster.hex').read_text()!=reference():
        raise ValueError('Quad raster descriptors differ from the pinned v6 ABI')
    if (port.BOARD/'reference/gpu-quad-vertex.hex').read_text()!=vertex_reference():
        raise ValueError('Vertex job descriptors differ from the pinned v6 ABI')
    if (port.BOARD/'reference/gpu-scene-chain.hex').read_text() != scene_chain_reference():
        raise ValueError('Scene job links differ from the pinned v6 ABI')
    return {'kind':'pinned-gpu-quad-raster-abi','passed':True,'cases':len(COUNTS),
        'vertex_job_cases':len(COUNTS),'vertex_job_staging_bytes':200,
        'scene_chain_headers':6,
        'system_programs':system_programs(),
        'native_staging_bytes':520,'device_mutations':False,'native_hardware_tested':False,
        'tiler_submission_qualified':False,'scanout_used':False}
