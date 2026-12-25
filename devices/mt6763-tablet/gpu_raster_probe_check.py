"""Exact public vertex -> tiler -> fragment fixture. No presented frame.

Reuses the real system vertex/UI shaders; pixel expectations are evaluated by
the independent TGSI interpreter, including clipping and coverage.
"""
import struct
import port
import gpu_vertex_check as vertex
import gpu_materials_check as materials
from gpu_descriptors import load_v6,pack,enum
from gpu_fragment_reference import Fragment,unorm
from gpu_clear_check import framebuffer

DIRECTORY=port.BOARD/'port/src/gpu/shaders'
WIDTH,HEIGHT,STRIDE,PIXEL_OFFSET=19,17,128,256
INSTANCE=(3,4,13,11,0xff0000ff,0xff0000ff,0,0,0,0,0,0,0,0,4,6,14,13,0,0,1,1)
HEADS=(0x100000,0x1000c0,0x1001c0)
COMMAND_REGIONS=((0,192,64),(192,256,64),(448,64,64),(512,64,64),
    (576,80,64),(704,32,64),(768,24,8),(832,64,8),(896,48,32),
    (960,72,8),(1088,64,8),(1152,48,32),(1216,32,32),(1280,32,32),
    (1312,32,32),(1344,16,16),(1408,192,64),(1664,256,64))


def validate_layout():
    for i,(offset,size,alignment) in enumerate(COMMAND_REGIONS):
        if (offset<0 or size<=0 or offset%alignment or offset+size>4096
                or any(offset<old+length and old<offset+size
                       for old,length,_ in COMMAND_REGIONS[:i])):
            raise ValueError('Overlapping, unaligned or overflowing raster descriptor')
    if (WIDTH<=0 or HEIGHT<=0 or STRIDE%64 or WIDTH*4>STRIDE or PIXEL_OFFSET%64
            or PIXEL_OFFSET+(HEIGHT-1)*STRIDE+WIDTH*4>4096):
        raise ValueError('Raster pixels exceed the owned result page')


def sources():
    d=bytearray().join(struct.pack('<Q',0x4f47454e56545800^i) for i in range(512))
    for i,c in enumerate(vertex.CORNERS):struct.pack_into('<4f',d,i*16,*c)
    struct.pack_into('<22I',d,64,*INSTANCE)
    # Normalize through a 32x32 viewport so integer positions are exact. The
    # independent physical framebuffer/scissor still covers only 19x17 pixels.
    struct.pack_into('<16f',d,512,1/16,-1/16,0,0,1,1,1,1,16,-16,.5,0,16,16,.5,0)
    struct.pack_into('<4f',d,576,1,0,0,0)
    struct.pack_into('<16I',d,640,*([0xffffffff]*16))
    return bytes(d)


def outputs():
    d=bytearray().join(struct.pack('<Q',0x4f47454e54494c00^(2048+i)) for i in range(512))
    for i,c in enumerate(vertex.CORNERS):
        struct.pack_into('<4f',d,i*16,3+c[0]*13,4+c[1]*11,.5,1)
        struct.pack_into('<32f',d,64+i*128,*c,3,4,13,11,1,0,0,1,1,0,0,1,
                         0,0,0,0,0,0,0,0,4,6,14,13,0,1,1,-1)
    return bytes(d)


def pixels():
    f=Fragment((port.ROOT/'kernel/src/drivers/shaders/ui.frag.tgsi').read_text())
    data=bytearray()
    for y in range(HEIGHT):
        for x in range(WIDTH):
            color=None
            if 3<=x<16 and 4<=y<15:
                ins=[((x+.5-3)/13,(y+.5-4)/11,0.,1.),(3.,4.,13.,11.),
                     (1.,0.,0.,1.),(1.,0.,0.,1.),(0.,)*4,(0.,)*4,(4.,6.,14.,13.),(0.,1.,1.,-1.)]
                color=f.evaluate(ins,[(1.,0.,0.,0.)],lambda *args:(1.,)*4)
            data.extend(unorm(color) if color is not None else bytes((0,255,0,255)))
    return bytes(data)


def bindings():
    validate_layout()
    t=load_v6()[0];d=bytearray(4096)
    def put(offset,name,fields,size):d[offset:offset+size]=pack(t,name,fields).to_bytes(size,'little')
    for i,(at,typ) in enumerate(((0,'Vertex'),(192,'Tiler'),(448,'Fragment'))):
        put(at,'Job Header',{'Is 64b':1,'Type':enum(t,'Job Type',typ),'Index':i+1,'Suppress Prefetch':1},32)
    for job in (0,192):put(job+32,'Invocation',{'Invocations':3,'Workgroups Z shift':32,'Thread group split':2},8)
    put(40,'Compute Job Parameters',{'Job Task Split':5},24)
    put(64,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,'Instance Size':1,'Instance Primitive Size':1,
        'Uniform buffers':0x100300,'State':0x100200,'Thread Storage':0x1002c0,
        'Attributes':0x100340,'Attribute buffers':0x100380,'Varyings':0x1003c0,'Varying buffers':0x100480},128)
    put(232,'Primitive',{'Draw mode':enum(t,'Draw Mode','Triangle strip'),'First provoking vertex':1,
        'Low Depth Cull':1,'High Depth Cull':1,'Job Task Split':6,'Index count':4},24)
    put(256,'Primitive Size',{'Constant':0x3f800000},8)
    put(264,'Tiler Pointer',{'Address':0x105040},8)
    put(320,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,'Instance Size':1,'Instance Primitive Size':1,
        'Position':0x104000,'Uniform buffers':0x100310,'Textures':0x100500,'Samplers':0x100520,
        'State':0x100240,'Varying buffers':0x100480,'Varyings':0x100440,'Viewport':0x1004c0,'Thread Storage':0x1002c0},128)
    # Existing qualified opaque fragment renderer state and blend, relocated.
    material=materials.bindings();d[576:656]=material[2048:2128]
    struct.pack_into('<Q',d,576,0x103600)
    put(512,'Renderer State',{'Shader':pack(t,'Shader',{'Shader':0x103000,'Attribute count':8,'Varying count':9}),
        'Properties':pack(t,'Renderer Properties',{'Uniform buffer count':2}),
        'Preload':pack(t,'Preload',{'Vertex':pack(t,'Vertex Preload',{'Vertex ID':1,'Instance ID':1})})},64)
    put(704,'Local Storage',{'WLS Instances':0x80000000},32)
    for off,ptr,entries in ((768,0x101200,2),(776,0x101220,2),(784,0x101240,1)):
        put(off,'Uniform Buffer',{'Pointer':ptr,'Entries':entries},8)
    vertex_reference=vertex.bindings();d[832:896]=vertex_reference[704:768];d[896:944]=vertex_reference[832:880]
    for i in range(9):
        put(960+i*8,'Attribute',{'Buffer index':1 if i==0 else 0,
            'Format':enum(t,'Format','Snap 4' if i==0 else 'RGBA32F')<<12|0x688,'Offset':0 if i==0 else (i-1)*16},8)
    for i in range(8):put(1088+i*8,'Attribute',{'Buffer index':0,'Offset':i*16,
        'Format':enum(t,'Format','RG32F' if i==0 else 'RGBA32F')<<12|(0xb08 if i==0 else 0x688)},8)
    for i,(ptr,stride,size) in enumerate(((0x104040,128,512),(0x104000,16,64),(0,0,0))):
        put(1152+i*16,'Attribute Buffer',{'Type':1,'Divisor':1,'Pointer':ptr,'Stride':stride,'Size':size},16)
    put(1216,'Viewport',{'Minimum X':0xff800000,'Minimum Y':0xff800000,'Maximum X':0x7f800000,
        'Maximum Y':0x7f800000,'Maximum Z':0x3f800000,'Scissor Maximum X':18,'Scissor Maximum Y':16},32)
    put(1280,'Texture',{'Type':2,'Dimension':enum(t,'Texture Dimension','2D'),
        'Format':enum(t,'Format','RGBA8 UNORM')<<12|0x688,'Width':1,'Height':1,'Swizzle':0x688,
        'Texel ordering':enum(t,'Texture Layout','Linear'),'Levels':1,'Sample count':1,
        'Surfaces':0x100540,'Array size':1,'Depth':1},32)
    put(1312,'Sampler',{'Type':1,**{f'Wrap Mode {a}':9 for a in 'RTS'},'Round to nearest even':1,
        'Normalized Coordinates':1,'Clamp integer array indices':1,'Minify nearest':1,'Magnify nearest':1,'Maximum anisotropy':1},32)
    put(1344,'Surface With Stride',{'Pointer':0x101280,'Row stride':64,'Surface stride':64},16)
    # Framebuffer and fragment payload match the common clear encoder, adding
    # its typed tiler context. Sample 0 and origin are both (0.5,0.5).
    struct.pack_into('<Q',d,1664,0x00800080);struct.pack_into('<Q',d,1792,0x00800080)
    put(480,'Fragment Job Payload',{'Bound Max X':1,'Bound Max Y':1,'Framebuffer':0x100581},32)
    d[1408:1600]=framebuffer(t,WIDTH,HEIGHT,STRIDE,0x102100,0x100680,0xff00ff00).to_bytes(192,'little')
    struct.pack_into('<Q',d,1464,0x105040)
    return bytes(d)


def run():
    validate_layout()
    vertex.code_reference();materials.code_reference()
    for suffix,expected in (('bindings',bindings()),('inputs',sources()),('outputs',outputs()),('rgba',pixels())):
        if (DIRECTORY/('compositor-raster.'+suffix)).read_bytes()!=expected:
            raise ValueError('Raster fixture differs from independent reference: '+suffix)
    return {'kind':'pinned-gpu-compositor-raster-probe-abi','passed':True,
            'checked_pixels':WIDTH*HEIGHT,'checked_vertices':4,'device_mutations':False,
            'native_hardware_tested':False,'accelerated_ready':False}
