"""Pinned v6 ABI oracle for the trusted sampled fragment, without USB access."""
import struct
import port
from gpu_descriptors import load_v6, pack, enum
from gpu_shader_check import reference as flat_reference, code_reference


def reference(source=None):
    source=load_v6() if source is None else source
    tree=source[0]
    page=flat_reference(source)
    def put(offset,value,size):
        page[offset//8:(offset+size)//8]=struct.unpack('<'+'Q'*(size//8),value.to_bytes(size,'little'))
    shader=pack(tree,'Shader',{'Shader':0x103000,'Sampler count':1,'Texture count':1,'Varying count':1})
    put(2048,shader,16)
    # Preserve the proven colour/depth/stencil controls. Add the two fields
    # required by the compiler, independently encoded from the v6 schema.
    page[2056//8+1]|=pack(tree,'Renderer Properties',{'Uniform buffer count':1,'Shader contains barrier':1})
    put(2432,pack(tree,'Sampler',{'Type':1,
        **{f'Wrap Mode {axis}':enum(tree,'Wrap Mode','Clamp to Edge') for axis in 'RTS'},
        'Round to nearest even':1,'Clamp integer array indices':1,
        'Minify nearest':1,'Magnify nearest':1,'Maximum anisotropy':1}),32)
    fmt=(enum(tree,'Format','RG32F')<<12)|(0|(1<<3)|(4<<6)|(5<<9))
    put(2560,pack(tree,'Attribute',{'Buffer index':0,'Offset enable':0,'Format':fmt}),8)
    for i,(w,h,stride,offset) in enumerate([(17,17,128,256),(13,19,64,2496)]):
        texture=2464+i*32;surface=2528+i*16;varyings=2592+i*32
        uniforms=2688+i*16;ubos=2656+i*8;coords=2304+i*64;draw=1280+i*384
        extra=pack(tree,'Draw',{'Uniform buffers':0x100000+ubos,'Textures':0x100000+texture,
            'Samplers':0x100980,'Varying buffers':0x100000+varyings,'Varyings':0x100a00})
        for n in range(16):page[draw//8+n]|=(extra>>(n*64))&((1<<64)-1)
        put(texture,pack(tree,'Texture',{'Type':2,'Dimension':enum(tree,'Texture Dimension','2D'),
            'Format':(enum(tree,'Format','RGBA8 UNORM')<<12)|0x688,
            'Width':w,'Height':h,'Swizzle':0x688,'Texel ordering':enum(tree,'Texture Layout','Linear'),
            'Levels':1,'Sample count':1,'Surfaces':0x100000+surface,'Array size':1,'Depth':1}),32)
        put(surface,pack(tree,'Surface With Stride',{'Pointer':0x101000+offset,
            'Row stride':stride,'Surface stride':stride*h}),16)
        put(varyings,pack(tree,'Attribute Buffer',{'Type':enum(tree,'Attribute Type','1D'),
            'Pointer':0x100000+coords,'Stride':16,'Size':64,'Divisor':1}),16)
        put(varyings+16,pack(tree,'Attribute Buffer',{'Type':enum(tree,'Attribute Type','1D'),'Divisor':1}),16)
        put(ubos,pack(tree,'Uniform Buffer',{'Entries':1,'Pointer':0x100000+uniforms}),8)
        values=[1.,0.,1.,1.] if i==0 else [0.,1.,1.,1.]
        put(uniforms,int.from_bytes(struct.pack('<4f',*values),'little'),16)
    return page


def run():
    detail=code_reference(sampled=True)
    expected=[int(w,16) for w in (port.BOARD/'reference/gpu-sampled-fragment.hex').read_text().split()]
    if reference()!=expected:raise ValueError('Sampled bindings differ from pinned v6 ABI')
    return {'schema':1,'kind':'pinned-gpu-sampled-fragment-abi','passed':True,
        'device_mutations':False,'native_hardware_tested':False,'accelerated_ready':False,
        'shader':detail,'guarded_code_reservation_bytes':16384,'gpu_readonly_nx_source_bytes':4096,
        'native_checked_pixels':536,'scanout_used':False,'tiler_used':False}
