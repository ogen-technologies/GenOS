"""Session-bound public pixels + OVL handoff; never promotes a production driver."""
from gpu_result import wide, word, dma_diagnostics


def summarize(stages, identity):
    if 0x350 not in stages:
        return None
    pairs = [stages.get(tag, (None, None)) for tag in range(0x350, 0x35c)]
    complete = all(wide(a) and wide(b) for a, b in pairs)
    code, version = pairs[0]
    valid = bool(complete and word(code) and version == 1)
    expected = (0xff36b2d9ff36b2d9, 0xffdb5e37ffdb5e37)
    exact = (pairs[2] == (0x48011000, 32768)
             and pairs[3] == (expected[0], expected[0])
             and pairs[4] == (expected[1], expected[1])
             and pairs[5] == ((9 << 32) | 3, 0)
             and pairs[6] == (0, 0)
             and pairs[7] == ((1 << 64) - 1, 0) and pairs[8] == (0, 0)
             and pairs[9] == (0x7f910000, 4096000)
             and pairs[10] == (0x400000, 0x48018000)
             and pairs[11] == (1024000, (16384 << 32) | 7))
    pixels = bool(valid and exact and code == 0x30f
                  and identity.get('power_close_confirmed') is True
                  and identity.get('rail_restored_confirmed') is True
                  and (identity.get('tile_clear_probe') or {}).get('raster_boundaries_verified') is True)
    display = identity.get('display_update') or {}
    mapped = bool(pixels and display.get('quiescent_update_verified') is True
                  and display.get('buffer_switch_verified') is True
                  and display.get('addresses_restored') is True)
    return {'kind': 'native-gpu-public-scanout', 'result_version': version,
            'code': code, 'status_consistent': valid,
            'output_verified': pixels, 'gpu_to_display_mapping_verified': mapped,
            'format': 'bgra8888', 'width': 800, 'height': 1280, 'stride': 3200,
            'physical_buffer': 0x7f910000, 'gpu_virtual_buffer': 0x400000,
            'output_bytes': 4096000, 'new_framebuffer_bytes': 0,
            'page_table_bytes': 16384, 'output_leaf_pages': 1000,
            'checked_pixels': 1024000 if pixels else 0,
            'diagnostics': dma_diagnostics(stages, 0x350, version, code, pixels=True),
            'private_surface_retirement_verified': False, 'vblank_verified': False,
            'physical_presentation_timestamp': None,
            'persistent_compositor_verified': False, 'presentation_authorized': False,
            'accelerated_ready': False}
