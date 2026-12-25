"""Trusted native input interpretation for OGEN Instance/1 (88 bytes).

TGSI is untyped. A Signed32x4 attribute and an F32 LD_ATTR can silently apply
an extra conversion before I2F. Bind the compiler to the same input types as
the renderer; never infer them from an opcode or reinterpret user shader code.
"""
UI_INPUT_MASK = 0xff
UI_SINT_MASK = sum(1 << index for index in (1, 4, 5, 6, 7))


def masks(name):
    if name == 'ui.vert.tgsi':
        return UI_INPUT_MASK, UI_SINT_MASK
    if name.endswith('.frag.tgsi'):
        return 0, 0
    raise ValueError('Unregistered native vertex input ABI')


def validate(metadata, name):
    expected = masks(name)
    actual = tuple(metadata.get(key) for key in ('vertex_input_mask', 'vertex_sint_mask'))
    if any(type(value) is not int for value in actual) or actual != expected:
        raise ValueError('Native vertex input types differ from the registered ABI')
