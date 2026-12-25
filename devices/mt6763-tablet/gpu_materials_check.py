"""Fixed rounded-gradient/glass system shaders, public host-only reference.

The native test embeds this checked command page rather than rebuilding an
identical immutable layout on every boot. No runtime application command may
enter it. The shared variable-size renderer will require its own encoder.
"""
import hashlib
import json
import struct
import port
import gpu_effects_check as effects
from gpu_fragment_reference import Fragment,texture,unorm

PROGRAMS={
    'ui.frag.tgsi':(1936,'8cb113a6e24e425372e3eb6d6b689fb8f36af31c21a32d512c31a7bdf3b5e07b'),
    'glass.frag.tgsi':(2112,'ef739c54e3971bf004d88af0563fdc045c1646012ac95d23c88634c02775de2e'),
}


def inputs(surface,x,y):
    w,h,_,_=effects.LAYOUTS[surface]
    return [((x+.5)/w,(y+.5)/h,0.,1.),(0.,0.,float(w),float(h)),
            (.125,.25,.5,.75),(.75,.5,.125,.5),
            # Radius six exercises the widened radius/2 crown (three pixels).
            # Thickness is the shared Q8 integer result, normalized by ui.vert.
            (6.,1305/256,3.,.85) if surface else (4.,0.,0.,0.),
            (32/255,96/255,0.,0.) if surface else (0.,)*4,
            (0.,0.,float(w),float(h)),(0.,0.,1.,1.)]


def source_pixel(surface,x,y):
    return (94,102,114,255) if surface==0 else (20+x*7+y*2,40+x*3+y*5,100+x*4+y*3,255)


def code_reference():
    folder=port.BOARD/'port/src/gpu/shaders'
    manifest=json.loads((folder/'compositor-effects.origin.json').read_text())
    # Revalidate bundle/compiler/source identity already used by the effects.
    effects.code_reference()
    for name,(size,digest) in PROGRAMS.items():
        shader=manifest['shaders'][name];code=(folder/name.replace('.tgsi','.bin')).read_bytes()
        if len(code)!=size or hashlib.sha256(code).hexdigest()!=digest or shader['code_sha256']!=digest:
            raise ValueError('System material binary differs')
        expected={'bytes':size,'product':0x6000,'stage':'fragment','work_registers':64,
            'tls_bytes':0,'wls_bytes':0,'first_tag':0,'ubo_count':1,'sampler_count':2 if name=='glass.frag.tgsi' else 1,
            'attribute_count':0,'sysval_ubo':1,'sysvals':[],'entry':0}
        if any(shader.get(k)!=v for k,v in expected.items()):raise ValueError('Unreviewed material resources')
        native=shader['native']
        varyings=[[32,14],[33,16],[34,16],[35,16],[36,16],[37,15],[38,16],[39,16]]
        if name=='glass.frag.tgsi':varyings[3]=[0,0];varyings[5]=[37,14]
        reference=json.loads(json.dumps(manifest['shaders']['layer.frag.tgsi']['native']))
        reference.update(ubo_mask=1,varying_inputs=varyings)
        if name=='glass.frag.tgsi':reference['texture_count']=2
        if native!=reference:raise ValueError('Unreviewed material bindings')
        # Preserve measured diagnostic pixels and their exact source. Runtime
        # liquid glass is a separate bundle checked by gpu_program_check.
        source=(port.BOARD/'reference/shaders/glass-v1.frag.tgsi' if name=='glass.frag.tgsi'
                else port.ROOT/'kernel/src/drivers/shaders'/name)
        if hashlib.sha256(source.read_bytes()).hexdigest()!=shader['source_sha256']:
            raise ValueError('Material source and code differ')
    return {'programs':{k:v[1] for k,v in PROGRAMS.items()},'code_bytes':sum(v[0] for v in PROGRAMS.values()),'code_offsets':[0,1984]}


def bindings():
    page=effects.reference()
    def put(offset,raw):
        page[offset//8:(offset+len(raw))//8]=struct.unpack('<'+'Q'*(len(raw)//8),raw)
    for i in range(2):
        # Same validated eight-varying descriptor layout; both programs use
        # one UBO and may discard. Programs occupy disjoint RX byte ranges.
        page[effects.STATES[i]//8]=0x103000+i*1984
        page[effects.STATES[i]//8+2]=0x00910a01
        page[(1280+i*384)//8+3]=0x100000+effects.UBO
        page[effects.SAMPLERS[i]//8]=0x06299901
        for vertex in range(4):
            attributes=inputs(i,0,0)
            attributes[0]=(float(vertex&1),float(vertex>>1),0.,1.)
            for a,value in enumerate(attributes):
                put(effects.VERTICES[i]+vertex*128+a*16,struct.pack('<4f',*value))
    put(effects.UNIFORMS,struct.pack('<4f',1.,0.,0.,0.))
    # The unused 768..928 command-page gap holds two contiguous sampler and
    # texture descriptors. They address the existing sharp/filtered pixels;
    # the code page and source reservation do not grow.
    page[effects.STATES[1]//8+1]=(8<<48)|(2<<16)|2
    page[(1664+32)//8]=0x100000+832
    page[(1664+40)//8]=0x100000+768
    for slot,surface in enumerate((1,0)):
        for dst,src,size in ((768+slot*32,effects.SAMPLERS[surface],32),
                             (832+slot*32,effects.TEXTURES[surface],32),
                             (896+slot*16,effects.SURFACES[surface],16)):
            page[dst//8:(dst+size)//8]=page[src//8:(src+size)//8]
        # Texture's surface descriptor pointer is its third u64 word.
        page[(832+slot*32)//8+2]=0x100000+896+slot*16
    return struct.pack('<512Q',*page)


def pixels():
    result=bytearray();mask=bytearray()
    for i,name in enumerate(PROGRAMS):
        shader=Fragment((port.ROOT/'kernel/src/drivers/shaders'/name).read_text())
        w,h,_,_=effects.LAYOUTS[i]
        sample=texture(w,h,lambda x,y:source_pixel(i,x,y),linear=True)
        filtered=texture(17,17,lambda x,y:source_pixel(0,x,y),linear=True)
        for y in range(h):
            for x in range(w):
                color=shader.evaluate(inputs(i,x,y),[(1.,0.,0.,0.)],(sample,filtered))
                mask.append(int(color is not None))
                result.extend(unorm(color) if color is not None else bytes((0,255,0,255)))
    return bytes(result),bytes(mask)


def run():
    detail=code_reference();folder=port.BOARD/'port/src/gpu/shaders'
    rgba,mask=pixels()
    for name,expected in (('bindings',bindings()),('rgba',rgba),('mask',mask)):
        if (folder/('compositor-materials.'+name)).read_bytes()!=expected:
            raise ValueError('Material reference differs: '+name)
    return {'schema':1,'kind':'pinned-gpu-compositor-materials-abi','passed':True,
            'device_mutations':False,'native_hardware_tested':False,'accelerated_ready':False,
            'programs':detail,'checked_pixels':536,'rgba_tolerance':1,
            'discard_and_padding_exact':True,'total_private_bytes':65536,
            'scanout_used':False,'tiler_used':False}
