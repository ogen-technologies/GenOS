"""Bounds for compiler-derived native bindings, never a hardware capability."""


def uint(value, maximum):
    return type(value) is int and 0 <= value <= maximum


def validate(metadata, product, stage, code_bytes):
    if not isinstance(metadata, dict) or metadata.get('schema') != 1 or type(metadata.get('schema')) is not int:
        raise ValueError('Missing or unknown native binding metadata')
    preload = metadata.get('preload')
    if not isinstance(preload, list) or len(preload) != 2 or not all(uint(v, 0xffffffff) for v in preload):
        raise ValueError('Invalid preloaded register mask')
    for field, limit in (('texture_count', 32), ('push_count', 128), ('ubo_mask', 0xffffffff)):
        if not uint(metadata.get(field), limit):
            raise ValueError('Invalid native binding field: ' + field)
    for field in ('contains_barrier', 'writes_global'):
        if type(metadata.get(field)) is not bool:
            raise ValueError('Invalid native effect: ' + field)
    for field in ('varying_inputs', 'varying_outputs'):
        entries = metadata.get(field)
        if not isinstance(entries, list) or len(entries) > 32:
            raise ValueError('Unbounded native varying list')
        if any(not isinstance(e, list) or len(e) != 2
               or not uint(e[0], 127) or not uint(e[1], 65535) for e in entries):
            raise ValueError('Invalid native varying declaration')
        # pan_nir_collect_varyings preserves driver-location indices. Unused
        # slots remain [0, PIPE_FORMAT_NONE], rather than being compacted.
        if any(e[1] == 0 and e[0] != 0 for e in entries):
            raise ValueError('Nonempty location in an unused varying slot')
        used = [e for e in entries if e[1] != 0]
        if len({e[0] for e in used}) != len(used):
            raise ValueError('Duplicate native varying location')
    fragment = metadata.get('fragment')
    if stage == 'fragment':
        if not isinstance(fragment, dict) or not uint(fragment.get('outputs_written'), 0xffffffff):
            raise ValueError('Missing native fragment outputs')
        for field in ('writes_depth', 'writes_stencil', 'writes_coverage', 'can_discard', 'sample_shading'):
            if type(fragment.get(field)) is not bool:
                raise ValueError('Invalid fragment effect: ' + field)
    elif fragment is not None:
        raise ValueError('Fragment effects in a vertex shader')
    blend = metadata.get('blend')
    count = 8 if product == 0x6000 and stage == 'fragment' else 0
    if not isinstance(blend, list) or len(blend) != count:
        raise ValueError('Wrong native blend metadata count')
    for entry in blend:
        if (not isinstance(entry, dict) or not uint(entry.get('type'), 65535)
                or not uint(entry.get('format'), 5)
                or not uint(entry.get('return_offset'), code_bytes - 1)
                or entry['return_offset'] % 8):
            raise ValueError('Invalid native blend format or return address')
