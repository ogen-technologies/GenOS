"""Independent v6 tile-clear descriptors; no USB, GPU or display access."""
import hashlib
import struct
import port
from gpu_descriptors import load_v6,pack,enum


def framebuffer(tree, width, height, stride, target, samples, color, *, bgra=False):
    parameters=pack(tree,'Framebuffer Parameters',{
        'Width':width,'Height':height,'Bound Max X':width-1,'Bound Max Y':height-1,
        'Sample Locations':samples,'Sample Count':1,
        'Sample Pattern':enum(tree,'Sample Pattern','Single-sampled'),
        'Effective Tile Size':256,'Render Target Count':1,'Color Buffer Allocation':1024,
        'Tie-Break Rule':enum(tree,'Tie-Break Rule','MINUS_180_IN_0_OUT'),
        'Z Internal Format':enum(tree,'Z Internal Format','D24')})
    target=pack(tree,'Render Target',{
        'Internal Format':enum(tree,'Color Buffer Internal Format','R8G8B8A8'),
        'Write Enable':1,'Writeback Format':enum(tree,'Color Format','R8G8B8A8'),
        'Writeback Block Format':enum(tree,'Block Format','Linear'),
        'Dithering Enable':1,'Swizzle':(2|(1<<3)|(0<<6)|(3<<9)) if bgra else (0|(1<<3)|(2<<6)|(3<<9)),'Clean Pixel Write Enable':1,
        'RGB':pack(tree,'RT Buffer',{'Base':target,'Row Stride':stride}),
        'Clear':pack(tree,'RT Clear',{f'Color {c}':color for c in range(4)})})
    return parameters|(target<<1024)


def reference(source=None, *, raster_v2=False):
    tree,lock,raw=source if source is not None else load_v6()
    nonce=0x0123456789abcdef
    value=nonce^0x4f47454e47505531
    rgb=((value>>32)^value)&0xffffff
    colors=[rgb|0xff000000,(rgb^0xffffff)|0xff000000]
    layouts=[(17,17,128,256),(13,19,64,2496)] if raster_v2 else [(16,16,64,256),(16,16,64,2304)]
    page=[0x4f47454e444d4100^(2560+i) for i in range(512)]
    def put(offset,packed,size):
        page[offset//8:(offset+size)//8]=struct.unpack('<'+'Q'*(size//8),packed.to_bytes(size,'little'))
    for i in range(3):
        header=pack(tree,'Job Header',{'Is 64b':1,'Type':enum(tree,'Job Type','Null' if i==0 else 'Fragment'),
            'Index':i+1,'Suppress Prefetch':1})
        payload=0 if i==0 else pack(tree,'Fragment Job Payload',{
            'Bound Max X':(layouts[i-1][0]-1)//16,
            'Bound Max Y':(layouts[i-1][1]-1)//16,
            'Framebuffer':0x100000+i*256|1})
        put(i*64,header|(payload<<256),64)
    for i,color in enumerate(colors):
        width,height,stride,offset=layouts[i]
        put((i+1)*256,framebuffer(tree,width,height,stride,0x102000+offset,0x100400,color),192)
    for i in range(32):page[128+i]=0x00800080 if i in (0,16) else 0
    return page,{'mesa_commit':lock['commit'],'xml_sha256':hashlib.sha256(raw).hexdigest(),
        'public_nonce':nonce,'colors_rgba8':colors,
        'surfaces':[{'width':w,'height':h,'stride':s,'offset':o} for w,h,s,o in layouts],
        'surface_count':2,'shader_executed':False,'tiler_used':False,'scanout_used':False}


def layout_reference(tree, *, bgra=False):
    # These are ABI cases, not new native GPU allocations or measured modes.
    cases=[(1,1,64,64,0), (15,17,64,128,0xffffffff),
           (17,15,128,256,0x7f123456), (31,33,192,512,0xffa01234),
           (16,16,64,256,0xff9f98f7), (480,800,1920,64,0x11223344),
           (800,1280,3200,256,0xffabcdef), (1080,2400,4352,4096,0xff112233),
           (1440,3120,5760,256,0xff234567), (2160,3840,8640,256,0xff345678),
           (8192,1,32768,64,0x01020304), (1,8192,64,64,0xff010203),
           (65536,1,262144,64,0x11223344), (1,65536,64,64,0xff112233)]
    rows=[]
    for width,height,stride,offset,color in cases:
        fb=framebuffer(tree,width,height,stride,0x200000+offset,0x100400,color,bgra=bgra)
        payload=pack(tree,'Fragment Job Payload',{
            'Bound Max X':(width-1)//16,'Bound Max Y':(height-1)//16,'Framebuffer':0x100101})
        rows.append([width,height,stride,offset,color,
            *struct.unpack('<24Q',fb.to_bytes(192,'little')),
            *struct.unpack('<4Q',payload.to_bytes(32,'little'))])
    return rows


def run():
    source=load_v6()
    words,detail=reference(source)
    golden=[int(v,16) for v in (port.BOARD/'reference/gpu-clear-descriptors.hex').read_text().split()]
    if words!=golden:raise ValueError('Rust tile-clear fixture differs from pinned v6 ABI')
    raster,detail=reference(source,raster_v2=True)
    golden=[int(v,16) for v in (port.BOARD/'reference/gpu-clear-raster-v2.hex').read_text().split()]
    if raster!=golden:raise ValueError('Rust multi-tile fixture differs from pinned v6 ABI')
    layouts=layout_reference(source[0])
    expected=[[int(v,16) for v in line.split()] for line in
        (port.BOARD/'reference/gpu-clear-layouts.hex').read_text().splitlines()]
    if layouts!=expected:raise ValueError('Rust surface layouts differ from pinned v6 ABI')
    bgra=layout_reference(source[0],bgra=True)
    expected_bgra=[[int(v,16) for v in line.split()] for line in
        (port.BOARD/'reference/gpu-clear-bgra-layouts.hex').read_text().splitlines()]
    if bgra!=expected_bgra:raise ValueError('BGRA writeback differs from pinned v6 ABI')
    return {'schema':2,'kind':'pinned-gpu-clear-descriptor-abi','passed':True,
        'device_mutations':False,'native_hardware_tested':False,'pixels_verified':False,
        'accelerated_ready':False,'descriptor_abi':detail,'layout_cases':len(layouts),'bgra_layout_cases':len(bgra),
        'native_surface_count':2,'native_checked_pixels':536,'result_version':2}
