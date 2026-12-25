"""Public, storage-free OGEN scene campaign, independent of a board transport."""
from pathlib import Path
import os
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def run():
    env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / 'target/device-probe/port-contracts'))
    try:
        result = subprocess.run(
            ['cargo', 'test', '--offline', '--locked', '--manifest-path',
             str(ROOT / 'devices/lab-agent/Cargo.toml')], env=env,
            capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Reusable public scene campaign failed') from error
    if b'scene::tests::all_profiles_transitions_and_revocations_are_bounded_and_ordered ... ok' not in result.stdout:
        raise ValueError('Missing profile and scene campaign coverage')
    if b'pixels::tests::missing_stale_and_reordered_content_fail_even_when_frame_counts_match ... ok' not in result.stdout:
        raise ValueError('Missing pixel-content negative controls')
    counts = re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;', result.stdout)
    if not counts or int(counts[0]) < 1:
        raise ValueError('Incomplete native scene campaign')
    return {'schema': 1, 'profiles': 3, 'views': 8, 'samples_per_view': 3,
            'expected_presented_frames': 120, 'ui_scene_frames':72,
            'public_pixel_frames':48,'pixel_campaign_version':6,
            'maximum_pixel_samples_per_frame':512,
            'rgb_sample_tolerance':1,'inflight_revocations': 3,
            'scene_budget_seconds': [12,32], 'recovery_budget_seconds': 3,
            'total_boot_budget_seconds': [20,45], 'encrypted_volume_available': False,
            'hardware_tested': False, 'accelerated_ready': False}
