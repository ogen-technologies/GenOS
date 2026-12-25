"""Independent fixed fragment bindings from the pinned v6 XML and compiler.

Only the registered constant fragment is admitted. This never admits arbitrary
machine code, application shaders, a scanout, or a permanent accelerated image.
"""
import hashlib
import json
import struct
import port
from gpu_descriptors import load_v6, pack, enum
from gpu_clear_check import reference as clear_reference, framebuffer

CODE_SHA = '4b1a8536de13143ac9cb45d722318e588f7f8c7eabc5b331a69ccc48b6096e16'
SAMPLED_SHA = '4dff8f821a3a304d2a80c34573ba0b7b8085a2d376a3f5e359d7a74a15947074'


def code_reference(*, sampled=False):
    profile='diagnostic-sampled' if sampled else 'diagnostic-flat'
    digest=SAMPLED_SHA if sampled else CODE_SHA
    directory=port.BOARD/'port/src/gpu/shaders'
    code=(directory/(profile+'.bin')).read_bytes()
    manifest=json.loads((directory/(profile+'.origin.json')).read_text())
    shader=manifest['shaders'][profile+'.frag.tgsi']
    if (len(code)!=192 or hashlib.sha256(code).hexdigest()!=digest
            or shader['code_sha256']!=digest or manifest['requested_gpu_id']!=0x60a00002
            or manifest['profile']!=profile or manifest['reproducible'] is not True):
        raise ValueError('Exact reproducible diagnostic fragment required')
    expected={'bytes':192,'product':0x6000,'stage':'fragment','work_registers':64,
              'tls_bytes':0,'wls_bytes':0,'first_tag':0,'ubo_count':int(sampled),'sampler_count':int(sampled),
              'attribute_count':0,'sysval_ubo':int(sampled),'sysvals':[],'entry':0}
    if any(shader.get(k)!=v for k,v in expected.items()):
        raise ValueError('Constant fragment metadata changed')
    native={'schema':1,'preload':[0,1<<28],'texture_count':int(sampled),'push_count':0,'ubo_mask':int(sampled),
            'contains_barrier':sampled,'writes_global':False,'varying_inputs':[[32,14]] if sampled else [], 'varying_outputs':[],
            'fragment':dict.fromkeys(('writes_depth','writes_stencil','writes_coverage','can_discard','sample_shading'),False),
            'blend':[{'type':160,'format':1,'return_offset':0}]+[{'type':0,'format':0,'return_offset':0} for _ in range(7)]}
    native['fragment']['outputs_written']=1
    if shader['native']!=native:raise ValueError('Unreviewed native fragment bindings')
    source=port.ROOT/'tools/gpu-shaders/sources'/(profile+'.frag.tgsi')
    if hashlib.sha256(source.read_bytes()).hexdigest()!=shader['source_sha256']:
        raise ValueError('Constant source differs from embedded program')
    return {'code_sha256':digest,'bytes':192,'gpu_id':0x60a00002,
            'compiler_binary_sha256':manifest['compiler']['binary_sha256']}


def reference(source=None):
    source=load_v6() if source is None else source
    tree=source[0]
    page,_=clear_reference(source,raster_v2=True)
    def put(offset,value,size):
        page[offset//8:(offset+size)//8]=struct.unpack('<'+'Q'*(size//8),value.to_bytes(size,'little'))
    # Fields come from pan_fb_preload.c / pan_shader.h, v6 branch, no TLS,
    # textures, samplers, varyings or push uniforms in the compiled fragment.
    stencil=pack(tree,'Stencil',{'Compare Function':enum(tree,'Func','Always'),
        'Stencil Fail':enum(tree,'Stencil Op','Replace'),'Depth Fail':enum(tree,'Stencil Op','Replace'),
        'Depth Pass':enum(tree,'Stencil Op','Replace'),'Mask':255})
    props=pack(tree,'Renderer Properties',{'Depth source':enum(tree,'Depth Source','Fixed function'),
        'Allow forward pixel to kill':1,'Allow forward pixel to be killed':1,
        'Pixel kill operation':enum(tree,'Pixel Kill','Force Early'),
        'ZS update operation':enum(tree,'Pixel Kill','Strong Early')})
    rsd=pack(tree,'Renderer State',{
        'Shader':pack(tree,'Shader',{'Shader':0x103000}), 'Properties':props,
        'Multisample, Misc':pack(tree,'Multisample, Misc',{'Sample mask':65535,'Depth function':enum(tree,'Func','Always')}),
        'Stencil Mask, Misc':pack(tree,'Stencil Mask, Misc',{'Stencil mask front':255,'Stencil mask back':255}),
        'Stencil front':stencil,'Stencil back':stencil,
        'Preload':pack(tree,'Preload',{'Fragment':pack(tree,'Fragment Preload',{'Coverage':1})})})
    function=pack(tree,'Blend Function',{'A':enum(tree,'Blend Operand A','Src'),
        'B':enum(tree,'Blend Operand B','Src'),'C':enum(tree,'Blend Operand C','Zero')})
    # panfrost_dithered_format_from_pipe_format uses the TILEBUFFER format,
    # not the texture format RGBA8_UNORM. pan_format.c MALI_BLEND_PU_R8G8B8A8.
    fmt=(enum(tree,'Format','RGBA8 TB')<<12)|(0|(1<<3)|(2<<6)|(3<<9))
    blend=pack(tree,'Blend',{'Enable':1,'Round to FB precision':1,
        'Equation':pack(tree,'Blend Equation',{'RGB':function,'Alpha':function,'Color Mask':15}),
        'Internal':pack(tree,'Internal Blend',{'Mode':enum(tree,'Blend Mode','Opaque'),
            'Fixed-Function':pack(tree,'Blend Fixed-Function',{'Num Comps':4,'RT':0,
                'Conversion':pack(tree,'Internal Conversion',{'Memory Format':fmt,
                    'Register Format':enum(tree,'Register File Format','F32')})})})})
    put(2048,rsd,64);put(2112,blend,16)
    put(2240,pack(tree,'Local Storage',{'WLS Instances':0x80000000}),32)
    for i,(w,h,stride,offset) in enumerate([(17,17,128,256),(13,19,64,2496)]):
        dcd=1280+i*384;viewport=2176+i*32;coords=2304+i*64
        fb=framebuffer(tree,w,h,stride,0x102000+offset,0x100400,0xff00ff00)
        fb|=pack(tree,'Framebuffer Parameters',{'Pre Frame 0':enum(tree,'Pre Post Frame Shader Mode','Always'),
            'Frame Shader DCDs':0x100000+dcd})
        put(256+i*256,fb,192)
        put(dcd,0,384)
        put(dcd,pack(tree,'Draw',{'Four Components Per Vertex':1,'Draw Descriptor Is 64b':1,
            'Instance Size':1,'Instance Primitive Size':1,'Position':0x100000+coords,
            'State':0x100800,'Viewport':0x100000+viewport,'Thread Storage':0x1008c0}),128)
        vp=pack(tree,'Viewport',{'Minimum X':0xff800000,'Minimum Y':0xff800000,
            'Maximum X':0x7f800000,'Maximum Y':0x7f800000,'Minimum Z':0,'Maximum Z':0x3f800000,
            'Scissor Maximum X':w-1,'Scissor Maximum Y':h-1})
        put(viewport,vp,32)
        positions=struct.pack('<16f',0,0,0,1,w,0,0,1,0,h,0,1,w,h,0,1)
        put(coords,int.from_bytes(positions,'little'),64)
    return page


def run():
    from gpu_texture_check import run as texture_abi
    from gpu_geometry_check import run as geometry_abi
    from gpu_tiler_check import run as tiler_abi
    detail=code_reference()
    expected=[int(w,16) for w in (port.BOARD/'reference/gpu-flat-fragment.hex').read_text().split()]
    if reference()!=expected:raise ValueError('Fragment fixture differs from pinned v6 descriptors')
    return {'schema':1,'kind':'pinned-gpu-flat-fragment-abi','passed':True,
            'device_mutations':False,'native_hardware_tested':False,'accelerated_ready':False,
            'shader':detail,'variable_textures':texture_abi(),'quad_inputs':geometry_abi(),
            'tiler_workspace':tiler_abi(),
            'gpu_rx_code_page_bytes':4096,'guarded_code_reservation_bytes':12288,
            'native_checked_pixels':536,'scanout_used':False,'tiler_used':False}
