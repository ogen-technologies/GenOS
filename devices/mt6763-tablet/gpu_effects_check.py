"""Pinned compositor layer/blur bindings and CPU pixel reference, offline only.

Two real system fragments, no replacement shader and no application input.
The blur allows one UNORM8 unit per RGB channel for filtering/ISA rounding;
alpha, clipping, padding, descriptors, code and guards remain exact.
"""
import hashlib
import json
import math
import struct
import port
from gpu_descriptors import load_v6, pack, enum
from gpu_shader_check import reference as flat_reference

PROGRAMS = {
    'layer.frag.tgsi': (384, '3472b6b2ac52cb81536f522ae6d2f760b85822982f52a21796d9dd1c0e678266'),
    'blur.frag.tgsi': (1760, '83017f1e14c4bd027f09f083a2392947065d389eac5f4699ff0284fc61b98a0b'),
}
LAYOUTS = ((17, 17, 128, 256), (13, 19, 64, 2496))
SAMPLERS = (2432, 2464)
TEXTURES = (2496, 2528)
SURFACES = (2560, 2576)
ATTRIBUTES = (2592, 2656)
BUFFERS = (2720, 2752)
STATES = (2048, 2816)
VERTICES = (2944, 3456)
UBO = 2896
UNIFORMS = 2912


def code_reference():
    directory = port.BOARD/'port/src/gpu/shaders'
    manifest = json.loads((directory/'compositor-effects.origin.json').read_text())
    if (manifest['requested_gpu_id'] != 0x60a00002 or manifest['profile'] != 'compositor'
            or manifest['reproducible'] is not True or len(manifest['shaders']) != 7):
        raise ValueError('Exact reproducible system compositor bundle required')
    for i, (name, (size, digest)) in enumerate(PROGRAMS.items()):
        shader = manifest['shaders'][name]
        code = (directory/name.replace('.tgsi', '.bin')).read_bytes()
        if len(code) != size or hashlib.sha256(code).hexdigest() != digest or shader['code_sha256'] != digest:
            raise ValueError('System compositor fragment changed')
        expected = {'bytes': size, 'product': 0x6000, 'stage': 'fragment', 'work_registers': 64,
                    'tls_bytes': 0, 'wls_bytes': 0, 'first_tag': 0, 'ubo_count': i,
                    'sampler_count': 1, 'attribute_count': 0, 'sysval_ubo': i, 'sysvals': [], 'entry': 0}
        if any(shader.get(k) != v for k, v in expected.items()):
            raise ValueError('Compositor fragment resources changed')
        inputs = [[32, 14], [33, 16], [34, 16], [0, 0], [0, 0], [0, 0], [38, 16], [39, 16]]
        if i:
            inputs = [[32, 14]] + [[0, 0]]*6 + [[39, 16]]
        native = {'schema': 1, 'preload': [0, 1 << 28], 'texture_count': 1, 'push_count': 0,
                  'ubo_mask': i, 'contains_barrier': True, 'writes_global': False,
                  'varying_inputs': inputs, 'varying_outputs': [],
                  'fragment': dict.fromkeys(('writes_depth', 'writes_stencil', 'writes_coverage',
                                            'can_discard', 'sample_shading'), False),
                  'blend': [{'type': 160, 'format': 1, 'return_offset': 0}]
                           + [{'type': 0, 'format': 0, 'return_offset': 0}]*7}
        native['fragment'].update(can_discard=i == 0, outputs_written=1)
        if shader['native'] != native:
            raise ValueError('Unreviewed compositor fragment bindings')
        source = port.ROOT/'kernel/src/drivers/shaders'/name
        if hashlib.sha256(source.read_bytes()).hexdigest() != shader['source_sha256']:
            raise ValueError('Embedded code differs from current system shader')
    return {'code_bytes': sum(v[0] for v in PROGRAMS.values()),
            'programs': {k: v[1] for k, v in PROGRAMS.items()},
            'compiler_binary_sha256': manifest['compiler']['binary_sha256']}


def reference(source=None):
    source = load_v6() if source is None else source
    tree = source[0]
    validate_layout(tree)
    page = flat_reference(source)
    def put(offset, value, size):
        page[offset//8:(offset+size)//8] = struct.unpack('<'+'Q'*(size//8), value.to_bytes(size, 'little'))
    for i, (w, h, stride, offset) in enumerate(LAYOUTS):
        state = STATES[i]
        # Common opaque blend, stencil/depth and coverage preload. For the
        # clipping shader, pan_shader.h sets modifies_coverage and disables
        # forward kill (pan_allow_forward_pixel_to_kill, can_fpk=false).
        for n in range(10): page[state//8+n] = page[2048//8+n]
        put(state, pack(tree, 'Shader', {'Shader': 0x103000+i*512,
            'Sampler count': 1, 'Texture count': 1, 'Varying count': 8}), 16)
        props = {'Depth source': enum(tree, 'Depth Source', 'Fixed function'),
                 'Uniform buffer count': i, 'Shader contains barrier': 1,
                 'Shader modifies coverage': int(i == 0),
                 'Allow forward pixel to kill': i, 'Allow forward pixel to be killed': 1,
                 'Pixel kill operation': enum(tree, 'Pixel Kill', 'Force Early'),
                 'ZS update operation': enum(tree, 'Pixel Kill', 'Strong Early')}
        # 32-bit renderer properties with zero padding, no unrelated fields.
        put(state+16, pack(tree, 'Renderer Properties', props), 8)
        draw = 1280+i*384
        put(draw+24, 0x100000+UBO if i else 0, 8)
        put(draw+32, 0x100000+TEXTURES[i], 8)
        put(draw+40, 0x100000+SAMPLERS[i], 8)
        put(draw+56, 0x100000+state, 8)
        put(draw+80, 0x100000+BUFFERS[i], 8)
        put(draw+88, 0x100000+ATTRIBUTES[i], 8)
        put(SAMPLERS[i], pack(tree, 'Sampler', {'Type': 1,
            **{f'Wrap Mode {axis}': enum(tree, 'Wrap Mode', 'Clamp to Edge') for axis in 'RTS'},
            'Round to nearest even': 1, 'Normalized Coordinates': 1,
            'Clamp integer array indices': 1, 'Minify nearest': int(i == 0),
            'Magnify nearest': int(i == 0), 'Maximum anisotropy': 1}), 32)
        put(TEXTURES[i], pack(tree, 'Texture', {'Type': 2, 'Dimension': enum(tree, 'Texture Dimension', '2D'),
            'Format': (enum(tree, 'Format', 'RGBA8 UNORM') << 12) | 0x688,
            'Width': w, 'Height': h, 'Swizzle': 0x688, 'Texel ordering': enum(tree, 'Texture Layout', 'Linear'),
            'Levels': 1, 'Sample count': 1, 'Surfaces': 0x100000+SURFACES[i], 'Array size': 1, 'Depth': 1}), 32)
        put(SURFACES[i], pack(tree, 'Surface With Stride', {'Pointer': 0x101000+offset,
            'Row stride': stride, 'Surface stride': stride*h}), 16)
        for a in range(8):
            fmt = (enum(tree, 'Format', 'RG32F' if a == 0 else 'RGBA32F') << 12) | (0xb08 if a == 0 else 0x688)
            put(ATTRIBUTES[i]+a*8, pack(tree, 'Attribute', {'Buffer index': 0,
                'Format': fmt, 'Offset': a*16, 'Offset enable': 0}), 8)
        put(BUFFERS[i], pack(tree, 'Attribute Buffer', {'Type': enum(tree, 'Attribute Type', '1D'),
            'Pointer': 0x100000+VERTICES[i], 'Stride': 128, 'Size': 512, 'Divisor': 1}), 16)
        put(BUFFERS[i]+16, 1, 16)  # non-addressable prefetch terminator
        for vertex in range(4):
            attributes = [(float(vertex & 1), float(vertex >> 1), 0., 1.),
                          (0., 0., float(w), float(h)), (0., 0., 0., 0.5),
                          (0.,)*4, (0.,)*4, (0.,)*4,
                          (2., 3., 15., 14.), (0., 0., 1., 1.)]
            for a, value in enumerate(attributes):
                put(VERTICES[i]+vertex*128+a*16,
                    int.from_bytes(struct.pack('<4f', *value), 'little'), 16)
    put(UBO, pack(tree, 'Uniform Buffer', {'Entries': 1, 'Pointer': 0x100000+UNIFORMS}), 8)
    put(UNIFORMS, int.from_bytes(struct.pack('<4f', 1./13., 0., 0., 0.), 'little'), 16)
    return page


def validate_layout(tree):
    """Every descriptor has a distinct, aligned range in the one command page.

    The pre/post draw area includes two unused descriptors; keeping them zero
    and reserved avoids accidentally turning another object into a draw.
    """
    regions=[(0,192,64),(256,192,64),(512,192,64),(1024,256,64),
             (1280,384,64),(1664,384,64),(2176,32,32),(2208,32,32),
             (2240,32,64),(2304,64,64),(2368,64,64),(UNIFORMS,16,16)]
    for name,offsets,size in (('Sampler',SAMPLERS,32),('Texture',TEXTURES,32),
            ('Surface With Stride',SURFACES,16),('Attribute',ATTRIBUTES,64),
            ('Attribute Buffer',BUFFERS,32),('Renderer State',STATES,64),
            ('Uniform Buffer',(UBO,),8)):
        alignment=int(tree.find(f"struct[@name='{name}']").attrib['align'])
        regions.extend((at,size,alignment) for at in offsets)
    regions.extend((at+64,16,16) for at in STATES) # following blend descriptor
    regions.extend((at,512,64) for at in VERTICES) # attribute-buffer pointer ABI
    end=0
    for at,size,alignment in sorted(regions):
        if at%alignment or at<end or at+size>4096:
            raise ValueError('Unaligned, overlapping or unbounded compositor descriptor')
        end=at+size


def source_pixel(surface, x, y):
    values = (31+x*13+y*7+surface*29, 53+x*5+y*11+surface*31, 71+x*17+y*3+surface*47)
    return tuple((v & 127)*2 if surface == 0 else v & 255 for v in values)+(255,)


def pixels():
    # Scalar TGSI-equivalent reference. The 17-tap filter weights are read from
    # the actual system source, avoiding a second hand-maintained kernel.
    import re
    source = (port.ROOT/'kernel/src/drivers/shaders/blur.frag.tgsi').read_text()
    weights = [tuple(map(float, pair)) for pair in re.findall(
        r'IMM\[\d+\] FLT32 \{ ([\d.]+), ([\d.]+),', source)]
    if len(weights) != 9:
        raise ValueError('Blur reference expects the reviewed 17-tap kernel')
    result = bytearray()
    for i, (w, h, _, _) in enumerate(LAYOUTS):
        for y in range(h):
            for x in range(w):
                if i == 0:
                    color = (0, 255, 0, 255) if not (2 <= x < 15 and 3 <= y < 14) else tuple(
                        round(v/2) for v in source_pixel(i, x, y))
                else:
                    accum = [v*weights[0][0] for v in source_pixel(i, x, y)]
                    for delta, weight in weights[1:]:
                        for sign in (-1, 1):
                            sx = min(max(x+sign*delta, 0.), w-1.)
                            lo = math.floor(sx); fraction = sx-lo
                            left = source_pixel(i, lo, y); right = source_pixel(i, min(lo+1, w-1), y)
                            for c in range(4): accum[c] += (left[c]*(1.-fraction)+right[c]*fraction)*weight
                    color = tuple(min(255, max(0, round(v))) for v in accum)
                result.extend(color)
    return bytes(result)


def run():
    code = code_reference()
    expected = [int(w, 16) for w in (port.BOARD/'reference/gpu-compositor-effects.hex').read_text().split()]
    if reference() != expected:
        raise ValueError('Compositor bindings differ from the pinned v6 ABI')
    if pixels() != (port.BOARD/'port/src/gpu/shaders/compositor-effects.rgba').read_bytes():
        raise ValueError('Compositor pixel reference changed')
    return {'schema': 1, 'kind': 'pinned-gpu-compositor-effects-abi', 'passed': True,
            'device_mutations': False, 'native_hardware_tested': False, 'accelerated_ready': False,
            'code': code, 'guarded_code_reservation_bytes': 16384, 'checked_pixels': 536,
            'layer_pixels_exact': True, 'blur_rgb_tolerance': 1, 'alpha_and_padding_exact': True,
            'scanout_used': False, 'tiler_used': False}
