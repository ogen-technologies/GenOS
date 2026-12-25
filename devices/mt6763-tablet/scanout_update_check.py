"""Acceptance of the bounded display-update model, without USB or MMIO."""
from pathlib import Path
import subprocess

BOARD = Path(__file__).resolve().parent


def run():
    try:
        result = subprocess.run(['cargo','test','--offline','--locked','--manifest-path',
                                 str(BOARD/'port/Cargo.toml'),'--test','scanout_update'],
                                capture_output=True,check=True,timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Display update model failed or exceeded its deadline') from error
    if b'0 failed' not in result.stdout or b'14 passed' not in result.stdout:
        raise ValueError('Complete display update model required')
    return {'schema':4,'model_cases':14,'device_mutations':False,'native_hardware_tested':False,
            'register_scope':'ovl0-enable-idle-ack-and-owned-addresses-only',
            'graphics_runtime_qualified':False,'presentation_authorized':False}
