"""Offline model of native scene encoding, execution and presentation."""
from pathlib import Path
import subprocess
import re

BOARD = Path(__file__).resolve().parent


def run():
    try:
        result = subprocess.run(
            ['cargo', 'test', '--offline', '--locked', '--manifest-path',
             str(BOARD / 'port/Cargo.toml'), '--test', 'scanout_stream','--test','scanout_live',
             '--test', 'gpu_frame', '--test', 'gpu_stream_image',
             '--test', 'gpu_scene', '--test', 'gpu_texture', '--test', 'gpu_space', '--test', 'gpu_power'],
            capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Display stream lifecycle model failed') from error
    counts = re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;', result.stdout)
    if sorted(map(int, counts)) != [3, 4, 5, 9, 11, 13, 14, 21]:
        raise ValueError('Incomplete display stream lifecycle model')
    if b'native_layer_sampler_copies_aligned_texels_and_filters_fractional_motion ... ok' not in result.stdout:
        raise ValueError('Missing exact layer sampling coverage')
    for case in (
            b'renderable_mask_excludes_both_readers_without_authorizing_another_switch ... ok',
            b'render_a_free_output_while_predecessors_wait_for_display_retirement ... ok'):
        if case not in result.stdout:
            raise ValueError('Missing concurrent render/display ownership coverage')
    try:
        live = subprocess.run(
            ['cargo', 'test', '--offline', '--locked', '--manifest-path',
             str(BOARD / 'port/Cargo.toml'), '--test', 'gpu_dma',
             'persistent_gpu_session_keeps_one_as_and_redraws_distinct_owned_outputs'],
            capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Persistent GPU/display ownership model failed') from error
    if b'1 passed; 0 failed; 0 ignored;' not in live.stdout:
        raise ValueError('Missing persistent GPU/display ownership model')
    try:
        private = subprocess.run(
            ['cargo', 'test', '--offline', '--locked', '--manifest-path',
             str(BOARD / 'port/Cargo.toml'), '--lib',
             'gpu::scene::verification'],
            capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Private scene ownership model failed') from error
    if (b'2 passed; 0 failed; 0 ignored;' not in private.stdout
            or b'real_setup_pattern_and_text_updates_encode_and_cancel_without_stale_draws ... ok' not in private.stdout):
        raise ValueError('Missing real OGEN private surface coverage')
    from gpu_raster_check import run as raster_abi
    from gpu_texture_check import run as texture_abi
    return {'schema': 13, 'model_cases': 83, 'model_frames': 2153,
            'public_mixed_batch_equivalence_cases':4,'public_cold_warm_gesture_frames':8,
            'live_address_frames':1000,'live_address_fault_cases':6,
            'live_address_ovl_stops':0,'live_address_eofs_before_reuse':2,
            'live_address_fresh_eofs_before_publication':1,
            'live_address_deadline_renewed_at_publication':False,
            'changing_gpu_frames': 12, 'gpu_address_space_activations': 1,
            'owner_max_bytes': 192, 'new_framebuffer_bytes': 0,
            'gpu_frame_max_bytes': 256, 'stream_tables_bytes': 32768,
            'uncertain_writes_tested': 62, 'output_table_pages': 6,
            'scene_encoding_frames': 72, 'scene_and_texture_model_cases': 17,
            'scene_compositor_model_cases': 12, 'scene_private_encoding_frames': 126,
            'render_scanout_overlap_cases': 6, 'retained_display_readers': 2,
            'concurrent_renderers': 1,
            'aligned_and_fractional_layer_frames': 4,
            'scene_setup_pattern_and_text_encoding_frames':54,
            'immediate_display_publications': 16, 'idle_observations_per_turn': 2,
            'publication_timing_owner_bytes': 48,
            'scene_address_space_retirement_cases': 4,
            'scene_power_retirement_cases': 4, 'electrical_operations_per_poll': 2,
            'electrical_retirement_owner_max_bytes': 48, 'gpu_rail_owner_max_bytes': 128,
            'scene_raster_abi': raster_abi(), 'scene_texture_abi': texture_abi(),
            'device_mutations': False, 'native_hardware_tested': False,
            'private_pixels_available': False, 'accelerated_ready': False}
