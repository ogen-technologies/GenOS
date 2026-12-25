"""Offline native system pipeline ABI, using pinned XML/compiler provenance.

No upload, USB operation or hardware qualification. These states are consumed
by the scene encoder, not an alternative diagnostic shader language.
"""
import hashlib
import json
import struct
import port
from gpu_descriptors import load_v6, pack, enum

PROGRAMS = (
    ('ui.vert',0,1520,2,0,False),
    ('ui.frag',1536,1936,1,1,True),
    ('texture.frag',3520,800,1,1,True),
    ('layer.frag',4352,384,0,1,True),
    ('backdrop.frag',4736,704,0,2,False),
    ('glass.frag',5440,2144,1,2,True),
    ('blur.frag',7616,1760,1,1,False),
)


def reference():
    t=load_v6()[0]; rows=[]
    for index,(name,offset,_,ubos,textures,discard) in enumerate(PROGRAMS):
        vertex=index==0; opaque=name=='backdrop.frag'; layer=name=='layer.frag'
        props={'Uniform buffer count':ubos}
        fields={'Shader':pack(t,'Shader',{'Shader':0x200000+offset,'Sampler count':textures,
            'Texture count':textures,'Varying count':9 if vertex else 8,'Attribute count':8 if vertex else 0})}
        if vertex:
            fields['Preload']=pack(t,'Preload',{'Vertex':pack(t,'Vertex Preload',{'Vertex ID':1,'Instance ID':1})})
        else:
            props.update({'Depth source':enum(t,'Depth Source','Fixed function'),'Shader contains barrier':1,
                'Shader modifies coverage':int(discard),'Allow forward pixel to kill':int(opaque),
                'Allow forward pixel to be killed':1,'Pixel kill operation':enum(t,'Pixel Kill','Force Early'),
                'ZS update operation':enum(t,'Pixel Kill','Strong Early')})
            stencil=pack(t,'Stencil',{'Compare Function':enum(t,'Func','Always'),
                **{field:enum(t,'Stencil Op','Replace') for field in ('Stencil Fail','Depth Fail','Depth Pass')},'Mask':255})
            fields.update({'Multisample, Misc':pack(t,'Multisample, Misc',{'Sample mask':65535,'Depth function':enum(t,'Func','Always')}),
                'Stencil Mask, Misc':pack(t,'Stencil Mask, Misc',{'Stencil mask front':255,'Stencil mask back':255}),
                'Stencil front':stencil,'Stencil back':stencil,
                'Preload':pack(t,'Preload',{'Fragment':pack(t,'Fragment Preload',{'Coverage':1})})})
        fields['Properties']=pack(t,'Renderer Properties',props)
        raw=pack(t,'Renderer State',fields).to_bytes(64,'little')
        if not vertex:
            def function(kind):
                a,b,c,invert={'replace':('Src','Src','Zero',0),
                    'straight':('Dest','Src Minus Dest','Src Alpha',0),
                    'premultiplied':('Src','Dest','Src Alpha',1)}[kind]
                return pack(t,'Blend Function',{'A':enum(t,'Blend Operand A',a),
                    'B':enum(t,'Blend Operand B',b),'C':enum(t,'Blend Operand C',c),'Invert C':invert})
            blend=pack(t,'Blend',{'Enable':1,'Load Destination':int(not opaque),'Round to FB precision':1,
                'Equation':pack(t,'Blend Equation',{'RGB':function('replace' if opaque else 'premultiplied' if layer else 'straight'),
                    'Alpha':function('replace' if opaque else 'premultiplied'),'Color Mask':15}),
                'Internal':pack(t,'Internal Blend',{'Mode':enum(t,'Blend Mode','Opaque' if opaque else 'Fixed-Function'),
                    'Fixed-Function':pack(t,'Blend Fixed-Function',{'Num Comps':4,'RT':0,
                        'Conversion':pack(t,'Internal Conversion',{'Memory Format':(enum(t,'Format','RGBA8 TB')<<12)|0x688,
                            'Register Format':enum(t,'Register File Format','F32')})})})})
            raw+=blend.to_bytes(16,'little')
        rows.append(' '.join(f'{v:016x}' for v in [index,*struct.unpack('<'+'Q'*(len(raw)//8),raw)]))
    return '\n'.join(rows)+'\n'


def run():
    from gpu_vertex_check import code_reference as vertex
    from gpu_materials_check import code_reference as materials
    vertex(); materials()
    folder=port.BOARD/'port/src/gpu/shaders'
    manifest=json.loads((folder/'compositor-current.origin.json').read_text())
    if manifest['hardware_qualified'] or manifest['runtime_loadable']:
        raise ValueError('Offline compiler provenance must not manufacture native qualification')
    digests={'texture.frag':'fbb900e15b18264f7e8a9573d9575cb468dff438e868a8d0528e5fe949cfa11e',
        'backdrop.frag':'0a74bd57827a002828db65c8f59af9a9e6b7efe8cdd4923826f0908277d63f02'}
    for name,offset,size,ubos,textures,discard in PROGRAMS:
        code=(folder/('glass-liquid.frag.bin' if name=='glass.frag' else name+'.bin')).read_bytes(); meta=manifest['shaders'][name+'.tgsi']
        if (len(code)!=size or hashlib.sha256(code).hexdigest()!=meta['code_sha256']
                or (name in digests and meta['code_sha256']!=digests[name])
                or hashlib.sha256((port.ROOT/'kernel/src/drivers/shaders'/(name+'.tgsi')).read_bytes()).hexdigest()!=meta['source_sha256']
                or meta['ubo_count']!=ubos or meta['sampler_count']!=textures
                or meta['tls_bytes'] or meta['wls_bytes'] or meta['work_registers']!=64
                or meta['native']['writes_global'] or offset%64 or offset+size>12288):
            raise ValueError('Unreviewed system program '+name)
        native=meta['native']
        if name!='ui.vert' and (native['fragment']['can_discard']!=discard
                or native['fragment']['outputs_written']!=1
                or any(native['fragment'][k] for k in ('writes_depth','writes_stencil','writes_coverage','sample_shading'))):
            raise ValueError('Unreviewed system fragment side effects')
    if (port.BOARD/'reference/gpu-system-programs.hex').read_text()!=reference():
        raise ValueError('System renderer states differ from pinned v6 ABI')
    return {'kind':'native-system-programs','passed':True,'programs':7,'code_mapping_bytes':12288,
        'used_bytes':9408,'device_mutations':False,'hardware_qualified':False,'accelerated_ready':False}
