"""Offline page/descriptor/failure models; no USB or device writes."""
from pathlib import Path
import subprocess
import gpu_clear_check

BOARD = Path(__file__).resolve().parent


def run():
    abi = gpu_clear_check.run()
    for name, args, cases in (
            ('mapping and fault paths', ['--test', 'gpu_dma', 'scanout_'], 6),
            ('framebuffer ABI', ['--test', 'gpu_bifrost'], 6)):
        try:
            result = subprocess.run(
                ['cargo', 'test', '--offline', '--locked', '--manifest-path',
                 str(BOARD / 'port/Cargo.toml'), *args],
                capture_output=True, check=True, timeout=120)
        except subprocess.SubprocessError as error:
            raise ValueError('GPU scanout ' + name + ' failed') from error
        if f'{cases} passed; 0 failed'.encode() not in result.stdout:
            raise ValueError('Incomplete GPU scanout ' + name)
    return {'schema': 1, 'model_cases': 12, 'bgra_abi_cases': abi['bgra_layout_cases'],
            'page_table_bytes': 16384, 'new_framebuffer_bytes': 0,
            'fixed_output_leaf_pages': 1000, 'private_pixels_available': False,
            'device_mutations': False, 'native_hardware_tested': False,
            'accelerated_ready': False}
