"""Bounded job/batch/cache steps, publication failures and total deadlines."""
from pathlib import Path
import re
import subprocess

BOARD = Path(__file__).resolve().parent


def run():
    try:
        result = subprocess.run(
            ['cargo', 'test', '--offline', '--locked', '--manifest-path',
             str(BOARD / 'port/Cargo.toml'), '--test', 'gpu_job',
             '--test', 'gpu_batch', '--test', 'gpu_cache'],
            capture_output=True, check=True, timeout=120)
    except subprocess.SubprocessError as error:
        raise ValueError('Nonblocking GPU job model failed') from error
    counts = re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;', result.stdout)
    if sorted(map(int, counts)) != [4, 5, 6]:
        raise ValueError('Incomplete nonblocking GPU job model')
    return {'schema': 2, 'model_cases': 15, 'job_max_bytes': 48,
            'batch_max_bytes': 160, 'cache_max_bytes': 32,
            'pending_poll_reads': 3, 'completed_poll_reads': 7,
            'batch_poll_max_jobs_started': 1,
            'cache_poll_status_reads': 1, 'cache_poll_max_writes': 3,
            'cache_owner_fault_check_required': True,
            'deadline_ticks': 6500000, 'device_mutations': False,
            'native_hardware_tested': False, 'accelerated_ready': False}
