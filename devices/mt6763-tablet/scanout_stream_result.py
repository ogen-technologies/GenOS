"""Repeated public scanout evidence; no production or private-pixel authority."""
from gpu_result import wide, word


def summarize(stages, identity):
    if 0x360 not in stages:
        return None
    pairs = [stages.get(tag, (None, None)) for tag in range(0x360, 0x364)]
    complete = all(wide(a) and wide(b) for a, b in pairs)
    version, code = pairs[0]
    extra = [stages.get(tag, (None, None)) for tag in range(0x364, 0x367)]
    live_complete = all(wide(a) and wide(b) for a, b in extra)
    valid = bool(complete and version in (1, 2) and word(code)
                 and (version == 1 or live_complete))
    count, flags = pairs[1]
    low, high = pairs[2]
    live_passed = bool(version == 2 and live_complete and extra[0] == (180, 6144648)
                       and 0 < extra[1][0] <= extra[1][1] < 32500000
                       and extra[2] == (32768, 1))
    passed = bool(valid and code == 3 and count == 60 and flags == ((31 << 32) | 7)
                  and 0 < low <= high < 1300000
                  and (version == 1 or live_passed)
                  and (identity.get('gpu_scanout') or {}).get('gpu_to_display_mapping_verified') is True
                  and (identity.get('display_interrupts') or {}).get('configuration_restored') is True)
    return {'kind': 'native-public-display-stream', 'result_version': version,
            'code': code, 'status_consistent': valid, 'public_stream_verified': passed,
            'completed_switches': count if valid else None,
            'all_three_outputs_verified': passed, 'stop_resume_verified': passed,
            'original_addresses_restored': passed,
            'minimum_transaction_ticks': low if valid else None,
            'maximum_transaction_ticks': high if valid else None,
            'timer_hz': 13000000, 'register': pairs[3][0], 'value': pairs[3][1],
            'new_framebuffer_bytes': 0, 'private_pixels_available': False,
            'persistent_public_gpu_rendering_verified': passed and live_passed,
            'gpu_jobs': extra[0][0] if version == 2 and valid else None,
            'checked_pixels': extra[0][1] if version == 2 and valid else None,
            'minimum_render_and_cache_ticks': extra[1][0] if version == 2 and valid else None,
            'maximum_render_and_cache_ticks': extra[1][1] if version == 2 and valid else None,
            'immutable_output_tables_bytes': extra[2][0] if version == 2 and valid else None,
            'address_space_activations': extra[2][1] if version == 2 and valid else None,
            'physical_presentation_timestamp': None,
            'persistent_gpu_renderer_verified': False,
            'private_surface_retirement_verified': False, 'accelerated_ready': False}
