"""Public vertex-only fixture from the pinned v6 ABI and OGEN Instance/1.

No tiler, rasterization, scanout or application shader is admitted by this test.
The shader source and native compiler metadata are independently pinned here.
"""
import hashlib
import json
import struct
import port
from gpu_descriptors import load_v6, pack, enum

CODE_SHA='235835d7adfc90a650d554e7e3e1f0b41075f88a94e0ef0c3bf7c4bb56c6968d'
SOURCE_SHA='c3ffde0bee2ea9bde615380c00a04f2c712bb6b5ef4265f6ab4a4107cebf9862'
DIRECTORY=port.BOARD/'port/src/gpu/shaders'
# rect, two colors, params, control, clip, texture rectangle; 22 words / 88 bytes.
INSTANCES=(
    (-4,8,16,12,0xff0000ff,0xffffff00,256,512,-256,1024,128,256,1,0,-8,0,64,128,2,4,8,16),
    (20,36,24,16,0xffff00ff,0xff00ffff,4,128,9,32,0,0,5,0,0,0,64,128,3,4,2,8),
    (8,-4,12,20,0xff00ff00,0xffff0000,-8,4,2,3,7,9,0,0,0,-8,64,128,1,2,4,8),
)
CORNERS=((0.,0.,0.,1.),(1.,0.,0.,1.),(0.,1.,0.,1.),(1.,1.,0.,1.))
INPUT_OFFSETS=(64,192)
OUTPUT_OFFSETS=(256,1024)
COUNTS=(1,2)


def code_reference():
    code=(DIRECTORY/'ui.vert.bin').read_bytes()
    meta=json.loads((DIRECTORY/'compositor-vertex.origin.json').read_text())
    shader=meta['shaders']['ui.vert.tgsi']
    if (len(code)!=1520 or hashlib.sha256(code).hexdigest()!=CODE_SHA
            or meta['requested_gpu_id']!=0x60a00002 or meta['reproducible'] is not True
            or shader['code_sha256']!=CODE_SHA or shader['source_sha256']!=SOURCE_SHA
            or hashlib.sha256((port.ROOT/'kernel/src/drivers/shaders/ui.vert.tgsi').read_bytes()).hexdigest()!=SOURCE_SHA):
        raise ValueError('Exact reproducible OGEN vertex program required')
    expected={'bytes':1520,'stage':'vertex','product':0x6000,'work_registers':64,'tls_bytes':0,
        'wls_bytes':0,'ubo_count':2,'sampler_count':0,'attribute_count':8,'sysval_ubo':1,
        'sysvals':[1,2],'entry':0,'first_tag':0,'vertex_input_mask':0xff,'vertex_sint_mask':0xf2}
    if any(shader.get(k)!=v for k,v in expected.items()):
        raise ValueError('Vertex bindings changed')
    native={'schema':1,'preload':[0,0x60000000],'texture_count':0,'push_count':0,'ubo_mask':3,
        'contains_barrier':False,'writes_global':False,'varying_inputs':[],
        'varying_outputs':[[0,107]]+[[32+i,107] for i in range(8)],'fragment':None,'blend':[]}
    if shader['native']!=native:raise ValueError('Unreviewed native vertex ABI')
    return {'code_sha256':CODE_SHA,'bytes':1520,'vertex_count':12}


def source():
    data=bytearray().join(struct.pack('<Q',0x4f47454e56545800^i) for i in range(512))
    for i,corner in enumerate(CORNERS):struct.pack_into('<4f',data,i*16,*corner)
    for offset,instance in zip((64,192,280),INSTANCES):
        struct.pack_into('<22I',data,offset,*(v&0xffffffff for v in instance))
    # Application constants (clip normalization, texture scales), then native
    # viewport scale/offset sysvals introduced by the pinned vertex compiler.
    struct.pack_into('<16f',data,512,1/32,-1/64,0,0,1/16,1/32,1/8,1/16,
                     32,-64,.5,0,32,64,.5,0)
    return bytes(data)


def outputs():
    """Exact powers-of-two cases, no approximate output or ignored component.

    These are the semantics of the pinned ui.vert source, including native
    viewport lowering. Integer positions are exactly representable in SNAP4.
    """
    data=bytearray().join(struct.pack('<Q',0x4f47454e444d4100^(3072+i)) for i in range(512))
    for batch,count in enumerate(COUNTS):
        first=0 if batch==0 else 1;start=OUTPUT_OFFSETS[batch]
        for instance in range(count):
            v=INSTANCES[first+instance];rect=v[:4]
            colors=[tuple((v[c]>>(8*k)&255)/255 for k in range(4)) for c in (4,5)]
            params=list(map(float,v[6:10]));control=list(map(float,v[10:14]));kind=v[12]
            if .5<=kind<2.5:
                params=[p/256 for p in params];control[:2]=[p/256 for p in control[:2]]
            scales=(1/8,1/16) if kind==5 else (1/16,1/32)
            uv=[v[18+i]*scales[i%2] for i in range(4)];uv[1]=1-uv[1];uv[3]=-uv[3]
            for corner_id,corner in enumerate(CORNERS):
                vertex=instance*4+corner_id
                position=(rect[0]+corner[0]*rect[2],rect[1]+corner[1]*rect[3],.5,1.)
                struct.pack_into('<4f',data,start+vertex*16,*position)
                varying=(*corner,*rect,*colors[0],*colors[1],*params,*control,*v[14:18],*uv)
                struct.pack_into('<32f',data,start+count*4*16+vertex*128,*varying)
    return bytes(data)


def bindings():
    t=load_v6()[0];data=bytearray(4096)
    def put(offset,name,fields,size):
        data[offset:offset+size]=pack(t,name,fields).to_bytes(size,'little')
    put(0,'Job Header',{'Is 64b':1,'Type':enum(t,'Job Type','Null'),'Index':1,'Suppress Prefetch':1},32)
    put(512,'Renderer State',{'Shader':pack(t,'Shader',{'Shader':0x103000,'Attribute count':8,'Varying count':9}),
        'Properties':pack(t,'Renderer Properties',{'Uniform buffer count':2}),
        'Preload':pack(t,'Preload',{'Vertex':pack(t,'Vertex Preload',{'Vertex ID':1,'Instance ID':1})})},64)
    put(576,'Local Storage',{'WLS Instances':0x80000000},32)
    for i in range(2):put(640+i*8,'Uniform Buffer',{'Pointer':0x101200+i*32,'Entries':2},8)
    # General varyings in buffer0; the hardware SNAP4 position in buffer1.
    for i in range(9):
        put(960+i*8,'Attribute',{'Buffer index':1 if i==0 else 0,
            'Format':enum(t,'Format','Snap 4' if i==0 else 'RGBA32F')<<12|0x688,
            'Offset':0 if i==0 else (i-1)*16},8)
    attr_offsets=(0,16,20,24,40,56,72)
    for batch,count in enumerate(COUNTS):
        job=64+batch*192;attrs=704+batch*64;buffers=832+batch*64;vary_buffers=1056+batch*64
        put(job,'Job Header',{'Is 64b':1,'Type':enum(t,'Job Type','Vertex'),'Index':batch+2,'Suppress Prefetch':1},32)
        put(job+32,'Invocation',{'Invocations':count*4-1,'Workgroups Z shift':2 if count>1 else 32,'Thread group split':2},8)
        put(job+40,'Compute Job Parameters',{'Job Task Split':5},24)
        put(job+64,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,
            'Instance Size':4 if count>1 else 1,'Instance Primitive Size':1,
            'Uniform buffers':0x100280,'State':0x100200,'Thread Storage':0x100240,
            'Attributes':0x100000+attrs,'Attribute buffers':0x100000+buffers,
            'Varyings':0x1003c0,'Varying buffers':0x100000+vary_buffers},128)
        for i in range(8):
            fmt='RGBA32F' if i==0 else 'RGBA8 UNORM' if i in (2,3) else 'RGBA32I'
            put(attrs+i*8,'Attribute',{'Buffer index':int(i!=0),'Offset':attr_offsets[i-1] if i else 0,
                'Format':enum(t,'Format',fmt)<<12|0x688},8)
        for i,(ptr,stride,size) in enumerate(((0x101000,16,64),(0x101000+INPUT_OFFSETS[batch],88 if count>1 else 0,count*88))):
            fields={'Type':1,'Divisor':1,'Pointer':ptr,'Stride':stride,'Size':size}
            if count>1:fields.update(Type=3 if i==0 else 2,**({'Divisor':4} if i==0 else {'Divisor R':2}))
            put(buffers+i*16,'Attribute Buffer',fields,16)
        put(buffers+32,'Attribute Buffer',{'Type':1,'Divisor':1},16)
        for i,(offset,stride,size) in enumerate(((count*64,128,count*512),(0,16,count*64))):
            put(vary_buffers+i*16,'Attribute Buffer',{'Type':1,'Divisor':1,
                'Pointer':0x102000+OUTPUT_OFFSETS[batch]+offset,'Stride':stride,'Size':size},16)
        put(vary_buffers+32,'Attribute Buffer',{'Type':1,'Divisor':1},16)
    return bytes(data)


def run():
    result=code_reference()
    for suffix,expected in (('bindings',bindings()),('inputs',source()),('outputs',outputs())):
        if (DIRECTORY/('compositor-vertex.'+suffix)).read_bytes()!=expected:
            raise ValueError('Vertex '+suffix+' differs from independent reference')
    return {'kind':'pinned-gpu-compositor-vertex-abi','passed':True,'device_mutations':False,
        'native_hardware_tested':False,'accelerated_ready':False,**result}
