"""Variable-size public texture ABI from the pinned v6 XML; no device access."""
import struct
import port
from gpu_descriptors import load_v6,pack,enum

LAYOUTS=((1,1,64),(17,17,128),(13,19,64),(800,1280,3200),
         (1080,2340,4352),(1440,3120,5760),(65536,1,262144))


def row(tree, extent, normalized, nearest, component_order='RGBA', pixel_format='RGBA8 UNORM'):
    width, height, stride = extent

    def swizzle(order):
        return sum(enum(tree, 'Channel', channel) << (3 * i) for i, channel in enumerate(order))

    descriptors = (
        (32, pack(tree, 'Texture', {
            'Type': 2, 'Dimension': enum(tree, 'Texture Dimension', '2D'),
            'Format': (enum(tree, 'Format', pixel_format) << 12) | swizzle(component_order),
            'Width': width, 'Height': height, 'Swizzle': swizzle('RGBA'),
            'Texel ordering': enum(tree, 'Texture Layout', 'Linear'),
            'Levels': 1, 'Sample count': 1, 'Surfaces': 0x100140, 'Array size': 1, 'Depth': 1,
        })),
        (16, pack(tree, 'Surface With Stride', {
            'Pointer': 0x200100, 'Row stride': stride, 'Surface stride': stride * height,
        })),
        (32, pack(tree, 'Sampler', {
            'Type': 1,
            **{f'Wrap Mode {axis}': enum(tree, 'Wrap Mode', 'Clamp to Edge') for axis in 'RTS'},
            'Round to nearest even': 1, 'Normalized Coordinates': normalized,
            'Clamp integer array indices': 1, 'Minify nearest': nearest,
            'Magnify nearest': nearest, 'Maximum anisotropy': 1,
        })),
    )
    words = [width, height, stride, normalized, nearest]
    for size, value in descriptors:
        words.extend(struct.unpack('<' + 'Q' * (size // 8), value.to_bytes(size, 'little')))
    return ' '.join(f'{word:016x}' for word in words)


def reference(tree=None):
    tree = load_v6()[0] if tree is None else tree
    return ''.join(row(tree, extent, normalized, nearest) + '\n'
                   for extent in LAYOUTS for normalized, nearest in ((0, 1), (1, 0), (1, 1)))


def asset_formats_reference(tree=None):
    tree = load_v6()[0] if tree is None else tree
    # v6 pan_format.c selects these component orders for the three native
    # formats and for R8 coverage sampled by the system text shader.
    formats = (('RGBA', 'RGBA8 UNORM', 128), ('BGRA', 'RGBA8 UNORM', 128),
               ('BGR1', 'RGBA8 UNORM', 128), ('R001', 'R8 UNORM', 64))
    return ''.join(f'{index:016x} ' + row(tree, (17, 3, stride), 1, 0, order, fmt) + '\n'
                   for index, (order, fmt, stride) in enumerate(formats))


def run():
    tree = load_v6()[0]
    text = reference(tree)
    if (port.BOARD/'reference/gpu-texture-layouts.hex').read_text()!=text:
        raise ValueError('Variable texture descriptors differ from pinned v6 XML')
    if (port.BOARD/'reference/gpu-texture-asset-formats.hex').read_text() != asset_formats_reference(tree):
        raise ValueError('Asset formats differ from pinned v6 XML')
    return {'kind':'pinned-gpu-linear-texture-abi','passed':True,'cases':len(LAYOUTS)*3,
            'asset_formats':4,
            'device_mutations':False,'native_hardware_tested':False,
            'bounded_descriptors_bytes':80,'mapped_memory_authority':False}
